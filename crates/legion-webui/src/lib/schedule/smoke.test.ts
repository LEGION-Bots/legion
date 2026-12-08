/**
 * ⭐ **真 import 模块的冒烟测试** —— 判据是「加载不炸」，不是「算得对」。
 *
 * ## 为什么需要它（阿平 2026-12-08 踩到的坑）
 *
 * `mock.ts` 的 `let alarms = seed()` 是**模块顶层就执行**的。`seed()` 里要用
 * `WEEKDAY_KEYS` 这个 `const` —— 而它声明在文件后面 ⇒ **TDZ**
 * ⇒ `Cannot access 'WEEKDAY_KEYS' before initialization`
 * ⇒ **整个模块加载失败，快通道白屏**。
 *
 * ⚠️ 那一次 **`tsc` 过、`svelte-check` 过、三道闸门全绿** ——
 * 因为它们**都不执行代码**，只看语法。
 *
 * ⇒ 凡「模块顶层初始化引用了文件后面声明的东西」都是这个形状。
 * 唯一的判据是**真的把模块 import 一次**（import 触顶就执行）。
 *
 * ## 这个文件故意什么都不 mock
 *
 * 不 `vi.mock`、不 `vi.spyOn` —— 一旦把模块替换掉，就不再执行真代码，
 * 也就测不出这个形状。它测的就是「原样加载」这件事。
 */

import { describe, expect, it } from "vitest";

describe("⭐ 模块能加载（顶层初始化不许 TDZ）", () => {
  it("`mock.ts` import 不抛，且立刻有夹具数据", async () => {
    // import 本身就会执行 `let alarms = seed()`；TDZ / 循环依赖 / 顶层抛错
    // 都会在这里炸出来。**别把这段挪进 try 里吞掉**。
    const mod = await import("./mock");

    expect(typeof mod.scheduleMockHandlers.scheduleBoard).toBe("function");

    // 顶层初始化真跑过了 ⇒ 夹具不是空的。
    // 只判「有东西」不判条数：条数会随夹具迭代变，那是 `mock.test.ts` 的事。
    const board = mod.scheduleMockHandlers.scheduleBoard({ range: "lastWeek" });
    expect(board.alarms.length).toBeGreaterThan(0);
    expect(board.days.length).toBeGreaterThan(0);
  });

  it("`layout.ts` / `model.ts` import 不抛（纯函数层同样有顶层 const）", async () => {
    // `layout.ts` 里有 `export const DOT_GAP = 0.14` 这类顶层常量。
    // 现在它们都是字面量、不依赖后文 —— 但**将来有人把某个常量改算出来的**
    // （`const X = build(Y)`，而 `Y` 在文件后面），这条就会红。
    const layout = await import("./layout");
    const model = await import("./model");

    expect(typeof layout.isMissed).toBe("function");
    expect(typeof model.groupByAgent).toBe("function");
  });
});
