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
 * 右栏里该用多大缩放。
 *
 * @param containerW 正文区宽度（`clientWidth`）。`<= 0` = 还没量到。
 * @param baseScale  100% 对应的 scale（`BASE_SCALE`）
 */
export function fitPageScale(containerW: number, baseScale: number): number {
  if (!(containerW > 0)) return baseScale;
  const usable = containerW - PAGE_SIDE_PADDING * 2;
  // 可用宽连一页的 60% 都放不下时别硬缩 —— 那种窄度下横向滚动才是对的
  const fit = usable / PAGE_BASE_WIDTH;
  const next = Math.min(baseScale, fit);
  return Math.max(MIN_SCALE, Number(next.toFixed(2)));
}

/**
 * ⭐ **现在该不该算 fit？**
 *
 * 三个条件缺一不可。第三条（`containerW > 0`）是**真机上踩出来的**：
 *
 * `buildPages()` 跑在 `$effect` 里，可能早于布局 —— 那时 `pagesEl.clientWidth`
 * 是 0。如果那时候就把「算过了」的旗子立起来，结果是：
 *
 * ```
 * 第一次没赶上布局 ⇒ 永久放弃 fit ⇒ PDF 停在 100%（765px）横向滚动
 * ```
 *
 * 而且**下一次 `buildPages()` 不一定来**（用户什么都不做的话）。
 * 所以「量不到」必须等价于「还没算」，交给 `observeFit()` 那个 ResizeObserver 补。
 *
 * @param fittedAlready 这一份文档已经算过一次 fit 了吗
 * @param docked        是不是在右栏（外部窗口不 fit —— 那边够宽）
 * @param containerW    正文区宽度。`<= 0` = 还没量到
 */
export function shouldFitNow(
  fittedAlready: boolean,
  docked: boolean,
  containerW: number,
): boolean {
  return !fittedAlready && docked && containerW > 0;
}
