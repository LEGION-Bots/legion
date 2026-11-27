/**
 * 补全面板的**滚动判据层**（纯函数，无 DOM）。
 *
 * ⚠️ 为什么单独一个文件：`TriggerPalette` 的选中项靠 `activeIndex`，
 * 而 `activeIndex` 变化**不会**自己滚动 —— 列表是 `overflow-y-auto max-h-72`，
 * 条目一多，按 ↓ 走到第 7 条以后选中项就整条滑出可视区，
 * 用户看到的是「键盘按了没反应」（2026-11-27 煊报的 bug）。
 *
 * 判据能用数字验，就不该埋在组件里靠真浏览器碰运气 ——
 * 同 `components/dock/tabbar-scroll.ts` 的先例。
 *
 * ⚠️ 为什么不用 `scrollIntoView()`：它会**连带滚动所有祖先**
 * （外层是聊天消息列表，输入框上方那一整片）。这里只改列表自己的
 * `scrollTop` 是唯一不越界的选择。
 */

/** 一条纵向区间。用 `{top,bottom}` 而不是 `DOMRect`，是为了能直接造样本。 */
export interface Span {
	top: number;
	bottom: number;
}

/**
 * 把 `item` 完全蹭进 `view` 要改多少 `scrollTop`。返回 `0` = 不用动。
 *
 * ⚠️ 负数 = 往上滚（`item.top` 被视野上沿切掉了）。
 *
 * ⚠️ 两个方向**都**要管：只用 `↓` 时确实只往下滚，但 `↑` 从底部往回走、
 * 以及「过滤后条目变少、选中项被夹回第一条」时都需要往回滚。
 *
 * ⚠️ `item` 比 `view` 还高时（本项目不会：条目最高约 48px、视口 288px）
 * 先满足**顶部对齐** —— 至少能看到开头那行字，比看到结尾强。
 */
export function scrollDeltaY(view: Span, item: Span): number {
	if (item.top < view.top) return item.top - view.top;
	if (item.bottom > view.bottom) return item.bottom - view.bottom;
	return 0;
}
