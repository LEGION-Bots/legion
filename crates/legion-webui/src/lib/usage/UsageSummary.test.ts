import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import UsageSummary from "./UsageSummary.svelte";
import type { UsageStats } from "./model";

const stats: UsageStats = {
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

const html = (s: UsageStats | null): string =>
  render(UsageSummary, { props: { stats: s } }).body;

describe("UsageSummary 组件（SSR，不起浏览器）", () => {
  it("渲染两行：今日 tokens + 累计估算", () => {
    const out = html(stats);
    expect(out).toContain('data-testid="usage-today"');
    expect(out).toContain("今日 46.5M tokens");
    expect(out).toContain("累计估算 ≈ $1.12");
    expect(out).toContain('data-cost-kind="approx"');
  });

  it("全部无价 ⇒ 费用行是 —", () => {
    const out = html({ ...stats, totalUsd: null, unpricedModels: ["m"] });
    expect(out).toContain('data-cost-kind="unavailable"');
    expect(out).toContain("—");
    expect(out).not.toContain("$0");
  });

  it("未读出 ⇒ 两行都 —", () => {
    const out = html(null);
    expect(out).toContain("—");
    expect(out).not.toContain("今日");
  });

  it("hover 明细里带今日请求数和价表日期", () => {
    const out = html(stats);
    expect(out).toContain("今日 395 次请求");
    expect(out).toContain("价表 2026-12-22");
  });
});
