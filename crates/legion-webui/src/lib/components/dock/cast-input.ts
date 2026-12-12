/**
 * 投屏输入回传的前端纯函数（C 阶段）。
 *
 * 抽出来是为了可单测：坐标换算（object-fit: contain 黑边）是最容易错的一环，
 * 写成纯函数就能真跑断言，而不是靠读源码猜。组件 CastApp.svelte import 这些，
 * 保持单一事实源。
 *
 * 输入只传**归一化坐标** (nx, ny) ∈ [0,1]：Rust 侧读真实 innerWidth/innerHeight
 * 再换算成 CDP 坐标 —— 前端不传可能过时的绝对尺寸，也不依赖帧像素=dpr 假设。
 */

export interface ContentRect {
  /** 内容矩形相对 img 盒子左上角的偏移 */
  x: number;
  y: number;
  /** 内容矩形尺寸（CSS px） */
  w: number;
  h: number;
}

/**
 * 帧在 img 盒子里 `object-fit: contain` 后的实际内容矩形。
 * null = 没帧 / 没布局。
 *
 * @param boxW boxH img 元素盒子的 CSS 尺寸（getBoundingClientRect）
 * @param naturalW naturalH 帧的固有像素尺寸（img.naturalWidth/Height）
 */
export function contentRect(
  boxW: number,
  boxH: number,
  naturalW: number,
  naturalH: number,
): ContentRect | null {
  if (!naturalW || !naturalH || boxW < 1 || boxH < 1) return null;
  const scale = Math.min(boxW / naturalW, boxH / naturalH);
  const w = naturalW * scale;
  const h = naturalH * scale;
  return { x: (boxW - w) / 2, y: (boxH - h) / 2, w, h };
}

/**
 * 盒内坐标 → 帧内归一化坐标。返回 null = 点在 contain 黑边上 / 没帧，丢弃。
 *
 * @param px py 相对 img 盒子左上角的坐标（clientX - box.left）
 */
export function normalizedPoint(
  rect: ContentRect | null,
  px: number,
  py: number,
): { nx: number; ny: number } | null {
  if (!rect) return null;
  const x = px - rect.x;
  const y = py - rect.y;
  if (x < 0 || y < 0 || x > rect.w || y > rect.h) return null;
  return { nx: x / rect.w, ny: y / rect.h };
}

/** DOM deltaMode → 像素（CDP 的 wheel delta 单位是 px）。 */
export function wheelPixels(
  deltaX: number,
  deltaY: number,
  deltaMode: number,
  viewportH: number,
  lineHeight = 16,
): { deltaX: number; deltaY: number } {
  // DOM_DELTA_LINE=1 / DOM_DELTA_PAGE=2 / 默认=0(px)
  const factor = deltaMode === 1 ? lineHeight : deltaMode === 2 ? viewportH : 1;
  return { deltaX: deltaX * factor, deltaY: deltaY * factor };
}

export type InputKey =
  | { kind: "text"; text: string }
  | { kind: "key"; key: string };

/** 第一档支持的具名特殊键（insertText 表达不了这些）。 */
export const SPECIAL_KEYS = new Set([
  "Enter",
  "Backspace",
  "Tab",
  "Escape",
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
  "Delete",
  "Home",
  "End",
]);

/**
 * 键盘事件 → 输入事件；无法映射（纯修饰键、Ctrl+C 组合等）返回 null 不送。
 * 修饰键组合先不送，避免误触（定位是帮 agent 解困，不是完整键盘模拟）。
 */
export function keyEvent(
  key: string,
  modifiers: { ctrlKey?: boolean; metaKey?: boolean; altKey?: boolean } = {},
): InputKey | null {
  if (SPECIAL_KEYS.has(key)) return { kind: "key", key };
  if (key.length === 1 && !modifiers.ctrlKey && !modifiers.metaKey && !modifiers.altKey) {
    return { kind: "text", text: key };
  }
  return null;
}
