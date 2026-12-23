/**
 * ⭐ 侧栏底部用量摘要 —— 纯逻辑（无 runes / 无 DOM / 无 IPC），可 vitest。
 *
 * 数据源：`legion_core::local_server::usage_ledger::stats`（router 旁路账本，含 refine）。
 * 这里只把数字变成「今日 46.5M tokens / 累计估算 ≈ $1.12」这类文案 ——
 * 不重新算价、不编数据。
 *
 * ## 三条口径（跟后端一致，别在这里另造一份）
 *
 * - 今日 = 本地时区当天 00:00 起；`todayTokens = input（含缓存）+ output`
 * - `totalUsd === null` ⇒ 所有模型都查不到价 ⇒ 显示 `—`（**绝不显示 $0**）
 * - `unpricedModels` 非空 ⇒ 有模型无价，`totalUsd` 只是下限 ⇒ 用 `≥`
 */

import type { Messages } from "$lib/i18n/messages/zh";
import { formatTokens, formatUsd } from "$lib/chat/usage-format";

/** 跟 Rust `usage_ledger::UsageStats` 同形（camelCase）。 */
export type UsageStats = {
  todayInputTokens: number;
  todayOutputTokens: number;
  todayTokens: number;
  /** `null` = 今天有 provider 没说缓存量（不知道，不是 0） */
  todayCachedTokens: number | null;
  todayCalls: number;
  totalTokens: number;
  /** `null` = 所有模型都无价（不知道）；无记录 = 0 */
  totalUsd: number | null;
  /** 价表查不到的模型；非空 ⇒ totalUsd 只是下限 */
  unpricedModels: string[];
  priceSource: string | null;
  priceUpdatedAt: string | null;
};

export type UsageCostKind = "approx" | "atLeast" | "unavailable";

export type UsageView = {
  todayText: string;
  costText: string;
  costKind: UsageCostKind;
};

/**
 * 侧栏那两行字（已按当前语言拼好）。
 *
 * ⚠️ `stats === null` = 还没读到 / 读失败 ⇒ 两行都给占位 `—`（不是 0）。
 */
export function usageView(stats: UsageStats | null, m: Messages): UsageView {
  if (!stats) {
    return {
      todayText: m.usage.noData,
      costText: m.usage.noData,
      costKind: "unavailable",
    };
  }
  const costKind: UsageCostKind =
    stats.totalUsd === null
      ? "unavailable"
      : stats.unpricedModels.length > 0
        ? "atLeast"
        : "approx";
  const costText =
    stats.totalUsd === null
      ? m.usage.noData
      : (costKind === "atLeast" ? m.usage.costAtLeast : m.usage.costApprox).replace(
          "{usd}",
          formatUsd(stats.totalUsd),
        );
  return {
    todayText: m.usage.today.replace("{n}", formatTokens(stats.todayTokens)),
    costText,
    costKind,
  };
}

/**
 * 悬停提示（多行）：今日明细 / 累计 tokens / 无价模型 / 价表日期。
 *
 * ⚠️ 今日缓存未知时不写「缓存 0」—— 用不带缓存的文案（不冒充 0）。
 */
export function usageTooltip(stats: UsageStats | null, m: Messages): string {
  if (!stats) return m.usage.noData;
  const inText = formatTokens(stats.todayInputTokens);
  const outText = formatTokens(stats.todayOutputTokens);
  const calls = String(stats.todayCalls);
  const todayDetail =
    stats.todayCachedTokens === null
      ? m.usage.todayDetailNoCache
          .replace("{calls}", calls)
          .replace("{in}", inText)
          .replace("{out}", outText)
      : m.usage.todayDetail
          .replace("{calls}", calls)
          .replace("{in}", inText)
          .replace("{cached}", formatTokens(stats.todayCachedTokens))
          .replace("{out}", outText);
  const lines = [
    todayDetail,
    m.usage.totalDetail.replace("{total}", formatTokens(stats.totalTokens)),
  ];
  if (stats.unpricedModels.length > 0) {
    lines.push(m.usage.unpricedHint.replace("{n}", String(stats.unpricedModels.length)));
  }
  if (stats.priceUpdatedAt) {
    lines.push(
      m.usage.priceHint
        .replace("{date}", stats.priceUpdatedAt)
        .replace("{source}", stats.priceSource ?? ""),
    );
  }
  return lines.join("\n");
}
