/**
 * MCP 界面的**纯函数层** —— 分组 / 筛选 / 格式化 / 成本分档。
 *
 * ## 为什么单独放
 *
 * 判据（AGENTS.md §2.4）：**一段逻辑只能在浏览器里点着看、写不出单测 ⇒ 它该被挪出组件**。
 *
 * 这里全是可单测的推导，组件只管渲染。store 只管调 IPC + 接 `$state`。
 */

import type { HubEntry } from "./hub/types";
import type { CostBreakdown, McpCost } from "./mock-installed";

/* ══════════════════════════════════════════════════════════
   来源筛选
   ══════════════════════════════════════════════════════════ */

/** 所有出现过的来源 id（用于画筛选条） */
export function sourceIds(entries: HubEntry[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const e of entries) {
    if (!seen.has(e.source)) {
      seen.add(e.source);
      out.push(e.source);
    }
  }
  return out;
}

/** 每个来源有多少条 */
export function countBySource(entries: HubEntry[]): Record<string, number> {
  const out: Record<string, number> = {};
  for (const e of entries) {
    out[e.source] = (out[e.source] ?? 0) + 1;
  }
  return out;
}

/**
 * 按来源筛选。
 *
 * ⚠️ `"all"` 是**特殊值**，不是某个来源的 id —— 所以不能写成
 * `entries.filter(e => e.source === filter)`，那样 `"all"` 会筛出空。
 */
export function filterBySource(entries: HubEntry[], filter: string): HubEntry[] {
  if (filter === ALL_SOURCES) return entries;
  return entries.filter((e) => e.source === filter);
}

export const ALL_SOURCES = "all";

/** 按名字 / 描述模糊搜（大小写不敏感） */
export function searchEntries(entries: HubEntry[], query: string): HubEntry[] {
  const q = query.trim().toLowerCase();
  if (q === "") return entries;
  return entries.filter((e) => {
    const hay = (e.name + " " + (e.title ?? "") + " " + e.description).toLowerCase();
    return hay.includes(q);
  });
}

/* ══════════════════════════════════════════════════════════
   成本显示
   ══════════════════════════════════════════════════════════ */

/**
 * token 数量 → 人能一眼读的量级。
 *
 * | 输入 | 输出 |
 * |---|---|
 * | 0 | `0` |
 * | 154 | `154` |
 * | 1466 | `1.5k` |
 * | 88061 | `88.1k` |
 *
 * ⚠️ **别四舍五入到整数** —— `88k` 和 `88.1k` 对「要不要细看」这个判断没差别，
 * 但 `1.5k` 和 `2k` 有（后者看起来是前者的 1.3 倍，实际只差 0.5）。
 */
export function formatTokens(n: number): string {
  if (!Number.isFinite(n) || n < 0) return "—";
  if (n < 1000) return String(Math.round(n));
  const k = n / 1000;
  // 一位小数就够：88.1k / 1.5k / 100.0k
  return k.toFixed(1) + "k";
}

/**
 * 成本高低的三档 —— **只用来着色，不用来做判断**。
 *
 * ⚠️ 判据（#340）：**不写「超过 X 就警告」的红线**。
 * 88k 对只用 tushare 的股票 agent 可能完全合理，对同时挂 5 个 server 的就是灾难 ——
 * 判定权在人，界面只把量级摆出来。
 *
 * 所以这里返回的是「视觉档位」，不是「危险等级」。
 */
export type CostLevel = "low" | "mid" | "high";

export function costLevel(tokens: number): CostLevel {
  if (tokens < 5_000) return "low";
  if (tokens < 30_000) return "mid";
  return "high";
}

/**
 * 成本分解 → 四段的百分比。
 *
 * ⚠️⚠️ **四块，不是三块**。第四块 `jsonOverhead` 是总数减去三块之和，
 * 代表 JSON 结构（重复的 `"name"`、花括号、引号、逗号）的代价。
 *
 * 判据：**不把它显出来，人会以为「三块加起来应该等于总数」**，然后怀疑数字算错了。
 *
 * 实测（#341）：三块相加 1,381，完整 payload 1,666，差 17%。
 */
export interface BreakdownPercent {
  name: number;
  description: number;
  schema: number;
  jsonOverhead: number;
}

export function breakdownPercent(bd: CostBreakdown): BreakdownPercent {
  const total = bd.name + bd.description + bd.schema + bd.jsonOverhead;
  if (total <= 0) {
    return { name: 0, description: 0, schema: 0, jsonOverhead: 0 };
  }
  return {
    name: (bd.name / total) * 100,
    description: (bd.description / total) * 100,
    schema: (bd.schema / total) * 100,
    jsonOverhead: (bd.jsonOverhead / total) * 100,
  };
}

/* ══════════════════════════════════════════════════════════
   已安装列表
   ══════════════════════════════════════════════════════════ */

/**
 * 总账：**只算启用中的**。
 *
 * ⚠️ 停用的不占 context ⇒ 不能算进来。
 * 判据：停用的成本显示 `—` 而不是 `0`（`0` 和「不知道」是两件事）。
 */
export function totalEnabledCost(
  servers: Array<{ enabled: boolean; cost: McpCost | null }>,
): number {
  let sum = 0;
  for (const s of servers) {
    if (s.enabled && s.cost) sum += s.cost.tools_tokens_est;
  }
  return sum;
}

/**
 * 最贵的那个占总账的百分比 —— 用来说明「钱花在哪」。
 *
 * ⚠️ 只有一条 server 时返回 100（不是 0）：那时候「它占全部」是事实。
 */
export function dominantShare(
  servers: Array<{ enabled: boolean; cost: McpCost | null }>,
): number {
  const enabled = servers.filter((s) => s.enabled && s.cost);
  const total = totalEnabledCost(servers);
  if (total <= 0 || enabled.length === 0) return 0;
  const max = Math.max(...enabled.map((s) => s.cost?.tools_tokens_est ?? 0));
  return (max / total) * 100;
}

/** 上下文窗口的估算占比 —— 用来给「吃掉大半」一个参照点 */
export const CONTEXT_WINDOW = 128_000;

export function windowShare(tokens: number): number {
  if (tokens <= 0) return 0;
  return Math.min(100, (tokens / CONTEXT_WINDOW) * 100);
}

/* ══════════════════════════════════════════════════════════
   安装方式
   ══════════════════════════════════════════════════════════ */

/**
 * 安装方式的短标签。
 *
 * ⚠️ 返回的是**机器可读的 kind**，不是文案 —— 文案在 i18n 里。
 * 判据：纯函数里写中文，等于把 i18n 焊死在逻辑层（`platform-module-dev` §7 的坑）。
 */
export type InstallKind = "remote" | "npm" | "pypi" | "oci" | "package";

export function installKind(entry: HubEntry): InstallKind {
  if (entry.install.kind === "remote") return "remote";
  const rt = entry.install.registryType;
  if (rt === "npm") return "npm";
  if (rt === "pypi") return "pypi";
  if (rt === "oci") return "oci";
  return "package";
}
