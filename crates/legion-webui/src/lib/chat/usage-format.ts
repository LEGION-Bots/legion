/**
 * ⭐ 本轮 token 用量 / 费用的**格式化**（#1593）—— 消息 footer 用。
 *
 * 纯函数、不依赖 `t()`（单位 `k` / `M` / `$` 是数字记法不是文案）⇒
 * 可以直接单测。文案（「输入 / 输出 / 缓存」）在 `i18n` 里，由组件拼。
 */

/**
 * token 数缩写：`1234` → `1.2k`，`1_234_567` → `1.2M`。
 *
 * ⚠️ `< 1000` 原样给整数（不四舍五入成 `0k`）。
 */
export function formatTokens(n: number): string {
  if (!Number.isFinite(n) || n < 0) return "";
  if (n < 1000) return String(Math.round(n));

  const trim = (x: number) => (Math.round(x * 10) / 10).toString().replace(/\.0$/, "");
  if (n < 1_000_000) return `${trim(n / 1000)}k`;
  return `${trim(n / 1_000_000)}M`;
}

/**
 * 美元金额：`$0.014` / `$1.23`。
 *
 * ## ⚠️ 不能把真花了的钱显示成 `$0`
 *
 * 跟 `formatElapsed` 的「0秒」是同一个坑：一次小调用可能只有 `$0.0004`，
 * 用 `toFixed(2)` 就是 `$0.00` —— 用户会以为「免费」。
 *
 * | 区间 | 小数位 |
 * |---|---|
 * | `>= 1` | 2 位 |
 * | `>= 0.001` | 3 位 |
 * | `< 0.001` 且 `> 0` | 4 位（再小就写 `< $0.0001`，不写成 `$0.0000`） |
 * | `=== 0` | `$0`（这是**真的 0**） |
 */
export function formatUsd(usd: number): string {
  if (!Number.isFinite(usd) || usd < 0) return "";
  if (usd === 0) return "$0";
  if (usd >= 1) return `$${usd.toFixed(2)}`;
  if (usd >= 0.001) return `$${usd.toFixed(3)}`;
  if (usd >= 0.0001) return `$${usd.toFixed(4)}`;
  return "<$0.0001";
}

/**
 * 缓存命中率（0~100 整数）。
 *
 * ⚠️ 三层语义（跟 Rust 的 `TurnUsage.cached_tokens` 一致）：
 * - `cachedTokens === undefined` ⇒ **不知道**（provider 没说）⇒ `undefined`（不显示）
 * - `inputTokens === 0` ⇒ 分母 0 ⇒ 也算不知道
 * - `cachedTokens === 0` ⇒ 真的是 0%
 */
export function cacheHitPct(
  inputTokens: number,
  cachedTokens: number | undefined,
): number | undefined {
  if (cachedTokens === undefined) return undefined;
  if (!Number.isFinite(inputTokens) || inputTokens <= 0) return undefined;
  return Math.round((cachedTokens / inputTokens) * 100);
}
