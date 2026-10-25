/**
 * 拖拽落点的**纯几何**判断（纯函数，可 vitest）。
 *
 * ## 这个文件为什么存在
 *
 * `TodoPanel.svelte` 里原本 `findDropTarget` 同时干两件事：
 * ① 拿 DOM 矩形（`querySelectorAll` + `getBoundingClientRect`）
 * ② 从矩形算出落点（纯几何）
 *
 * 第 ② 段里藏着一个**为真实 bug 写的容错**（见 `hitTest` 的注释），
 * 而它此前**只有一段注释在守** —— 将来谁重构删了，没有任何东西会响。
 * 抽出来就是为了给它补一条可执行的测试（issue #33）。
 *
 * ⚠️ DOM 那半（①）**必须留在组件里** —— 那是 DOM 边界，搬进来就得 mock DOM，
 * 那就不是纯函数了（同 `lib/document/geometry.ts` 的做法）。
 */

/**
 * 一个可拖放的**区域矩形**（视口坐标，来自 `getBoundingClientRect`）。
 *
 * 故意**不用 `DOMRect`**：那是个类，测试里造它得 `new DOMRect(...)`，
 * 还会把「纯数据」和「DOM API」又绑回去。这里只要四个数。
 */
export interface ZoneRect {
  /** 落点 id（组件那边由 `data-group-id` 提供） */
  id: string;
  left: number;
  right: number;
  top: number;
  bottom: number;
}

/**
 * 垂直方向最多容忍的距离（px）。
 *
 * ## 为什么是 40
 *
 * 一个「组行」的高度约 32px（`TodoPanel.svelte` 的组头）。留到 40 是为了
 * 再宽容一点点：鼠标停在组行的**边框/外边距**上也算「想放这个组」。
 *
 * ⚠️ **不要随手调大**：这个值同时是「不乱命中」的边界 ——
 * 调太大，用户在两个组之间的空白处松手就会意外落进某个组。
 */
export const MAX_VERTICAL_TOLERANCE_PX = 40;

/**
 * 从一组矩形 + 一个鼠标坐标，算出**落点 id**。
 *
 * 两段判断：
 *
 * ### ① 精确命中（优先）
 * 鼠标真的在某个矩形里 ⇒ 直接返回它。
 *
 * ⚠️ **诚实交代（2026-10-25 推演后修正）**：因为是几何矩形、且组是垂直排列，
 * 在「矩形不重叠」的现实前提下，这两段的**结果其实等价** —— 点在矩形内时
 * 垂直距离天然是 0（② 的 `y < top ? ... : y > bottom ? ... : 0` 那个 `0` 分支），
 * 而 ② 会按水平范围过滤，所以不存在「本该精确命中却被邻近矩形抢走」的情形。
 * ⇒ ①不是**正确性**必需，而是**语义上的主路径**：它让「命中」这件事读起来是
 * 「在里面」，而不是「距离最近的那个恰好距离为 0」。保留它，别以为删了就等价于
 * 简化 —— 若将来矩形开始重叠（比如横向排列），①的存在就变得有意义了。
 *
 * ### ② ⭐ 容错：取**垂直距离最近**的那个（只考虑水平范围内的）
 *
 * **这条是为一个真实 bug 加的（2026-10-19 慢通道发现）**：
 *
 * > 煊实测：「拖到有 list 的组能进去，**空组不行**。」
 *
 * 空组只有一个组行的高度（~32px），**鼠标稍微偏一点点就落空** ——
 * 而空组恰恰是最需要拖进去的地方（新建的空组就等着放列表）。
 *
 * ⇒ 只要鼠标在**组的水平范围**内，且垂直距离在
 *    `MAX_VERTICAL_TOLERANCE_PX` 之内，就算命中最近的组。
 *    这比「必须精确压在 32px 里」宽容得多，符合直觉：用户往那儿拖，
 *    意思就是「放进这附近那个组」。
 *
 * ⚠️ **约束：只在水平范围内才算** —— 不然左右拖到面板外也会乱命中。
 *
 * @param rects 候选区域（顺序即优先级：垂直距离**相同**时取靠前的那个，
 *              这个 tie-break 保持了原实现的语义）
 * @param x     鼠标 clientX
 * @param y     鼠标 clientY
 * @returns 命中的 `id`；都没命中返回 `null`
 */
export function hitTest(
  rects: readonly ZoneRect[],
  x: number,
  y: number,
): string | null {
  // ① 精确命中（鼠标真的在某个矩形里）
  for (const r of rects) {
    if (x >= r.left && x <= r.right && y >= r.top && y <= r.bottom) {
      return r.id;
    }
  }

  // ② 容错：取垂直距离最近的（只在水平范围内）
  let best: { id: string; dist: number } | null = null;
  for (const r of rects) {
    // ⚠️ 水平范围外直接跳过 —— 这条约束让「左右拖到面板外」不会乱命中
    if (x < r.left || x > r.right) continue;

    const dist = y < r.top ? r.top - y : y > r.bottom ? y - r.bottom : 0;

    // 最多容忍一个组行多一点的高度 —— 再远就不是「想放这里」了
    if (dist > MAX_VERTICAL_TOLERANCE_PX) continue;

    // ⚠️ 严格小于：距离**相同**时保留先出现的那个（跟原实现一致）
    if (!best || dist < best.dist) best = { id: r.id, dist };
  }
  return best?.id ?? null;
}
