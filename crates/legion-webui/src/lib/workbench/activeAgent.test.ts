/**
 * ⭐ **「用户在看谁」的上报链**（issue #145 §9.2）。
 *
 * # 这条测试守什么
 *
 * 前端切 agent 时**必须**把「用户现在在看谁」上报给平台。
 * 不上报的后果不是界面问题，是**行为问题**：
 *
 * - 平台一直以为「用户没在看任何 agent」⇒ 选中的那个 agent 会收到 `Elsewhere`
 *   （以为用户在跟别人聊）⇒ **它不说话了**。
 * - 状态「看起来有」、功能「实际上错」，而且很难查。
 *
 * # ⚠️ 这里只验**前半截**
 *
 * 判据要分清两件事：
 *
 * | 环节 | 谁能验 |
 * |---|---|
 * | 前端点了 → 确实调了 `setActiveAgent(正确 id)` | ⭐ **这里**（快通道，mock） |
 * | Rust 真存了 → sensor 真读到了 → prompt 里真有 | 慢通道人肉（macOS 没有 CDP） |
 *
 * **「发出去了」不等于「收到了」。** 这条只证明发出去的是对的。
 */

import { beforeEach, describe, expect, it } from "vitest";
import { createWorkbenchStore } from "$lib/workbench/store.svelte";
import { mockAgents } from "$lib/ipc/mock-adapter";

/** mock adapter 把上报写在这里（见 mock-adapter.ts 的 `setActiveAgent`）。 */
const reported = () => (globalThis as { __ACTIVE_AGENT__?: string | null }).__ACTIVE_AGENT__;

/** 等一个微/宏任务，让 fire-and-forget 的 promise 落地。 */
const settle = () => new Promise((r) => setTimeout(r, 0));

describe("上报「用户在看谁」", () => {
  beforeEach(() => {
    delete (globalThis as { __ACTIVE_AGENT__?: string | null }).__ACTIVE_AGENT__;
  });

  it("点左栏切 agent 时会上报那个 id", async () => {
    const store = createWorkbenchStore();
    const id = mockAgents[0]?.id;
    expect(id, "mock 里至少要有一个 agent 才能测").toBeTruthy();

    store.selectAgent(id!);
    await settle();

    expect(reported()).toBe(id);
  });

  it("切到另一个 agent 会**更新**上报值（不是只在第一次报）", async () => {
    const store = createWorkbenchStore();
    const [a, b] = mockAgents;
    expect(b, "mock 里至少要有两个 agent 才能测这条").toBeTruthy();

    store.selectAgent(a!.id);
    await settle();
    expect(reported()).toBe(a!.id);

    store.selectAgent(b!.id);
    await settle();
    expect(reported()).toBe(b!.id);
  });

  /**
   * ⭐ `loadAgents` 的**自动选中**也要上报。
   *
   * 这条最容易漏：它不走 `selectAgent`，是启动时「还没选过就选第一个」。
   * 漏了的后果 —— 应用启动后平台一直是 `Unknown`/`Elsewhere`，
   * 第一个 agent 一上来就不说话了。
   */
  it("启动时自动选中第一个，也要上报", async () => {
    const store = createWorkbenchStore();
    await store.loadAgents();
    await settle();

    // ⚠️ `activeAgentId` 没暴露在 store 外层，从派生视图读（那是组件看的东西）
    const current = store.view.agent?.id;
    expect(current).toBeTruthy();
    expect(
      reported(),
      "自动选中没上报 ⇒ 平台不知道用户在看谁 ⇒ 第一个 agent 会以为没人在看它"
    ).toBe(current);
  });

  /**
   * ⚠️ 上报失败**不许**影响切会话。
   *
   * 上报是「旁路」：它是给感知层用的，而用户切会话是显示层的事。
   * 因为旁路失败就不让切 = 把辅助功能做成了阻塞点。
   */
  it("上报失败也不影响 activeAgentId 切换", async () => {
    const store = createWorkbenchStore();
    // ⚠️ 必须先加载：`view.agent` 是从 `agents` 派生的，没加载就是空视图
    await store.loadAgents();
    const id = mockAgents[0]!.id;

    // 制造一次失败：临时把 ipc.call 换成「setActiveAgent 一律 reject」。
    //
    // ⚠️ 用 `as typeof ipc.call` 一次断言，不要用 `@ts-expect-error` ——
    //    那指令是「这里**应该**有类型错」，而这里只是**故意传不同类型**，
    //    加了它反而会在类型能对上时误报「多余的指令」。
    const { ipc } = await import("$lib/ipc");
    const original = ipc.call;
    ipc.call = ((cmd: string, args: unknown) =>
      cmd === "setActiveAgent"
        ? Promise.reject(new Error("模拟失败"))
        : original(cmd as never, args as never)) as typeof ipc.call;

    try {
      store.selectAgent(id);
      await settle();
      expect(store.view.agent?.id, "上报失败不该挡住切换").toBe(id);
    } finally {
      ipc.call = original;
    }
  });
});
