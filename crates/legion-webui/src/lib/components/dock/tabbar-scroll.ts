/**
 * tab 条**横向滚动**的两块纯逻辑（#974 第二次返工）。
 *
 * 为什么要单独一个文件：这两件事都能用数字验，不该埋在组件里靠真浏览器碰运气。
 * `DockTabBar.svelte` 只负责把 DOM 的 `getBoundingClientRect()` 喂进来。
 *
 * ⚠️ 这里**不碰 DOM**（除了类型），所以 vitest/jsdom 能直接测。
 */

/** 一条水平区间。用 `{left,right}` 而不是 `DOMRect`，是为了能直接造样本。 */
export interface Span {
  left: number;
  right: number;
}

/**
 * 把 `tab` 完全蹭进视野要改多少 `scrollLeft`。返回 `0` = 不用动。
 *
 * ⚠️ 负数 = 往左滚（`tab.left` 被视野左边切掉了）。
 *
 * 为什么不用 `scrollIntoView()`：那个会**连带滚动所有祖先**（外层还有聊天消息列表）。
 * `block: "nearest"` 只管纵向，横向照样能把整页带着滚。只改自己的 `scrollLeft`
 * 是唯一不越界的选择。
 */
export function scrollDelta(view: Span, tab: Span): number {
  if (tab.left < view.left) return tab.left - view.left;
  if (tab.right > view.right) return tab.right - view.right;
  return 0;
}

/** 滚轮事件里我们真正要的三个数（`WheelEvent` 的一个子集，方便造样本）。 */
export interface WheelLike {
  deltaX: number;
  deltaY: number;
}

/** 滚动区的三个数（同上，`HTMLElement` 的子集）。 */
export interface ScrollBox {
  scrollWidth: number;
  clientWidth: number;
  scrollLeft: number;
}

/**
 * 决定这次滚轮**该不该拦**（`preventDefault`），以及拦下来之后 `scrollLeft` 应该变成多少。
 *
 * 返回 `null` = 不拦，交给浏览器 / 外层。
 *
 * ⚠️ 三个「必须不拦」的条件 —— 拦错人比不拦更烦：
 *
 * | 条件 | 不拦的理由 |
 * |---|---|
 * | 已经在横滚（触控板双指横划） | 原生行为更顺，拦了反而卡 |
 * | 根本滚不动（tab 没溢出） | 留着竖向 delta 给外层滚动 |
 * | **已经贴到那边**了还往那边滚 | 不然像卡死，外层接管才对 |
 *
 * ⚠️⚠️ 第三条判的是「**当前** `scrollLeft` 是否已经贴边」，
 *     不是「`scrollLeft + deltaY` 会不会越界」。这两者看着差不多，实测差很多：
 *     `scrollLeft=132`、`max=137`、`deltaY=80` 时，
 *       · 用 next(212) 判 ⇒ 越界 ⇒ 不拦 ⇒ **剩下那 5px 永远滚不到**（真机测出来的 bug）
 *       · 用当前值判 ⇒ 132 < 137 ⇒ 滚到 137，下一次再贴边才放行 ✅
 */
export function wheelScroll(box: ScrollBox, e: WheelLike): number | null {
  // 已经是在横滚 ⇒ 让原生处理
  if (Math.abs(e.deltaX) >= Math.abs(e.deltaY)) return null;
  // 滚不动（没溢出）⇒ 竖向 delta 留给外层
  if (box.scrollWidth <= box.clientWidth) return null;

  const max = box.scrollWidth - box.clientWidth;

  // 已经在最左还往左滚 / 已经在最右还往右滚 ⇒ 交给外层
  if (e.deltaY < 0 && box.scrollLeft <= 0) return null;
  if (e.deltaY > 0 && box.scrollLeft >= max) return null;

  // 夹住边界：一步 delta 可能把剩下的那几像素蹭过去，夹住才算得准
  return Math.max(0, Math.min(max, box.scrollLeft + e.deltaY));
}
