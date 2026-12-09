/**
 * `model.ts::panelData` —— 真机上「画什么」的四象限。
 *
 * ## 为什么这些判据值得单独一个文件
 *
 * 这段判断以前是 `SchedulePanel.svelte` 里两颗布尔：
 *
 * ```ts
 * const unwired = $derived(!boardProp && isTauri && scheduleStore.state !== "ready");
 * const loadFailed = $derived(unwired && scheduleStore.state === "error");
 * ```
 *
 * 它把**两种情况**压成同一个分支：
 *
 * | 情况 | 手上有没有能用的数据 |
 * |---|---|
 * | 首次打开、第一份还没到 | 没有 |
 * | 已看过、切了范围、刷新失败 | **有**（但是上一个范围的） |
 *
 * 压成一个分支 ⇒ 只能是「一条都不画」（`draw = !unwired`）。于是：
 *
 * - store 特意保留旧数据（注释写着「清空会让用户以为闹钟都没了」）—— 用意被界面抵消；
 * - 而真照着「有数据就画」改，又会画出一张**属于旧范围**的板，列名日期全不对。
 *
 * 两个极端都错，是因为分界不是「有没有数据」，而是**这份数据属不属于当前 range**。
 * t3 在 #1424 review 里提的是前一半；后一半是我改的时候踩出来的。
 */
import { describe, expect, it } from "vitest";
import { panelData, type ScheduleLoadState, type ScheduleRange } from "./model";

/**
 * 简写：真机、没传 prop，状态和归属由参数定。
 *
 * ⚠️ `boardRange` 显式写出来 —— 它正是被测的那个维度。漏了它，
 * 这条测试就跟旧版的 `unwired` 一样分不清两种失败。
 */
const shell = (state: ScheduleLoadState, boardRange: ScheduleRange | null, range: ScheduleRange) =>
  panelData({ hasProp: false, inShell: true, state, boardRange, range });

describe("panelData —— 真机上画什么", () => {
  it("数据不从 store 来（外层给 prop / 快通道）⇒ 不归它管", () => {
    // ⚠️ 两个条件**分别**证明，不能一起枚举。
    // 我第一版写了个嵌套循环把 (hasProp, inShell) 四种组合都当成「不归它管」——
    // `hasProp=false && inShell=true` 恰恰就是**真机路径**，它当然要管。
    // 测试自己会红，但红的是测试。
    for (const state of ["idle", "loading", "ready", "error"] as ScheduleLoadState[]) {
      // ① 外层给了 board：数据不是 store 的
      expect(
        panelData({ hasProp: true, inShell: true, state, boardRange: null, range: "nextMonth" }),
        `hasProp=true state=${state}`,
      ).toEqual({ banner: "none", draw: true, stale: false });
      // ② 快通道（vite，没壳）：数据来自 mock handler
      expect(
        panelData({ hasProp: false, inShell: false, state, boardRange: null, range: "nextMonth" }),
        `inShell=false state=${state}`,
      ).toEqual({ banner: "none", draw: true, stale: false });
    }
  });

  it("ready ⇒ 照常画，不出横幅（空板 = 真的没有闹钟）", () => {
    expect(shell("ready", "nextMonth", "nextMonth")).toEqual({
      banner: "none",
      draw: true,
      stale: false,
    });
    // ready 但归属对不上：只可能是用户刚切了范围、新请求还在路上。
    // 照样画 —— 下面那条 loading 判据管不着它，因为 state 没降级（见 store）。
    expect(shell("ready", "today", "nextMonth")).toEqual({
      banner: "none",
      draw: true,
      stale: false,
    });
  });

  it("⚠️ 失败 + 手上是**当前范围**的数据 ⇒ 照常画，横幅说清是上次的", () => {
    // 这是 t3 报的那条：store 保留旧数据、面板却一条不画，两边用意相反。
    expect(shell("error", "nextMonth", "nextMonth")).toEqual({
      banner: "error",
      draw: true,
      stale: true,
    });
  });

  it("⚠️ 失败 + 手上是**另一个范围**的数据 ⇒ 一条都不能画", () => {
    // 这是「有数据就画」会撒的谎：范围已经切了，这份板是上次那张，
    // 列名（今天 / 未来一月）和日期格子全不对 —— 比空更骗人。
    expect(shell("error", "today", "nextMonth")).toEqual({
      banner: "error",
      draw: false,
      stale: false,
    });
  });

  it("失败 + 从来没成功过 ⇒ 不画", () => {
    expect(shell("error", null, "nextMonth")).toEqual({
      banner: "error",
      draw: false,
      stale: false,
    });
  });

  it("idle / loading ⇒ 不画，说「正在读」", () => {
    for (const state of ["idle", "loading"] as ScheduleLoadState[]) {
      expect(shell(state, null, "nextMonth")).toEqual({
        banner: "loading",
        draw: false,
        stale: false,
      });
    }
  });

  it("⭐ 任何组合都不许出现「画着东西却不说它是旧的」或「画不出来又不说」", () => {
    // 这条是上面几条的抽象：单看每个用例都可能漏一个格子，
    // 这条把 4 状态 × 3 归属 × 3 范围全枚举一遍，只查两个不变量。
    const states: ScheduleLoadState[] = ["idle", "loading", "ready", "error"];
    const ranges: ScheduleRange[] = ["thisWeek", "lastWeek", "today", "nextMonth"];
    const boardRanges: (ScheduleRange | null)[] = [null, ...ranges];
    for (const state of states) {
      for (const boardRange of boardRanges) {
        for (const range of ranges) {
          const got = shell(state, boardRange, range);
          const where = `state=${state} boardRange=${boardRange} range=${range}`;

          // ① 画了旧数据就必须说（stale ⇒ 有横幅）
          if (got.stale) expect(got.banner, where).not.toBe("none");
          // ② 什么都不画就必须有话说（不能既空白又不解释）
          if (!got.draw) expect(got.banner, where).not.toBe("none");
          // ③ stale 只可能发生在失败时
          if (got.stale) expect(state, where).toBe("error");
          // ④ 没失败就不许说 stale
          if (state !== "error") expect(got.stale, where).toBe(false);
        }
      }
    }
  });
});
