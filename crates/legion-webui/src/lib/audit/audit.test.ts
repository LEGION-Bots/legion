import { describe, expect, it } from "vitest";
import { memoryStorage } from "$lib/telemetry/report";
import { createAuditRecorder } from "./recorder";
import { AUDIT_KEY, createAuditStore, MAX_KEPT, memoryKv } from "./store";
import type { AuditEvent } from "./types";
import { createHttpUploader } from "./upload";

/** 起一个 recorder（可控时间/id/上报结果） */
function harness(
  opts: {
    uploadOk?: boolean;
    failThenOk?: boolean;
    /** 模拟服务端 400：`badIndexes` 是"批内哪几条坏" */
    deadIndexes?: number[];
  } = {},
) {
  const kv = memoryKv();
  const calls: AuditEvent[][] = [];
  let mode: "ok" | "retry" = opts.uploadOk === false ? "retry" : "ok";

  const uploader = async (events: AuditEvent[]) => {
    calls.push(events);
    if (opts.failThenOk) {
      // 第一次 retry（失败），之后成功
      return calls.length === 1 ? ({ kind: "retry" } as const) : ({ kind: "ok" } as const);
    }
    if (opts.deadIndexes) {
      // ⭐ 模拟 ten 的 400：只报坏条，其余是好的
      return { kind: "dead", status: 400, badIndexes: opts.deadIndexes } as const;
    }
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

// ============ uploader（解析 + 分流）============

describe("createHttpUploader", () => {
  const ev = (id: string): AuditEvent => ({
    event_id: id,
    v: 1,
    ts: "2026-10-16T00:00:00.000Z",
    action: "install",
    target: "mcp:x",
    result: "ok",
    install_id: "i",
  });

  /** 造一个假 Response（只看 status + json 行为） */
  const fakeRes = (status: number, body: unknown): Response =>
    ({
      ok: status >= 200 && status < 300,
      status,
      json: async () => body,
    }) as Response;

  it("⭐ 2xx → ok", async () => {
    const up = createHttpUploader({
      url: "http://x",
      fetchImpl: async () => fakeRes(200, { accepted: 1 }),
    });
    expect(await up([ev("a")])).toEqual({ kind: "ok" });
  });

  it("⭐⭐ 400 + ten 的 detail.errors → 解析出坏条下标（只标坏的）", async () => {
    // ⭐ 这就是 ten 端点的**真实响应格式**（2026-10-16 实机抓的）
    const realBody = {
      detail: {
        message: "存在不合法事件，整批拒绝",
        errors: [
          { index: 0, field: "ts", msg: "Field required" },
          { index: 0, field: "action", msg: "Field required" }, // 同一条，多个字段
          { index: 2, field: "oops", msg: "Extra inputs are not permitted" },
        ],
      },
    };
    const up = createHttpUploader({
      url: "http://x",
      fetchImpl: async () => fakeRes(400, realBody),
    });

    expect(await up([ev("a"), ev("b"), ev("c")])).toEqual({
      kind: "dead",
      status: 400,
      badIndexes: [0, 2], // ⭐ 去重了，1 号（好的）不在里面
    });
  });

  it("⭐ 401（鉴权）→ 定位不到坏条 → retry（**不误标 dead**）", async () => {
    const up = createHttpUploader({
      url: "http://x",
      fetchImpl: async () => fakeRes(401, { detail: "Not authenticated" }),
    });
    expect(await up([ev("a")])).toEqual({ kind: "retry" });
  });

  it("⭐ 400 但 body 不是预期结构 → retry（保守，不误标）", async () => {
    const up = createHttpUploader({
      url: "http://x",
      fetchImpl: async () => fakeRes(400, { oops: "weird" }),
    });
    expect(await up([ev("a")])).toEqual({ kind: "retry" });
  });

  it("5xx → retry / 网络错 → retry", async () => {
    const up5 = createHttpUploader({
      url: "http://x",
      fetchImpl: async () => fakeRes(503, {}),
    });
    expect(await up5([ev("a")])).toEqual({ kind: "retry" });

    const upNet = createHttpUploader({
      url: "http://x",
      fetchImpl: async () => {
        throw new Error("network down");
      },
    });
    expect(await upNet([ev("a")])).toEqual({ kind: "retry" });
  });

  it("body 形状 = { events: [...] }（跟 ten 对齐的形状）", async () => {
    let sent: unknown;
    const up = createHttpUploader({
      url: "http://x",
      fetchImpl: async (_u, init) => {
        sent = JSON.parse(String((init as RequestInit).body));
        return fakeRes(200, {});
      },
    });
    await up([ev("a")]);
    expect(sent).toEqual({ events: [expect.objectContaining({ event_id: "a" })] });
  });
});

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

  it("⭐⭐ 4xx 且服务端点名了坏条 → 标 dead：**停止重试但不丢数据**", async () => {
    const { recorder, calls } = harness({ deadIndexes: [0] });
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

  it("⭐⭐⭐ 精准剔除：**只标坏的那条**，好的照样发出去", async () => {
    // 第 0 条坏（服务端点名），第 1 条是好的
    const { recorder } = harness({ deadIndexes: [0] });

    const bad = recorder.record({ action: "install", target: "mcp:bad", result: "ok" });
    const good = recorder.record({ action: "install", target: "mcp:good", result: "ok" });

    await recorder.flush();

    // ⭐ 坏的标 dead，**好的不受牵连**
    expect(recorder.deadCount()).toBe(1);
    expect(recorder.store.deadOnes()[0].event_id).toBe(bad.event_id);
    // ⭐ 好的那条：要么已同步、要么还在等 —— 反正**没被标死**
    const deadIds = recorder.store.deadOnes().map((e) => e.event_id);
    expect(deadIds).not.toContain(good.event_id);
  });

  it("⭐ 4xx 但**定位不到坏条**（如 401 鉴权）→ 走 retry，**不误标 dead**", async () => {
    // badIndexes: [] = 服务端没说哪条坏（配置问题，不是数据错）
    const kv = memoryKv();
    const calls: unknown[] = [];
    const recorder = createAuditRecorder({
      kv,
      idStorage: memoryStorage(),
      uploader: async (events) => {
        calls.push(events);
        return { kind: "dead", status: 401, badIndexes: [] };
      },
    });

    recorder.record({ action: "install", target: "mcp:x", result: "ok" });
    await recorder.flush();
    await recorder.flush();

    // ⚠️ 关键：**没标 dead**（数据本身没错，是 key 没配）—— 留在队列等配好
    expect(recorder.deadCount()).toBe(0);
    expect(recorder.pendingCount()).toBe(1);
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
