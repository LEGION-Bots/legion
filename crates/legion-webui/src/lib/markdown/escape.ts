/**
 * HTML 转义的**唯一一份**（2026-12-02 从 `render-bubble.ts` 抽出来）。
 *
 * ## 为什么要独立成叶子模块
 *
 * `render-bubble.ts`（气泡渲染）和 `injected-blocks.ts`（注入块剥壳）都要转义，
 * 而后者被前者 `import` —— 把这两个函数留在 `render-bubble.ts` 里就是**循环依赖**。
 *
 * 同一个理由在 #1285 用过一次（`shortenPath` / `cardLabel` 抽到 `path-label.ts`）：
 * **共享的纯函数往叶子上放，别让它跟调用方互相指。**
 *
 * ⚠️ 这两个函数**不是**通用 sanitizer，只够把文本安全地放进
 *    「HTML 文本节点」和「双引号属性值」两个位置。别拿去拼别的上下文。
 */

/** 放进 HTML **文本节点**的内容。 */
export function escapeHtml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

/**
 * 转义要放进 **HTML 属性值**（`"` 包裹）的内容。
 *
 * ⚠️ 必须做 —— 文件名里可能有 `"`（`报告"终版".pdf`），
 * 不转义就直接**破坏属性边界**，轻则显示错乱重则注入。
 */
export function escapeAttr(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/"/g, "&quot;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}
