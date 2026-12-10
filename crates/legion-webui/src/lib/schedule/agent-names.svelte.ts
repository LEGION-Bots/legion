/**
 * **agent id → 显示名** —— 闹钟模块用的那一份（现在是薄委托层）。
 *
 * ## ⭐ 2026-12-09 收敛：统一走 `managers.agents.labelOf(id)`
 *
 * 格式规则（`Nickname(ID)`）住在 `$lib/agent/label.ts`，
 * roster 与 nickname 的真源住在 `wb.profiles`，
 * 两者由 `getManagers().agents.labelOf(id)` 串起来 —— 本文件**不再自己缓存一份**。
 *
 * ### 为什么不再 `list()` 拉一份（治的是老毛病）
 *
 * 原来这里 `getManagers().agents.list()` 拉一次、存 `id → name`，
 * 和 todo 的 `agent-ids.svelte.ts` 各缓存一份 roster —— 一个值两个事实源。
 * 而 `list()` 那条给的 `instance.name` 是 `nickname || id`（Rust 合并好的），
 * **拿不到独立 nickname**，根本渲不出 `Nickname(ID)`。
 *
 * ⇒ 现在 `nameOf` 直接委托 `labelOf(id)`：它从真源读 nickname、现算，
 * `wb.profiles` 是 `$state`，`loadAgents()` 填上后显示自动跟上，不用 `load()`/重试。
 *
 * ### `load()` 为什么还在（兼容壳，不是没用）
 *
 * `SchedulePanel.svelte` 在 `onMount` 里调 `void agentNames.load()`。
 * 该文件正由另一路在改，本 PR 不碰它 ⇒ 这里保留 `load()` 作为**幂等 no-op**，
 * 让那边不改也能跑。等那边下次动到时，可以顺手把这个调用删掉。
 */
import { getManagers } from "$lib/managers/managers.svelte";

/**
 * id → 统一显示名 `Nickname(ID)`。**找不到 nickname 就返回裸 id**
 * （agent 已删 / 还没扫到，都是真实状态，不是 bug）。
 */
export function agentNamesOf(id: string): string {
  return getManagers().agents.labelOf(id);
}

export const agentNames = {
  nameOf: agentNamesOf,
  /**
   * 全量 roster 的 id —— **面板 union 空组用**。
   *
   * ⚠️ 走 `agents.list()`（manager 唯一对外的 roster 出口），不做第二份缓存。
   * 每条 `AgentRow.instance.id` 就是裸 id（不带 `agent:` 前缀），跟闹钟的
   * `agentId` 同形状，可直接 union。
   */
  allIds: async (): Promise<string[]> => {
    const rows = await getManagers().agents.list();
    return rows.map((r) => r.instance.id);
  },
  /** 兼容 no-op：roster 现在是响应式真源，不需要预拉。 */
  load: async (): Promise<void> => {},
  /** 兼容字段：没有「拉取失败」这回事了（真源读不到就是裸 id，不炸界面）。 */
  get failed(): boolean {
    return false;
  },
};
