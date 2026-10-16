import { describe, expect, it } from "vitest";
import { memoryStorage } from "$lib/telemetry/report";
import { createAuditRecorder } from "./recorder";
import { AUDIT_KEY, createAuditStore, MAX_KEPT, memoryKv } from "./store";
import type { AuditEvent } from "./types";

/** 起一个 recorder（可控时间/id/上报结果） */
function harness(opts: { uploadOk?: boolean; failThenOk?: boolean; dead?: boolean } = {}) {
  const kv = memoryKv();
  const calls: AuditEvent[][] = [];
  let mode: "ok" | "retry" | "dead" = opts.uploadOk === false ? "retry" : "ok";

  const uploader = async (events: AuditEvent[]) => {
    calls.push(events);
    if (opts.failThenOk) {
      // 第一次 retry（失败），之后成功
      return calls.length === 1 ? ({ kind: "retry" } as const) : ({ kind: "ok" } as const);
    }
    if (opts.dead) return { kind: "dead", status: 400 } as const;
    return mode === "ok" ? ({ kind: "ok" } as const) : ({ kind: "retry" } as const);
  };

  let n = 0;
  const recorder = createAuditRecorder({
    kv,
    uploader,
    idStorage: memoryStorage(),
    now: () => new Date("2026-10-16T05:40:00.000Z"),
    newId: () => `id-${++n}`,
  });

  return { recorder, calls, setUploadOk: (v: boolean) => (mode = v ? "ok" : "retry") };
}

describe("account.log 落盘 + 上报", () => {
  it("⭐ record **只落盘**（不立刻发网络）", () => {
    const { recorder, calls } = harness();
    recorder.record({ action: "auth_granted", target: "tool:web_search", result: "ok" });

    expect(recorder.all()).toHaveLength(1); // 落盘了
    expect(calls).toHaveLength(0); // 但没发
    expect(recorder.pendingCount()).toBe(1);
  });

  it("⭐ 落盘的是完整事件（齐 ten 的字段）", () => {
    const { recorder } = harness();
    const e = recorder.record({
      action: "install",
      target: "mcp:playwright",
      result: "ok",
      agent: "agent-a1",
    });

    expect(e.event_id).toBe("id-1");
    expect(e.ts).toBe("2026-10-16T05:40:00.000Z"); // RFC3339
    expect(e.action).toBe("install");
    expect(e.target).toBe("mcp:playwright");
    expect(e.result).toBe("ok");
    expect(e.agent).toBe("agent-a1");
    expect(e.install_id).toMatch(/^[0-9a-f]{32}$/); // ⭐ 自动补
  });

  it("⚠️ actor 不传 → 字段**不带**（不是空串）", () => {
    const { recorder } = harness();
    const e = recorder.record({ action: "install", target: "skill:foo", result: "ok" });
    expect("actor" in e).toBe(false);
  });

  it("actor 传了 → 带上（登录场景）", () => {
    const { recorder } = harness();
    const e = recorder.record({
      action: "auth_denied",
      target: "tool:rm",
      result: "ok",
      actor: "uid-42",
    });
    expect(e.actor).toBe("uid-42");
  });

  it("⭐ flush 成功 → 标记已同步（pending 清空）", async () => {
    const { recorder, calls } = harness({ uploadOk: true });
    recorder.record({ action: "auth_granted", target: "tool:a", result: "ok" });
    await recorder.flush();

    expect(calls).toHaveLength(1);
    expect(calls[0][0].action).toBe("auth_granted");
    expect(recorder.pendingCount()).toBe(0);
    expect(recorder.all()).toHaveLength(1); // ⭐ 同步后**本地那份还在**（用户可看）
  });

  it("⭐⭐ flush 失败 → 事件**留在本地**，下次补报", async () => {
    const { recorder, calls } = harness({ failThenOk: true });
    recorder.record({ action: "install", target: "mcp:x", result: "ok" });

    await recorder.flush(); // 第一次失败
    expect(recorder.pendingCount()).toBe(1); // ⭐ 没丢

    await recorder.flush(); // 第二次成功
    expect(recorder.pendingCount()).toBe(0);
    expect(calls).toHaveLength(2); // 补报时**重发了**那条
  });

  it("flush：队列空 → 不发请求", async () => {
    const { recorder, calls } = harness();
    await recorder.flush();
    expect(calls).toHaveLength(0);
  });

  it("防重入：并发 flush 只跑一次", async () => {
    const { recorder, calls } = harness();
    recorder.record({ action: "install", target: "mcp:x", result: "ok" });
    await Promise.all([recorder.flush(), recorder.flush(), recorder.flush()]);
    expect(calls).toHaveLength(1);
  });

  it("⚠️ 队列超上限时，**优先丢已同步的**（未上传的账不能丢）", () => {
    const kv = memoryKv();
    const store = createAuditStore(kv);
    const mk = (i: number): AuditEvent => ({
      event_id: `e${i}`,
      v: 1,
      ts: "2026-10-16T00:00:00.000Z",
      action: "install",
      target: "mcp:x",
      result: "ok",
      install_id: "i",
    });

    // 塞满：前一半已同步，后一半未同步
    for (let i = 0; i < MAX_KEPT; i++) store.append(mk(i));
    store.markUploaded(Array.from({ length: MAX_KEPT }, (_, i) => `e${i}`));
    for (let i = 0; i < 10; i++) store.append(mk(1000 + i));

    // 裁完之后，未上传的 10 条必须还在
    const pending = store.pending();
    expect(pending).toHaveLength(10);
    expect(pending.map((e) => e.event_id)).toEqual(
      Array.from({ length: 10 }, (_, i) => `e${1000 + i}`),
    );
  });

  it("⭐ 带上 `v` 字段（字段结构版本 —— ten 采纳的建议）", () => {
    const { recorder } = harness();
    const e = recorder.record({ action: "install", target: "mcp:x", result: "ok" });
    expect(e.v).toBe(1);
  });

  it("⭐⭐ 4xx（字段不合法）→ 标 dead：**停止重试但不丢数据**", async () => {
    const { recorder, calls } = harness({ dead: true });
    recorder.record({ action: "install", target: "mcp:bad", result: "ok" });

    await recorder.flush();
    await recorder.flush();
    await recorder.flush();

    // ⚠️ 关键：只发了一次（不是无脑重试）
    expect(calls).toHaveLength(1);
    // 不在 pending 了（不堵队列）
    expect(recorder.pendingCount()).toBe(0);
    // ⚠️ 但数据**还在本地**（可查、可手动重放）
    expect(recorder.all()).toHaveLength(1);
    expect(recorder.deadCount()).toBe(1);
  });

  it("⭐ 5xx / 网络错 → 留在 pending，可重试（跟 4xx 区分开）", async () => {
    const { recorder, calls } = harness({ uploadOk: false });
    recorder.record({ action: "install", target: "mcp:x", result: "ok" });

    await recorder.flush();
    await recorder.flush();

    expect(calls).toHaveLength(2); // 重试了
    expect(recorder.pendingCount()).toBe(1); // 还在队列
    expect(recorder.deadCount()).toBe(0); // 没标死
  });

  it("存储坏了（非法 JSON）→ 当空处理，不炸", () => {
    const kv = memoryKv({ [AUDIT_KEY]: "{ 这不是 json" });
    const store = createAuditStore(kv);
    expect(() => store.all()).not.toThrow();
    expect(store.all()).toEqual([]);
  });
});
