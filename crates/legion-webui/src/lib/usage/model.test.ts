import { describe, expect, it } from "vitest";
import { usageView, usageTooltip, type UsageStats } from "./model";
import { zh } from "$lib/i18n/messages/zh";
import { en } from "$lib/i18n/messages/en";

const base: UsageStats = {
  todayInputTokens: 46_212_327,
  todayOutputTokens: 287_462,
  todayTokens: 46_499_789,
  todayCachedTokens: 44_505_536,
  todayCalls: 395,
  totalTokens: 46_499_789,
  totalUsd: 1.124,
  unpricedModels: [],
  priceSource: "supplement",
  priceUpdatedAt: "2026-12-22",
};

describe("侧栏用量摘要 —— 两行文案", () => {
  it("正常：今日 tokens + 累计估算 ≈ $", () => {
    const v = usageView(base, zh);
    expect(v.todayText).toBe("今日 46.5M tokens");
    expect(v.costText).toBe("累计估算 ≈ $1.12");
    expect(v.costKind).toBe("approx");
  });

  it("零用量显示真零（不是 —）", () => {
    const v = usageView(
      {
        ...base,
        todayInputTokens: 0,
        todayOutputTokens: 0,
        todayTokens: 0,
        todayCachedTokens: 0,
        todayCalls: 0,
        totalTokens: 0,
        totalUsd: 0,
      },
      zh,
    );
    expect(v.todayText).toBe("今日 0 tokens");
    expect(v.costText).toBe("累计估算 ≈ $0");
  });

  it("有模型无价 ⇒ ≥（只是下限）", () => {
    const v = usageView({ ...base, unpricedModels: ["mystery-model"] }, zh);
    expect(v.costKind).toBe("atLeast");
    expect(v.costText).toBe("累计估算 ≥ $1.12");
  });

  it("全部模型无价（totalUsd=null）⇒ —，绝不显示 $0", () => {
    const v = usageView({ ...base, totalUsd: null, unpricedModels: ["m"] }, zh);
    expect(v.costKind).toBe("unavailable");
    expect(v.costText).toBe("—");
    expect(v.costText).not.toContain("$0");
    expect(v.todayText).toBe("今日 46.5M tokens"); // 今日 token 不受无价影响
  });

  it("还没读到（null）⇒ 两行都是 —", () => {
    const v = usageView(null, zh);
    expect(v.todayText).toBe("—");
    expect(v.costText).toBe("—");
  });

  it("英文同形", () => {
    const v = usageView(base, en);
    expect(v.todayText).toBe("Today 46.5M tokens");
    expect(v.costText).toBe("Est. total ≈ $1.12");
  });
});

describe("悬停明细", () => {
  it("带缓存命中数 / 累计 / 价表日期", () => {
    const tip = usageTooltip(base, zh);
    expect(tip).toContain("今日 395 次请求");
    expect(tip).toContain("输入 46.2M（缓存 44.5M）/ 输出 287.5k");
    expect(tip).toContain("累计 46.5M tokens");
    expect(tip).toContain("价表 2026-12-22（supplement）");
    expect(tip).not.toContain("查不到价");
  });

  it("缓存未知 ⇒ 不写「缓存 0」", () => {
    const tip = usageTooltip({ ...base, todayCachedTokens: null }, zh);
    expect(tip).toContain("输入 46.2M / 输出 287.5k");
    expect(tip).not.toContain("缓存 0");
    expect(tip).not.toContain("缓存 ");
  });

  it("有模型无价 ⇒ 提示里说清有几个", () => {
    const tip = usageTooltip({ ...base, unpricedModels: ["a", "b"] }, zh);
    expect(tip).toContain("另有 2 个模型查不到价");
  });

  it("未读出 ⇒ —", () => {
    expect(usageTooltip(null, zh)).toBe("—");
  });
});
