/**
 * **agent 显示名 —— 格式规则的唯一出口**（煊 2026-12-09 定）。
 *
 * > 统一成一个 getter，所有要显示 agent 名字的地方都走它，
 * > 输出 `Nickname(ID)` 格式。改一次全变。
 *
 * ## 它只管「格式」，不管「数据从哪来」
 *
 * 输入是**已经取到的** nickname 和 id，它不查 roster、不发 IPC、不碰 store。
 * 「谁去拿 nickname」是 {@link AgentManager.labelOf} 的活 —— 数据源只有一个
 * （`wb.profiles`），由 manager 统一装配。这样纯函数可独立单测、边界可控。
 *
 * ## 为什么无昵称要退回裸 id，而不是 `id(id)`
 *
 * - `nickname` 缺省（老 profile 没有 `legion.toml`）= `undefined`，
 *   ⇒ 显示 `adai`，不显示 `adai(adai)`（重复且丑）。
 * - `nickname === id` 同理：用户没起昵称，或起的恰好就是 id，
 *   ⇒ 都退回 `id`。「没起」和「起得一样」在显示上本就该长一样。
 * - ⚠️ 这与 `DiscoveredAgent.nickname` 的契约一致：**缺省不回填成 id**。
 *
 * ## 为什么调用方必须同时传 nickname 和 id 两份
 *
 * Rust `fs_profile_store.rs:344` 把 `name = nickname || id` 合并了，
 * 前端只拿 `name` **分不出**「真没昵称」和「昵称恰好等于 id」。
 * ⇒ 要渲出 `Nickname(ID)`，两份都得有。只喂派生好的 `name` 不够。
 */

/**
 * 把 nickname + id 渲成统一显示名 `Nickname(ID)`。
 *
 * @param nickname 用户起的昵称（**纯显示层，可改**）；`undefined` / 空 / 等于 id ⇒ 退化
 * @param id 目录名（**身份，不可改**）—— 永远出现在括号里（有昵称时）
 */
export function agentLabel(nickname: string | null | undefined, id: string): string {
  if (!nickname || nickname.trim() === "" || nickname === id) return id;
  return `${nickname}(${id})`;
}
