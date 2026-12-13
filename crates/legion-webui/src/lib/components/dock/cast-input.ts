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

export type DragPhase = "down" | "move" | "up";

/** Pointer 事件类型 → 拖拽 phase。只认这三种，其余（含 cancel）返回 null。 */
export function dragPhase(type: string): DragPhase | null {
  switch (type) {
    case "pointerdown":
      return "down";
    case "pointermove":
      return "move";
    case "pointerup":
      return "up";
    default:
      return null;
  }
}

/** PointerEvent.button → 协议里的鼠标键名（默认 left）。 */
export function dragButton(button: number): "left" | "right" | "middle" {
  return button === 2 ? "right" : button === 1 ? "middle" : "left";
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
 * keydown → 输入事件：只送 `insertText` 表达不了的控制键（Enter/Backspace/方向…）。
 *
 * ⭐ 可打印字符**一律不从 keydown 送** —— 它们由隐藏 textarea 的 input/composition
 * 通道统一送远端。两条路都送会重复，更要命的是微软拼音组字时字母键的
 * `isComposing=false`，拼音串会从这里漏进远端（真机实测打「验证码」漏成拼音串）。
 * 保留 modifiers 形参只为兼容调用方；字符是否送已与修饰键无关。
 */
export function keyEvent(
  key: string,
  _modifiers: { ctrlKey?: boolean; metaKey?: boolean; altKey?: boolean } = {},
): InputKey | null {
  if (SPECIAL_KEYS.has(key)) return { kind: "key", key };
  return null;
}

// ─── IME（输入法）输入 ───────────────────────────────────────────────────────
//
// 中文/日文等输入法不是靠一个个 keydown 把字送进来的：它在**一个可编辑 DOM 元素**
// 上做 composition（组字），组合期间发 isComposing/keyCode 229 的 keydown，最后用
// compositionend 给出成字。`<img>` 不是可编辑元素 ⇒ IME 无处附着，中文永远进不来。
//
// 解法（对齐 OpenMausBot）：在画面旁叠一个视觉隐藏但可聚焦的 `<textarea>`，让 OS
// 输入法在它上面组字；combination 期间的 keydown 不转发，成字后用现有的 `text`
// 通道（后端就是 Input.insertText）送进投屏页面。这些判定抽成纯函数单测，不靠读码猜。

/**
 * 组合态 keydown 判定：此刻按键属于本地输入法（拼音/五笔的组字键），**不送远端**，
 * 也不 preventDefault —— 要让输入法继续在 textarea 里组字。
 * 四个标志对齐 Chromium 的组合态行为（isComposing 是标准，其余是兼容兜底）。
 */
export function isImeComposing(e: {
  isComposing: boolean;
  keyCode?: number;
  key?: string;
}): boolean {
  return (
    e.isComposing ||
    e.keyCode === 229 ||
    e.key === "Process" ||
    e.key === "Unidentified"
  );
}

/**
 * 隐藏 textarea 里放的零宽空格哨兵：让输入法/软键盘始终有东西可删，
 * 也让「空 input」不误送一条空文本。
 */
export const IME_SENTINEL = "\u200b";

/**
 * 从隐藏 textarea 取本次要送的文本：剥掉开头哨兵，剩下空 ⇒ null（不送空文本）。
 */
export function imeText(value: string): string | null {
  const text = value.startsWith(IME_SENTINEL)
    ? value.slice(IME_SENTINEL.length)
    : value;
  return text.length > 0 ? text : null;
}
