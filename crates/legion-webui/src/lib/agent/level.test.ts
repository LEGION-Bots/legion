import { describe, expect, it } from "vitest";
import { LEVEL_COEFFICIENT, levelFromCount, thresholdForLevel } from "./level";

/**
 * 等级曲线（issue #443）—— 纯函数，这是最该被钉死的东西。
 *
 * ⚠️ 为什么它值得一整套单测：
 * 曲线写错不会报错、不会崩、界面照常显示 —— **只是所有人都被分错级**。
 * 那种错没人会报「bug」，只会有人觉得「这个等级怪怪的」。
 */
describe("门槛曲线", () => {
  it("门槛 = 10 × n²", () => {
    expect(thresholdForLevel(1)).toBe(10);
    expect(thresholdForLevel(2)).toBe(40);
    expect(thresholdForLevel(3)).toBe(90);
    expect(thresholdForLevel(4)).toBe(160);
    expect(thresholdForLevel(10)).toBe(1000);
  });

  it("0 级 / 负数级没有门槛（不会被当成有效等级）", () => {
    expect(thresholdForLevel(0)).toBe(0);
    expect(thresholdForLevel(-3)).toBe(0);
  });

  it("门槛严格递增 —— 否则会出现「等级升了门槛反而低」", () => {
    for (let n = 1; n < 50; n++) {
      expect(thresholdForLevel(n + 1)).toBeGreaterThan(thresholdForLevel(n));
    }
  });
});

describe("条数 → 等级", () => {
  /**
   * ⭐ 这张表是**手感契约**：改系数或换曲线，这张表必然要跟着改。
   * 改它之前先想清楚「用户的等级会整体变一次」—— 那是产品决定，不是实现细节。
   */
  it.each([
    [0, 0],
    [9, 0],
    [10, 1], // 刚好够 Lv.1
    [39, 1],
    [40, 2], // 刚好够 Lv.2
    [89, 2],
    [90, 3],
    [136, 3], // ← t3 现在的量级
    [159, 3],
    [160, 4],
    [249, 4],
    [250, 5],
    [1000, 10],
  ])("count=%i → Lv.%i", (count, level) => {
    expect(levelFromCount(count).level).toBe(level);
  });

  it("边界是「含」的：刚好等于门槛就升级", () => {
    for (let n = 1; n <= 20; n++) {
      const floor = thresholdForLevel(n);
      expect(levelFromCount(floor).level, `刚好 ${floor} 条该是 Lv.${n}`).toBe(n);
      if (floor > 0) {
        expect(levelFromCount(floor - 1).level, `${floor - 1} 条该还在上一级`).toBe(n - 1);
      }
    }
  });

  it("进度：t3 的真实数字（136 条）应该是 Lv.3 的 66%", () => {
    // 门槛 90 / 下一级 160 ⇒ (136-90)/(160-90) = 46/70 ≈ 0.657
    const lv = levelFromCount(136);
    expect(lv.level).toBe(3);
    expect(lv.currentFloor).toBe(90);
    expect(lv.nextFloor).toBe(160);
    expect(lv.remaining).toBe(24);
    expect(lv.progress).toBeCloseTo(46 / 70, 5);
  });

  it("0 条时进度是「往 Lv.1 走」而不是 NaN", () => {
    const lv = levelFromCount(0);
    expect(lv.level).toBe(0);
    expect(lv.progress).toBe(0);
    expect(lv.remaining).toBe(10);
  });

  it("进度永远在 [0, 1] —— 不能出现 105% 那种条", () => {
    for (const c of [0, 1, 9, 10, 39, 40, 136, 159, 160, 999, 1000, 123456]) {
      const p = levelFromCount(c).progress;
      expect(p, `count=${c} 的进度 ${p}`).toBeGreaterThanOrEqual(0);
      expect(p, `count=${c} 的进度 ${p}`).toBeLessThanOrEqual(1);
    }
  });

  it("大数也不飘（闭式解 + 边界校正）", () => {
    // 门槛(1000) = 10 × 1000² = 10_000_000；门槛(1001) = 10_020_010
    // ⚠️ 我第一版这里把 10_000_010 写成「该是 Lv.1001」—— 错了：
    //    1000 级之后**还差两万条**才升级。测试抓出来的，不是代码 bug。
    expect(levelFromCount(9_999_999).level).toBe(999);
    expect(levelFromCount(10_000_000).level).toBe(1000);
    expect(levelFromCount(10_000_009).level).toBe(1000);
    expect(levelFromCount(10_020_009).level).toBe(1000);
    expect(levelFromCount(10_020_010).level).toBe(1001);
  });

  it("负数和小数不崩（防上游脏数据）", () => {
    expect(levelFromCount(-5).level).toBe(0);
    expect(levelFromCount(136.9).level).toBe(3); // 向下取整
  });

  it("系数是 10 —— 改它等于改所有人的等级，属于产品决定", () => {
    expect(LEVEL_COEFFICIENT).toBe(10);
  });
});
