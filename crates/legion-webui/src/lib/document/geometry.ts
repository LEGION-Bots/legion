/**
 * 文档 viewer 的**坐标换算**（纯函数，可 vitest）。
 *
 * ## ⚠️ 这里有三个坐标系，别混
 *
 * | 名字 | 原点 | y 方向 | 谁用 |
 * |---|---|---|---|
 * | **屏幕 / 视口** | 页面左上 | 向下 | `getBoundingClientRect` / 鼠标 |
 * | **PDF** | 页左下 | **向上** | pdf.js 的 `convertToPdfPoint` |
 * | **文档**（我们） | 页左上 | 向下 | `DocAnnotation.rect` / Rust 那边 |
 *
 * 从视口到 PDF 让 pdf.js 做（它知道缩放/旋转）；**y 翻转必须我们做** ——
 * 少这一步，圈会画到页面另一边（实测踩过：y=200 的圈画到了 y=802）。
 */

/** pdf.js 的 `PageViewport` 在这个文件里用到的部分（够用就行，别拖整个类型进来）。 */
export interface ViewportLike {
  /** 视口坐标 → PDF 坐标（pdf.js 提供；**已含缩放/旋转**） */
  convertToPdfPoint(x: number, y: number): number[];
  /** PDF 坐标 → 视口坐标 */
  convertToViewportPoint(x: number, y: number): number[];
}

/** 一个矩形 `[x0, y0, x1, y1]` */
export type Rect = [number, number, number, number];

/**
 * 屏幕上的一个选区矩形 → **文档坐标**（左上原点）。
 *
 * @param clientRect 屏幕上的一段（来自 `Range.getClientRects()`）
 * @param pageLeft   页面容器在屏幕上的左边界（`pageEl.getBoundingClientRect().left`）
 * @param pageTop    页面容器在屏幕上的上边界
 * @param viewport   pdf.js 的视口（用来做视口 ↔ PDF 的换算）
 * @param pageHeight **PDF 页面高度**（pt，来自 `viewBox`），不是视口高度
 */
export function clientRectToDocRect(
  clientRect: { left: number; top: number; right: number; bottom: number },
  pageLeft: number,
  pageTop: number,
  viewport: ViewportLike,
  pageHeight: number,
): Rect | null {
  const w = clientRect.right - clientRect.left;
  const h = clientRect.bottom - clientRect.top;
  if (w < 1 || h < 1) return null;

  // 屏幕 → 视口内
  const vx0 = clientRect.left - pageLeft;
  const vy0 = clientRect.top - pageTop;
  const vx1 = clientRect.right - pageLeft;
  const vy1 = clientRect.bottom - pageTop;

  // 视口 → PDF（左下原点）。取「左上」和「右下」两个角
  const [px0, py1] = viewport.convertToPdfPoint(vx0, vy0); // 屏幕左上 = PDF 的 y 大
  const [px1, py0] = viewport.convertToPdfPoint(vx1, vy1); // 屏幕右下 = PDF 的 y 小

  // PDF → 文档（翻转 y）
  return [
    Math.min(px0, px1),
    pageHeight - Math.max(py0, py1),
    Math.max(px0, px1),
    pageHeight - Math.min(py0, py1),
  ];
}

/**
 * **文档坐标** → 视口坐标（给覆盖层画图用）。
 *
 * 返回 `[left, top, width, height]`，单位是 CSS px（视口内）。
 */
export function docRectToViewport(
  rect: Rect,
  viewport: ViewportLike,
  pageHeight: number,
): [number, number, number, number] {
  const [x0, y0, x1, y1] = rect;
  // 文档（左上）→ PDF（左下）
  const [vx0, vy0] = viewport.convertToViewportPoint(x0, pageHeight - y0);
  const [vx1, vy1] = viewport.convertToViewportPoint(x1, pageHeight - y1);
  return [
    Math.min(vx0, vx1),
    Math.min(vy0, vy1),
    Math.abs(vx1 - vx0),
    Math.abs(vy1 - vy0),
  ];
}

/**
 * 一组矩形 → **外接框**。
 *
 * ⚠️ 只给"需要一个框"的场合用（排序、概览）；**画高亮请逐个画 `rects`** ——
 * 外接框会把跨行选区中间的空隙也框进去（视觉上像框住了一大片空白）。
 */
export function bboxOf(rects: Rect[]): Rect {
  if (rects.length === 0) return [0, 0, 0, 0];
  let [x0, y0, x1, y1] = rects[0];
  for (const r of rects.slice(1)) {
    x0 = Math.min(x0, r[0]);
    y0 = Math.min(y0, r[1]);
    x1 = Math.max(x1, r[2]);
    y1 = Math.max(y1, r[3]);
  }
  return [x0, y0, x1, y1];
}

/** **文档坐标**的一个点 → 视口坐标（画手绘笔画用）。 */
export function docPointToViewport(
  pt: [number, number],
  viewport: ViewportLike,
  pageHeight: number,
): [number, number] {
  const [vx, vy] = viewport.convertToViewportPoint(pt[0], pageHeight - pt[1]);
  return [vx, vy];
}

/**
 * 合并同一行内相邻的矩形（选区经常被拆成「每个词一个矩形」）。
 *
 * 判据：纵向重叠超过较矮者的一半 ⇒ 算同一行。
 * 这样跨行选区会得到「每行一个矩形」，而不是几十个词级碎片。
 */
export function mergeRectsOnSameLine(rects: Rect[]): Rect[] {
  if (rects.length <= 1) return rects;

  // 先按上边界排序（同行的自然挨在一起）
  const sorted = [...rects].sort((a, b) => a[1] - b[1] || a[0] - b[0]);
  const out: Rect[] = [];

  for (const r of sorted) {
    const last = out[out.length - 1];
    if (!last) {
      out.push([...r] as Rect);
      continue;
    }
    const hA = last[3] - last[1];
    const hB = r[3] - r[1];
    const overlap = Math.min(last[3], r[3]) - Math.max(last[1], r[1]);
    const sameLine = overlap > Math.min(hA, hB) * 0.5;

    if (sameLine) {
      last[0] = Math.min(last[0], r[0]);
      last[1] = Math.min(last[1], r[1]);
      last[2] = Math.max(last[2], r[2]);
      last[3] = Math.max(last[3], r[3]);
    } else {
      out.push([...r] as Rect);
    }
  }
  return out;
}
