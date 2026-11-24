import { describe, expect, it } from "vitest";
import { scrollDelta, wheelScroll } from "./tabbar-scroll.js";

/**
 * tab 条的横向滚动逻辑（#974 第二次返工）。
 *
 * ⚠️ 这些是**纯数字**，跟 DOM 无关 —— 但每一条都对应一个在真浏览器里量过的行为。
 * 之前这些逻辑埋在组件里，只能靠人工点，于是「点着像没事」和「真的有事」分不开。
 */

describe("scrollDelta：把 active tab 蹭进视野", () => {
  const view = { left: 100, right: 500 };

  it("完全在视野内 ⇒ 不动（返回 0）", () => {
    expect(scrollDelta(view, { left: 200, right: 300 })).toBe(0);
  });

  it("正好贴满视野 ⇒ 也不动（边界不算越界）", () => {
    expect(scrollDelta(view, { left: 100, right: 500 })).toBe(0);
  });

  it("左边被切 ⇒ 返回负值（要往左滚回去）", () => {
    // tab 左边 60，比视野左边界 100 少 40 ⇒ 要往左滚 40
    expect(scrollDelta(view, { left: 60, right: 300 })).toBe(-40);
  });

  it("右边被切 ⇒ 返回正值（要往右滚）", () => {
    // tab 右边 560，比视野右边界 500 多 60 ⇒ 要往右滚 60
    expect(scrollDelta(view, { left: 300, right: 560 })).toBe(60);
  });

  it("比视野还宽的 tab ⇒ 优先对齐左边（左边看得见更重要）", () => {
    // 左边超了先修左边，右边的事下一轮再说 —— 不能两个都修
    expect(scrollDelta(view, { left: 50, right: 900 })).toBe(-50);
  });
});

describe("wheelScroll：竖向滚轮转横向", () => {
  /** 一个典型场景：内容 712，可见 575 ⇒ max = 137 */
  const box = (scrollLeft: number) => ({ scrollWidth: 712, clientWidth: 575, scrollLeft });
  const MAX = 137;

  it("⚠️ 回归：还剩一点距离时必须能滚到（不是整下丢掉）", () => {
    // 真机测出来的 bug —— 原来判的是 `scrollLeft + deltaY` 会不会越界，
    // 于是在 132（max=137）时一步 +80 被判成越界 ⇒ 返回 null ⇒ 剩下 5px 永远滚不到。
    expect(wheelScroll(box(132), { deltaX: 0, deltaY: 80 })).toBe(MAX);
  });

  it("中间位置：正常推进，不夹", () => {
    expect(wheelScroll(box(50), { deltaX: 0, deltaY: 40 })).toBe(90);
    expect(wheelScroll(box(50), { deltaX: 0, deltaY: -40 })).toBe(10);
  });

  it("step 超过剩余距离 ⇒ 夹到 max（不是返回越界值）", () => {
    expect(wheelScroll(box(100), { deltaX: 0, deltaY: 999 })).toBe(MAX);
  });

  it("已经在最右还往右滚 ⇒ 返回 null（放行给外层，否则像卡死）", () => {
    expect(wheelScroll(box(MAX), { deltaX: 0, deltaY: 80 })).toBeNull();
  });

  it("已经在最左还往左滚 ⇒ 返回 null", () => {
    expect(wheelScroll(box(0), { deltaX: 0, deltaY: -80 })).toBeNull();
  });

  it("已经贴边但反方向滚 ⇒ 照常滚（贴边只挡那一个方向）", () => {
    expect(wheelScroll(box(MAX), { deltaX: 0, deltaY: -80 })).toBe(MAX - 80);
    expect(wheelScroll(box(0), { deltaX: 0, deltaY: 80 })).toBe(80);
  });

  it("原生横向滚（触控板）⇒ 返回 null，不拦", () => {
    expect(wheelScroll(box(50), { deltaX: 60, deltaY: 10 })).toBeNull();
  });

  it("没溢出（tab 很少）⇒ 返回 null，竖向 delta 留给外层", () => {
    const noOverflow = { scrollWidth: 400, clientWidth: 575, scrollLeft: 0 };
    expect(wheelScroll(noOverflow, { deltaX: 0, deltaY: 80 })).toBeNull();
  });

  it("刚好装得下（相等）⇒ 也算没溢出", () => {
    const exact = { scrollWidth: 575, clientWidth: 575, scrollLeft: 0 };
    expect(wheelScroll(exact, { deltaX: 0, deltaY: 80 })).toBeNull();
  });
});
