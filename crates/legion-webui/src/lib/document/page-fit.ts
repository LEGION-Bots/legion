/**
 * 「PDF 页在右栏里该多大」—— 纯函数，**判据在这里，不在组件里**。
 *
 * ## 为什么需要它
 *
 * 页面按 `612 * scale` 排版（US Letter 宽 612pt）。100%（`BASE_SCALE` = 1.25）
 * ⇒ 765px。而右栏实测只有 620 上下 ⇒ **每一页都要横向滚动**，
 * 用户看到的是「一条被裁掉的纸」，不是文档。
 *
 * 外部窗口 1100px 起，1.25 正好，不用动。所以这件事只发生在 `docked` 时候 ——
 * 但「算多大」是个纯计算，跟宿主形态无关，所以能单测。
 *
 * ## 判据：**只缩不放**
 *
 * `min(BASE_SCALE, fit)`。放大到铺满也行，但那会让初始 `zoomPct` 显示 150% 起步，
 * 用户会以为哪里设错了。缩小是「装不下」的必然反应，放大不是。
 *
 * ## 量不到容器宽时必须原样返回
 *
 * `containerW <= 0` 出现在首帧 / 还没布局 / 测试环境。那时算出来的 fit 会是
 * 负数或 0.6（钳位下限）—— 一个**看起来合法**的瞎值，用户看到 PDF 缩成一条缝，
 * 而没有任何东西报错。宁可不动。
 */

/** 页面基准宽（pt，US Letter）。 */
export const PAGE_BASE_WIDTH = 612;

/** 页面基准高（pt，US Letter）。跟宽是两个独立的纸张属性，**别拿一个算另一个**。 */
export const PAGE_BASE_HEIGHT = 792;

/** 页左右各留的呼吸（否则纸贴着容器边，投影被裁掉一半）。 */
export const PAGE_SIDE_PADDING = 12;

/** 缩放下限 —— 低于它字就没法读了，宁可让用户横向滚。 */
export const MIN_SCALE = 0.6;

/**
 * ⭐ **一张纸该缩到多大** —— 按**实际纸宽**算，不写死纸张规格。
 *
 * ## 为什么要这一个（2026-11-28，docx 落地时抽的）
 *
 * 原来只有 [`fitPageScale`]，它把 `PAGE_BASE_WIDTH`（612pt，US Letter）写死在
 * 公式里。PDF 只有这一种纸，所以一直没事。docx 进来就不行了 —— 实测同一批
 * 真 Word 文件的纸宽就不一样：
 *
 * | 样本 | 纸宽 |
 * |---|---|
 * | `drawing.docx`（A4） | **794px** |
 * | `saut_page.docx` | **708px** |
 * | `60316.docx` | **719px** |
 *
 * 写死一个数，另外两种就缩错 —— 而且**不报错**，只是要么溢出、要么多缩一截。
 *
 * ## 判据跟 PDF 那条一模一样：**只缩不放**
 *
 * 放大会让初始缩放显示成「123%」起步，用户以为哪里设错了。
 *
 * @param pageW      这张纸的基准宽（px）。`<= 0` = 还没量到 → 原样返回 `baseScale`
 * @param containerW 容器宽度（`clientWidth`）。`<= 0` = 还没量到 → 原样返回
 * @param baseScale  100% 对应的 scale
 */
export function fitScaleFor(pageW: number, containerW: number, baseScale: number): number {
  // 量不到任何一边就**不动**：算出来的 fit 会是一个看起来合法、实际瞎的值
  if (!(pageW > 0) || !(containerW > 0)) return baseScale;
  const usable = containerW - PAGE_SIDE_PADDING * 2;
  const fit = usable / pageW;
  const next = Math.min(baseScale, fit);
  return Math.max(MIN_SCALE, Number(next.toFixed(2)));
}

/**
 * 右栏里该用多大缩放。
 *
 * @param containerW 正文区宽度（`clientWidth`）。`<= 0` = 还没量到。
 * @param baseScale  100% 对应的 scale（`BASE_SCALE`）
 */
export function fitPageScale(containerW: number, baseScale: number): number {
  return fitScaleFor(PAGE_BASE_WIDTH, containerW, baseScale);
}

/**
 * ⭐ **现在该不该自动 fit？**
 *
 * 三个条件缺一不可。语义是「**用户没有手动缩放过，就替他装进容器**」：
 *
 * - `userZoomed` 为真 ⇒ 他自己调过缩放，别再动（自动覆盖用户操作是最气人的）
 * - `docked` 为假 ⇒ 外部窗口够宽，125% 正好，不用动
 * - `containerW <= 0` ⇒ 还没量到
 *
 * ## 为什么不是「算过一次就不再算」
 *
 * 第一版写的是 `fittedOnce`（算过就立旗），真机上两个洞都撞到了：
 *
 * 1. **一次没赶上布局 = 永远不 fit**。`buildPages()` 跑在 `$effect` 里，可能早于
 *    布局，那时 `clientWidth` 是 0 —— 旗子立起来之后，PDF 停在 125%（765px）
 *    横向滚，而用户不操作的话下一次 `buildPages()` 永远不来。
 * 2. **窗口拉窄之后不重新 fit**。右栏 622 → 宽度档变 drawer（562）时组件**不会
 *    重新挂载**（同一个实例只切 CSS），`fittedOnce` 还是真 ⇒ 页 743px 溢出容器。
 *
 * ⇒ 判据换成「用户手动缩放过吗」。容器宽怎么变都能跟上，而用户的意图永远优先。
 *
 * @param userZoomed 用户手动点过缩放按钮 / 滚轮
 * @param docked     是不是在右栏
 * @param containerW 正文区宽度。`<= 0` = 还没量到
 */
export function shouldAutoFit(
  userZoomed: boolean,
  docked: boolean,
  containerW: number,
): boolean {
  return !userZoomed && docked && containerW > 0;
}
