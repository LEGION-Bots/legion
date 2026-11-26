import { describe, expect, it } from "vitest";
import { formatDuration, THRESHOLD_PRESETS, thresholdIndex } from "./format";

/**
 * 在场感知的格式化层（#155）。
 *
 * ⚠️ 这里**不测状态判断** —— 那是 Rust 的事（`evaluate_presence`，20 条单测）。
 * 这里只测「数怎么变成人看的字」，因为它有边界值（59/60、负数），
 * 靠肉眼点不出来。
 */

describe("formatDuration", () => {
  it("60 秒以下用秒", () => {
    expect(formatDuration(0)).toEqual({ value: 0, unit: "s" });
    expect(formatDuration(10)).toEqual({ value: 10, unit: "s" });
    expect(formatDuration(59)).toEqual({ value: 59, unit: "s" });
  });

  it("60 秒起换算成分钟（向上取整到分钟边界）", () => {
    expect(formatDuration(60)).toEqual({ value: 1, unit: "m" });
    expect(formatDuration(90)).toEqual({ value: 1, unit: "m" });
    expect(formatDuration(600)).toEqual({ value: 10, unit: "m" });
    expect(formatDuration(1800)).toEqual({ value: 30, unit: "m" });
  });

  it("小数秒向下取整（不显示「0.7 秒」）", () => {
    expect(formatDuration(0.9)).toEqual({ value: 0, unit: "s" });
    expect(formatDuration(59.9)).toEqual({ value: 59, unit: "s" });
  });

  it("负数钳到 0 —— 显示「-3 秒前」比显示「刚刚」更糟", () => {
    expect(formatDuration(-1)).toEqual({ value: 0, unit: "s" });
    expect(formatDuration(-999)).toEqual({ value: 0, unit: "s" });
  });
});

describe("THRESHOLD_PRESETS", () => {
  it("第一档是 10 秒 —— 验收必需（不然要等 10 分钟才看得到「离开」）", () => {
    expect(THRESHOLD_PRESETS[0]).toBe(10);
  });

  it("严格递增 —— 档位乱序会让设置页的选中态指错", () => {
    for (let i = 1; i < THRESHOLD_PRESETS.length; i++) {
      expect(THRESHOLD_PRESETS[i]).toBeGreaterThan(THRESHOLD_PRESETS[i - 1]);
    }
  });

  it("每一档都在后端允许的 10–1800 范围内（超了会被钳，界面就会和实际不符）", () => {
    for (const s of THRESHOLD_PRESETS) {
      expect(s).toBeGreaterThanOrEqual(10);
      expect(s).toBeLessThanOrEqual(1800);
    }
  });

  it("包含默认值 600（不然默认值在界面上没有选中项）", () => {
    expect(THRESHOLD_PRESETS).toContain(600);
  });
});

describe("thresholdIndex", () => {
  it("已知档位返回下标", () => {
    expect(thresholdIndex(10)).toBe(0);
    expect(thresholdIndex(600)).toBe(4);
    expect(thresholdIndex(1800)).toBe(5);
  });

  it("不在档位里的值返回 -1（设置页据此不选中任何一项，而不是假装选第一个）", () => {
    expect(thresholdIndex(587)).toBe(-1);
    expect(thresholdIndex(0)).toBe(-1);
  });
});
