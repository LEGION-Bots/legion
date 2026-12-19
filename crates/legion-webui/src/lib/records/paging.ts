/**
 * **记录查询 · 聊天记录翻页**（纯函数，可 vitest）。
 *
 * ## 为什么单独一个文件
 *
 * 后端 `agentGetMessages` 返回的 `TurnBrief[]` 是 **新的在前**（`seq` 倒序），
 * 下一页的 `beforeSeq` 必须拿**本页最后一条**的 `cursor`（最老的那条）。
 *
 * | 拿错了 | 后果 |
 * |---|---|
 * | `rows[0].cursor`（最新那条） | 每页各自错位一条 ⇒ 页间重复 99 条、总量对不上 |
 * | 首屏根本没存 cursor | 「加载更多」第一行 `if (chatCursor === undefined) return` 直接返回 —— **点了没反应** |
 *
 * 两种都**不报错**。2026-12-19 修的就是第二种（`loadChat` 从未给 `chatCursor` 赋过值）。
 */
import type { TurnBrief } from "$lib/ipc/contract";

/**
 * 一页几条 —— `loadChat` 与 `loadMoreChat` 的 `limit` 必须同一个数。
 *
 * ⚠️ 后端 `TURNS_MAX_PAGE_SIZE = 200`，超过会被 clamp 成 200 —— 那时
 * `rows.length >= CHAT_PAGE_SIZE` 会恒真（按钮永不消失）。100 ≤ 200，安全。
 */
export const CHAT_PAGE_SIZE = 100;

/**
 * 一页 `TurnBrief` → 下一页的 `beforeSeq`。
 *
 * 空页 ⇒ `undefined`（没得翻了）。
 */
export function nextChatCursor(rows: Pick<TurnBrief, "cursor">[]): number | undefined {
  return rows.length > 0 ? rows[rows.length - 1].cursor : undefined;
}

/**
 * 这一页满不满 ⇒ 还可能有没有下一页。
 *
 * 满页 ⇒ 显示「加载更多」；不满 ⇒ 这是最后一页。
 * （满页恰好是最后一页时，会多出一个按钮 —— 点一下拿回空页，按钮消失。可接受。）
 */
export function hasMoreChatPage(rows: readonly unknown[]): boolean {
  return rows.length >= CHAT_PAGE_SIZE;
}
