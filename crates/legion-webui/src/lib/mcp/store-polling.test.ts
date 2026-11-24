/**
 * #858 补丁：界面「在飞」那一列的轮询。
 *
 * ## 这里钉的是一个**逻辑死结**，不是一条措辞
 *
 * #925 把门槛写成了「已经有东西在飞才去拉」。可 `inFlight` 正是**拉回来
 * 才知道的** —— 没在飞 ⇒ 不拉 ⇒ 拿不到「现在有了」⇒ 条件永远不成立。
 *
 * 真机症状是最阴的那种（2026-11-24 15:05 实测）：慢调用卡满 30 秒，
 * 那行字**一次都没出现**，而界面上看上去「一切正常」。
 *
 * ## 为什么测的是 store 不是组件
 *
 * 定时器原来写在 `McpPanel.svelte` 的 `onMount` 里。这仓库没有组件级测试
 * 基建（`vitest` 只跑 `src/**\/*.test.ts`，没有 testing-library），
 * **组件里的定时器钉不住** —— 于是抽成 store 的方法，这里用假定时器跑。
 *
 * ⚠️ 老老实实说一句：下面这些用例是**对着新实现**写的。红是谁给的？
 * 不是「在旧代码上跑红」给的（旧的写在组件里，跑不了），而是**变异注入**
 * 给的 —— 把 `view !== "installed"` 换回 `!installed.some(s => s.inFlight)`
 * 那条老条件，第 1、2、3 条必须红。见 PR body 里的记录。
 */
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";

const h = vi.hoisted(() => ({
  /** 每次 IPC 命令名，按调用顺序 */
  calls: [] as string[],
  /** `listMcpServers` 要返回的内容（每个用例自己摆） */
  installed: [] as unknown[],
}));

vi.mock("$lib/ipc", () => ({
  ipc: {
    call: async (cmd: string) => {
      h.calls.push(cmd);
      if (cmd === "listMcpServers") return h.installed;
      return [];
    },
  },
}));

import { createMcpStore } from "./store.svelte";

/** 只造 `inFlight` 这一个维度，其余字段给最小真值 */
function server(id: string, inFlight: { calls: number; oldestMs: number } | null) {
  return { id, name: id, configPresent: true, attachedToMe: true, tools: 1, inFlight };
}

const listCalls = () => h.calls.filter((c) => c === "listMcpServers").length;

beforeEach(() => {
  vi.useFakeTimers();
  h.calls.length = 0;
  h.installed = [];
});

afterEach(() => {
  vi.useRealTimers();
});

describe("startInFlightPolling（#858）", () => {
  it("一个调用都没在飞的时候，照样每秒去拉 —— 否则新起的调用永远看不见", async () => {
    const store = createMcpStore();
    h.installed = [server("a", null)];

    // 用户切到「已安装」并停在那儿
    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);
    const before = listCalls();

    const stop = store.startInFlightPolling(1000);

    await vi.advanceTimersByTimeAsync(1000);
    expect(listCalls()).toBe(before + 1);

    await vi.advanceTimersByTimeAsync(2000);
    expect(listCalls()).toBe(before + 3);

    stop();
  });

  it("新起的调用会在下一秒进到 state —— 「看得见」这件事的判据", async () => {
    const store = createMcpStore();
    h.installed = [server("a", null)];

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);
    // 前提真的成立了：此刻界面上「没有东西在飞」—— 老实现正是在这里停手
    expect(store.installed[0].inFlight).toBeNull();

    const stop = store.startInFlightPolling(1000);

    // 有人开始了一次 30 秒的调用
    h.installed = [server("a", { calls: 1, oldestMs: 4000 })];
    await vi.advanceTimersByTimeAsync(1000);

    expect(store.installed[0].inFlight).toEqual({ calls: 1, oldestMs: 4000 });

    stop();
  });

  it("数字会涨：每拍都重新读后端的 oldestMs，不是把第一次的值冻住", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { calls: 1, oldestMs: 1000 })];

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);
    const stop = store.startInFlightPolling(1000);

    expect(store.installed[0].inFlight?.oldestMs).toBe(1000);

    h.installed = [server("a", { calls: 1, oldestMs: 2000 })];
    await vi.advanceTimersByTimeAsync(1000);
    expect(store.installed[0].inFlight?.oldestMs).toBe(2000);

    h.installed = [server("a", { calls: 1, oldestMs: 3000 })];
    await vi.advanceTimersByTimeAsync(1000);
    expect(store.installed[0].inFlight?.oldestMs).toBe(3000);

    stop();
  });

  /* ── 两条反向控制：证明上面那几条不是「只要有个定时器就绿」 ── */

  it("反向控制一：stop() 之后一拍都不许再拉（否则是永远不死的定时器）", async () => {
    const store = createMcpStore();
    /*
     * ⚠️ 这里**故意让它在飞** —— 这条控的是「stop() 有没有真的停」，
     * 不是控上面那个死结。如果拿「没在飞」的状态去控，它会跟着死结一起红，
     * 就分不清红的是哪条逻辑了。
     */
    h.installed = [server("a", { calls: 1, oldestMs: 1000 })];
    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startInFlightPolling(1000);
    await vi.advanceTimersByTimeAsync(1000);
    const during = listCalls();
    expect(during).toBeGreaterThan(0);

    stop();
    await vi.advanceTimersByTimeAsync(5000);
    expect(listCalls()).toBe(during);
  });

  it("反向控制二：人不在「已安装」这一页时，一拍都不拉（省掉每秒扫盘）", async () => {
    const store = createMcpStore();
    h.installed = [server("a", null)];

    // 默认视图是「发现」（hub），没人看已安装列表
    store.setView("hub");
    await vi.advanceTimersByTimeAsync(0);
    const before = listCalls();

    const stop = store.startInFlightPolling(1000);
    await vi.advanceTimersByTimeAsync(3000);

    expect(listCalls()).toBe(before);
    stop();
  });
});
