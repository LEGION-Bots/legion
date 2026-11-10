/**
 * 耗时格式化 —— **`formatElapsed` 的唯一实现**。
 *
 * ## 为什么单独一个文件
 *
 * 它原来埋在 `ChatMessage.svelte` 里（局部函数）。现在有两个消费者：
 * - trace 折叠条右侧的「实时/定格耗时」（`<ElapsedTicker>` 的 fallback 文案）
 * - 消息 footer 的总耗时（`<TurnStatus>`）
 *
 * 两个消费者 = 两处实现迟早漂移（「8分56秒」 vs 「8分 56秒」）。
 * ⇒ 抽出来，一处改两边对。
 *
 * ## ⚠️ 为什么它不是「纯函数」文件
 *
 * 它依赖 `t()`（文案表）—— 时间单位是**文案**不是代码常量：
 * 中文 `{m}分{s}秒`、英文 `{m}m {s}s`，语序不同。
 * ⇒ 跟 `turn-footer.ts`（真正纯净、无 i18n）分开放，测试成本不同。
 */

import { t } from "$lib/i18n/index.svelte";

/**
 * 把毫秒格式化成「8分56秒」/「1秒」/「340ms」。
 *
 * ## ⚠️ `< 1s` 这一档为什么必须有（2026-10-27 踩过）
 *
 * 原来没有毫秒档，0.4 秒会被四舍五入成**「0秒」** ——
 * **一个显示为 0 的真实数据**，用户会以为没花时间（或者是假的）。
 *
 * 当时的处理是「< 60s 整块不显示」把问题藏起来，但那是
 * **为了遮一个格式化缺陷而丢掉真数据**（煊 2026-10-27 拍板去掉）。
 * ⇒ 修格式化本身，不加显示门槛。
 */
export function formatElapsed(ms: number): string {
  // < 1 秒：直接给毫秒，不四舍五入成「0秒」
  if (ms < 1000) return `${Math.round(ms)}ms`;

  const total = Math.round(ms / 1000);
  const m = Math.floor(total / 60);
  const s = total % 60;

  // ⚠️ 单位和语序都从文案表来（`{m}分{s}秒` / `{m}m {s}s`），不在代码里拼
  const c = t().chat;
  const fill = (tpl: string, vars: Record<string, number>) =>
    tpl.replace(/\{(\w+)\}/g, (_, k: string) => String(vars[k] ?? ""));

  if (m === 0) return fill(c.elapsedSec, { s });
  if (s === 0) return fill(c.elapsedMin, { m });
  return fill(c.elapsedMinSec, { m, s });
}
