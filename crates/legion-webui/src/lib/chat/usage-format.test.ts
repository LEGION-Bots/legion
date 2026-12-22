import { describe, expect, it } from "vitest";

import { cacheHitPct, formatTokens, formatUsd } from "./usage-format";

describe("formatTokens", () => {
  it("小于 1000 原样给整数", () => {
    expect(formatTokens(0)).toBe("0");
    expect(formatTokens(999)).toBe("999");
  });

  it("k / M 档去掉多余的小数", () => {
    expect(formatTokens(1000)).toBe("1k");
    expect(formatTokens(1530)).toBe("1.5k");
    expect(formatTokens(1_000_000)).toBe("1M");
    expect(formatTokens(1_234_567)).toBe("1.2M");
  });

  it("非法值给空串（不编 0）", () => {
    expect(formatTokens(Number.NaN)).toBe("");
    expect(formatTokens(-1)).toBe("");
  });
});

describe("formatUsd", () => {
  it(">= 1 两位小数", () => {
    expect(formatUsd(1.234)).toBe("$1.23");
  });

  it("小额也要看出真花了钱 —— 不能显示成 $0", () => {
    expect(formatUsd(0.014)).toBe("$0.014");
    expect(formatUsd(0.0004)).toBe("$0.0004");
    expect(formatUsd(0.00001)).toBe("<$0.0001");
  });

  it("真 0 就是 $0", () => {
    expect(formatUsd(0)).toBe("$0");
  });
});

describe("cacheHitPct", () => {
  it("cachedTokens 缺席 ⇒ undefined（不知道，不冒充 0%）", () => {
    expect(cacheHitPct(1000, undefined)).toBeUndefined();
  });

  it("cachedTokens = 0 真的是 0%", () => {
    expect(cacheHitPct(1000, 0)).toBe(0);
  });

  it("正常算百分比（四舍五入到整数）", () => {
    expect(cacheHitPct(1000, 620)).toBe(62);
    expect(cacheHitPct(3, 2)).toBe(67);
  });

  it("输入为 0 ⇒ 不能当分母，给 undefined", () => {
    expect(cacheHitPct(0, 0)).toBeUndefined();
  });
});
