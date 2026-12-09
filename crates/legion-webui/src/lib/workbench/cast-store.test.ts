/**
 * ⭐ **投屏运行时判据** —— 生命周期是 Phase2 spec §3.3 的核心（viewer↔session 1:1，B 接缝）。
 *
 * # 为什么用注入的假 transport
 *
 * `createCastStore(transport)` 的 IPC 出口由调用方注入 ⇒ 这里能精确控制
 * `castStart`/`castClose` 的返回与调用记录，不依赖全局 ipc 是 mock 还是 tauri。
 * 判据钉的是**状态机语义**，不是某个适配器的返回。
 *
 * # 三态不能揉（同 error-semantics 纪律）
 *
 * - castStart 给 url → `ready`（能拿它去 `<img>`）
 * - castStart 给空串 → `no-browser`（诚实空态，不是 ready 也不是 error）
 * - castStart reject → `error`（消息带出，不吞）
 *
 * # 生命周期（spec §3.3）
 *
 * - start 前 get = idle；start 后按 agent 分开存
 * - close 清状态并发 castClose；**不动浏览器**（这层只发 close command）
 * - 没 start 过的 agent close → 不发多余 IPC
 */
import { describe, expect, it, vi } from "vitest";
import { createCastStore } from "./cast-store.svelte";
import type { IpcAdapter } from "$lib/ipc";

/** 造一个只认 castStart/castClose 的假 IPC，记录每次调用 */
function fakeIpc(opts: {
  startUrl?: string;
  startReject?: string;
} = {}) {
  const calls: { cmd: string; args: unknown }[] = [];
  const adapter = {
    mode: "mock" as const,
    call: vi.fn(async (cmd: string, args: unknown) => {
      calls.push({ cmd, args });
      if (cmd === "castStart") {
        if (opts.startReject) throw new Error(opts.startReject);
        return opts.startUrl ?? "";
      }
      if (cmd === "castClose") return undefined;
      throw new Error(`unexpected cmd ${cmd}`);
    }),
    listen: vi.fn(async () => () => {}),
  };
  return { adapter: adapter as unknown as IpcAdapter, calls };
}

describe("cast store 三态语义", () => {
  it("start 拿到 url → ready，castUrl 可用于 <img>", async () => {
    const { adapter, calls } = fakeIpc({ startUrl: "http://127.0.0.1:1420/api/cast?token=x&session=yan" });
    const store = createCastStore(adapter);

    expect(store.get("yan").status).toBe("idle");

    const s = await store.start("yan");
    expect(s.status).toBe("ready");
    expect(s.castUrl).toContain("/api/cast");
    expect(store.get("yan").castUrl).toBe(s.castUrl);
    expect(calls.some((c) => c.cmd === "castStart" && (c.args as { agent: string }).agent === "yan")).toBe(true);
  });

  it("start 拿空串 → no-browser（诚实空态，不是 ready/error）", async () => {
    const { adapter } = fakeIpc({ startUrl: "" });
    const store = createCastStore(adapter);

    const s = await store.start("yan");
    expect(s.status).toBe("no-browser");
    expect(s.castUrl).toBe("");
    // 文案由视图层用 t().dock.castNoBrowser 渲染，store 只给稳定 status。
    expect(s.message).toBeUndefined();
  });

  it("start reject → error，消息带出不被吞", async () => {
    const { adapter } = fakeIpc({ startReject: "连不上 CDP" });
    const store = createCastStore(adapter);

    const s = await store.start("yan");
    expect(s.status).toBe("error");
    expect(s.message).toContain("连不上 CDP");
  });
});

describe("cast store 生命周期（spec §3.3）", () => {
  it("按 agent 分开存：切 agent 不串号", async () => {
    const { adapter } = fakeIpc({ startUrl: "http://x/api/cast?token=t&session=a" });
    const store = createCastStore(adapter);

    await store.start("agent-a");
    // 换一个 url 给第二个 agent
    const framed = fakeIpc({ startUrl: "http://x/api/cast?token=t&session=b" });
    const storeB = createCastStore(framed.adapter);
    await storeB.start("agent-b");

    expect(store.get("agent-a").castUrl).toContain("session=a");
    expect(store.get("agent-a").status).toBe("ready");
  });

  it("close 发 castClose 并清状态；再 get 回到 idle", async () => {
    const { adapter, calls } = fakeIpc({ startUrl: "http://x/api/cast?token=t" });
    const store = createCastStore(adapter);

    await store.start("yan");
    expect(store.get("yan").status).toBe("ready");

    await store.close("yan");
    expect(calls.some((c) => c.cmd === "castClose" && (c.args as { agent: string }).agent === "yan")).toBe(true);
    expect(store.get("yan").status).toBe("idle");
  });

  it("没 start 过的 agent close 不发多余 IPC", async () => {
    const { adapter, calls } = fakeIpc();
    const store = createCastStore(adapter);

    await store.close("never-started");
    expect(calls).toHaveLength(0);
  });
});
