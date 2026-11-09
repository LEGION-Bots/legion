/**
 * 「跟底」的**纯逻辑** —— 不碰 DOM、不碰定时器，所以能单测。
 *
 * 真正的 DOM 收尾在 `follow-bottom.ts`（{}Svelte action）。
 * 分开放是为了让判据可测：action 的行为在 jsdom 里测不出来（没有布局），
 * 但"什么时候该吸底"这个决定是纯的。
 *
 * ══════════════════════════════════════════════════════════════
 * ⭐⭐ 这套东西里最值钱的一条判据
 * ══════════════════════════════════════════════════════════════
 *
 * **区分「用户滚了」和「内容长高了」。**
 *
 * 单看「距底多远」不够 —— 流式新内容会把 `scrollHeight` 推大、
 * 距离跟着变大，但**用户的意图没变**（他还在底部看最新的）。
 * 那种情况 `scrollTop` 是**不动**的。
 *
 * ⇒ 判据：**`scrollTop` 变了 = 用户真的滚了**；没变 = 内容长高了。
 *
 * ⚠️ 如果每次 `scroll` 都按距离重算「在不在底部」，流式时会**反复翻转**：
 *
 * ```text
 * 新内容追加 → scrollHeight 变大 → 距离变大 → 判定"不在底部"
 *            → 停止跟底 → 用户看到莫名其妙不动了
 * ```
 *
 * 这条判据是 `ChatView.svelte` 2026-11-08 在真机上踩出来的
 * （那里的注释有完整病史），现在抽到这里，只写一次。
 */

/**
 * 「算不算到底了」的默认容差（像素）。
 *
 * ⚠️ **这个值要小。** 它决定「用户滚回来多少就重新吸底」。
 * 用大值（比如 200px）会让用户在底部附近**滚不出去** ——
 * 刚滚开一点就被判定还"在底部"，下一次内容变化又把他拽回来。
 *
 * （`ChatView` 里有两个不同的阈值：`JUMP_THRESHOLD=200` 只用于
 *  「够不够近，可以不显示 [↓] 按钮」这个 **UI 显隐**判断；
 *   吸底意图用的是 `BOTTOM_EPS=8`。混用会出 #250 那个病。）
 */
export const DEFAULT_BOTTOM_EPS = 8;

/** 距底多少像素（滚到底时是 0；超滚时为负） */
export function distanceToBottom(el: {
  scrollHeight: number;
  scrollTop: number;
  clientHeight: number;
}): number {
  return el.scrollHeight - el.scrollTop - el.clientHeight;
}

/** 够不够近到可以认为「在底部」 */
export function isNearBottom(dist: number, eps: number = DEFAULT_BOTTOM_EPS): boolean {
  return dist <= eps;
}

/**
 * 这次 `scroll` 事件是不是**用户真的动了**。
 *
 * `scrollTop` 没变 ⇒ 是内容变高引起的（浏览器不会自动改 `scrollTop`），
 * 那种情况不该动「用户想不想看最新」的判断。
 */
export function isUserIntentScroll(prevScrollTop: number, scrollTop: number): boolean {
  return prevScrollTop !== scrollTop;
}

/**
 * 用户滚了一下之后，**吸底意图**该怎么变。
 *
 * 只有「用户真的滚了」才改意图：
 * - 滚到底附近 ⇒ 重新表态「我要看最新的」（true）
 * - 滚离底部   ⇒ 想看历史（false）
 *
 * 「内容长高」那一类事件不改意图 —— 返回原来的 `pinned`。
 */
export function nextPinnedIntent(args: {
  /** 上一次记录的 scrollTop */
  prevScrollTop: number;
  /** 现在的 scrollTop */
  scrollTop: number;
  /** 现在的距底距离 */
  dist: number;
  /** 上一次的吸底意图 */
  pinned: boolean;
  eps?: number;
}): boolean {
  if (!isUserIntentScroll(args.prevScrollTop, args.scrollTop)) {
    // 内容长高 —— 用户的意图没变，别替他改主意
    return args.pinned;
  }
  return isNearBottom(args.dist, args.eps ?? DEFAULT_BOTTOM_EPS);
}
