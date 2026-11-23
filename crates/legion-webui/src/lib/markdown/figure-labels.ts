/**
 * mermaid 图卡片的**文案装配** —— 聊天和文档共用这一份。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么要单独一个文件（2026-11-23）
 * ══════════════════════════════════════════════════════════════
 * `MermaidFigureLabels` 有 11 个字段（其中 `repairHelp` 还是个按规则 id 的
 * 完整 Record）。两个渲染面都要给 `attachMermaidFigures` 传：
 *
 * | 渲染面 | 组件 |
 * |---|---|
 * | 聊天气泡 / 我的待办 | `MarkdownBody.svelte` |
 * | 文档阅读器（viewer 页 / 右栏）| `MarkdownView.svelte`（#910 发现 3）|
 *
 * 在两边各抄一份的直接后果：**加一条 i18n 键时必然漏一边**，而漏掉的表现是
 * 「图能画出来，但某个按钮 / 某条报错是空的」—— 不报错、不崩、不红。
 *
 * 判据：**同一件事只有一个实现**（跟 `streamText` 被删那次同一条）。
 *
 * ⚠️ 这个文件里**不许出现硬编码 UI 文案**（`check:i18n` 闸门盯着这件事）——
 *    所有字都从 `t()` 来，切语言才会跟着变。
 * ⚠️ 每次调用都**重新读** `t()`（不要在上层快照）：传死值的话，
 *    切换语言后已经挂上的图卡片还是旧语言，直到整块内容重建。
 */

import { t } from "$lib/i18n/index.svelte";
import type { MermaidFigureLabels } from "./mermaid-figure";

export function mermaidFigureLabels(): MermaidFigureLabels {
  const m = t();
  return {
    kinds: m.settings.figureKinds,
    expandHint: m.settings.figureExpandHint,
    fullScreen: m.settings.figureFullScreen,
    close: m.settings.figureClose,
    /** #677：全屏浮层里的「存为图片」按钮 */
    savePng: m.settings.figureSavePng,
    savePngFailed: m.settings.figureSavePngFailed,
    /** #677：mermaid 现在也能滚轮缩放了，提示跟图片共用一条 */
    zoomHint: m.lightbox.zoomHint,
    failTags: {
      loadFailed: m.settings.figureFailLoad,
      loadTimeout: m.settings.figureFailTimeout,
      renderFailed: m.settings.figureFailRender,
    },
    /** ⭐ #548：语法错的行号摘要（agent 靠这个自己改图） */
    errorAtLine: m.settings.figureErrorAtLine,
    /** ⭐ #640 续：兜底修过 / 没修成功时的两句话 */
    repairedNote: m.settings.figureRepaired,
    repairHelp: m.settings.figureRepairHelp,
  };
}
