/**
 * **虚拟列表的纯几何**（纯函数，可 vitest）。
 *
 * ## 为什么单独一个文件
 *
 * 虚拟列表真正会坏的地方全是**算错**，而不是「渲染不出来」：
 *
 * | 算错什么 | 症状 |
 * |---|---|
 * | 区间起点 | 出现空白 / 内容重叠 |
 * | 累积偏移 | 滚动条长度不对、跳 |
 * | 估算高度 | 一直抖、越滚越偏 |
 *
 * 这些**都不报错**，只是「看着怪」。放在组件里就只能靠肉眼 —— 挪出来能单测。
 *
 * ## 核心数据结构：`offsets`
 *
 * ```text
 * items:   [ a ][ b ][ c ][ d ]
 * heights:   20   30   25   40
 * offsets: 0    20   50   75   115
 *          ↑    ↑    ↑    ↑    ↑
 *          a顶  b顶  c顶  d顶  总高
 * ```
 *
 * ⚠️ `offsets.length === items.length + 1`（末尾那个是总高）——
 * 少一个会让「最后一条之后还有多少」算错。
 */

/** 一条消息在虚拟列表里的最小身份 */
export interface VirtualItem {
  /** 稳定 id（Svelte keyed each 用） */
  id: string;
}

/**
 * 估算一条消息的高度（**测量之前**只能猜）。
 *
 * ⚠️ 估错的代价是：滚动过程中会抖，而且「加载更老」的补偿量会偏。
 * 所以真实高度**一测量到就要回填**（`heights.set()`）。
 */
export function estimateHeight(
  textLength: number,
  opts: {
    /** 每行大约几个字（取决于容器宽度和字号） */
    charsPerLine: number;
    lineHeight: number;
    /** 气泡类消息的额外内边距 */
    boxPadding?: number;
    /** 消息之间的间距 */
    gap: number;
  },
): number {
  const lines = Math.max(1, Math.ceil(textLength / Math.max(1, opts.charsPerLine)));
  return lines * opts.lineHeight + (opts.boxPadding ?? 0) + opts.gap;
}

/**
 * 造累积偏移数组。
 *
 * @param heights 每条的高度（已测量或估算）
 * @returns 长度 = `heights.length + 1`，最后一项是总高
 */
export function buildOffsets(heights: readonly number[]): number[] {
  const offsets = new Array<number>(heights.length + 1);
  let acc = 0;
  for (let i = 0; i < heights.length; i++) {
    offsets[i] = acc;
    acc += heights[i];
  }
  offsets[heights.length] = acc;
  return offsets;
}

/**
 * 二分查找：给定 `scrollTop`，返回**第一个应当渲染的下标**。
 *
 * 语义：**第一个「底边 > scrollTop」的项**（即还盖着视口顶部的那条）。
 * 第 i 条的顶边是 `offsets[i]`、底边是 `offsets[i + 1]`。
 *
 * ⚠️ 边界：`scrollTop = 0` 时返回 0（不能返回 -1）。
 * 空数组返回 0。
 */
export function indexAt(offsets: readonly number[], scrollTop: number): number {
  if (offsets.length <= 1) return 0;
  let lo = 0;
  let hi = offsets.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    // ⚠️ 用 `<=`（不是 `<`）—— 语义是「第一个 底 > scrollTop」的项。
    //    写成 `<` 会在边界上多渲染一条（不算错，但语义不精确）。
    if (offsets[mid] <= scrollTop) lo = mid + 1;
    else hi = mid;
  }
  // lo 是第一个 offsets[lo] >= scrollTop 的下标 ⇒ 要退一格
  return Math.max(0, lo - 1);
}

/** 渲染区间（左闭右开） */
export interface RenderRange {
  /** 第一条要渲染的下标 */
  start: number;
  /** 最后一条的**下一个**下标 */
  end: number;
}

