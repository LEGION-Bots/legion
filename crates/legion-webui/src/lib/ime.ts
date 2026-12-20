/**
 * IME 组合态 keydown 判定 —— 单一事实源。
 *
 * 四个标志对齐 Chromium 组合态行为；keyCode 229（VK_PROCESS）是跨平台可靠信号：
 * IME 触发的 keydown 恒为 229，物理键永不产生这个值。
 *
 * ⚠️ macOS WKWebView 有已知 bug（WebKit #165004）：compositionend 在（空格/回车）
 *    keydown 之前触发 ⇒ keydown 时 e.isComposing 已是 false，单看它会漏。
 *    中文回车误发（enter.ts）、语音长按误触（voice-hold.ts）、投屏输入（cast-input.ts）
 *    都靠这一份判据挡住 —— 别在调用处另写 `e.isComposing` 的单信号判断。
 */
export function isImeComposing(e: {
  isComposing: boolean;
  keyCode?: number;
  key?: string;
}): boolean {
  return e.isComposing || e.keyCode === 229 || e.key === "Process" || e.key === "Unidentified";
}