/**
 * 算「这一帧该渲染哪一段」。
 *
 * @param offsets   累积偏移
 * @param scrollTop 当前滚动位置
 * @param viewH     视口高度
 * @param overscan  视口上下各多渲染多少像素（防白边）
 * @param count     总条数
 *
 * ⚠️ `end` 至少是 `start + 1` —— 否则视口里一条都没有，会闪。
 */
export function computeRange(
  offsets: readonly number[],
  scrollTop: number,
  viewH: number,
  overscan: number,
  count: number,
): RenderRange {
  if (count === 0) return { start: 0, end: 0 };

  const top = Math.max(0, scrollTop - overscan);
  const bottom = scrollTop + viewH + overscan;

  const start = Math.min(count - 1, indexAt(offsets, top));
  let end = start;
  while (end < count && offsets[end] < bottom) end++;
  // 至少渲染一条，否则视口全空
  end = Math.min(count, Math.max(end, start + 1));

  return { start, end };
}

/**
 * 上下 spacer 该多高。
 *
 * ⚠️ 用 `Math.max(0, ...)` —— 测量回填之后总高可能**暂时小于**渲染区底部，
 * 不做保护会得到负高度（CSS 里负 height 直接失效 ⇒ 布局全乱）。
 */
export function spacerHeights(
  offsets: readonly number[],
  range: RenderRange,
): { top: number; bottom: number } {
  const total = offsets[offsets.length - 1] ?? 0;
  return {
    top: offsets[range.start] ?? 0,
    bottom: Math.max(0, total - (offsets[range.end] ?? total)),
  };
}

/**
 * **加载更老之后，`scrollTop` 该补多少。**
 *
 * ## 这是整个虚拟列表最容易做错的一处
 *
 * 新内容插在视口**上方**，浏览器不会替你补偿 ⇒ 用户看着的那条会往下跳。
 *
 * ## 为什么用 `offsets` 而不是 `scrollHeight` 差
 *
 * `offsets` 是虚拟列表**自己的布局依据** —— 插入 `n` 条之后，
 * 原第一条的位移**精确等于** `offsets[n]`（新插入部分的总高）。
 *
 * 而 `scrollHeight` 里混着 spacer（估的）+ 已渲染部分的实测 ——
 * 那个差值把**估算误差**也算进去了（实测偏 26px）。
 *
 * @param offsetsAfter 插入之后重建的 offsets
 * @param inserted     插入了多少条（在开头）
 */
export function prependCompensation(offsetsAfter: readonly number[], inserted: number): number {
  if (inserted <= 0) return 0;
  return offsetsAfter[Math.min(inserted, offsetsAfter.length - 1)] ?? 0;
}

/**
 * 锚点法精调：用「锚点元素相对视口的位置变化」补齐残余漂移。
 *
 * ⚠️ `offsets` 补偿是**粗补**（它假设新插入的高度是准的，但那是估算）。
 * 渲染之后量一次真实位移，把残余补掉 —— 这一步做完才是 0 漂移。
 *
 * @returns 还要再补多少（正数 = 往下补）
 */
export function anchorDrift(anchorTopBefore: number, anchorTopAfter: number): number {
  return anchorTopAfter - anchorTopBefore;
}

/**
 * 判断「是不是已经到底了」。
 *
 * ⚠️ 容差不能是 0 —— 子像素高度会让 `scrollHeight - scrollTop - clientHeight` 是 0.5 之类。
 */
export const AT_BOTTOM_EPS = 2;

export function isAtBottom(
  scrollTop: number,
  scrollHeight: number,
  clientHeight: number,
): boolean {
  return scrollHeight - scrollTop - clientHeight <= AT_BOTTOM_EPS;
}

/** 距底部多远（决定要不要显示「回到最底」） */
export function distanceToBottom(
  scrollTop: number,
  scrollHeight: number,
  clientHeight: number,
): number {
  return Math.max(0, scrollHeight - scrollTop - clientHeight);
}
