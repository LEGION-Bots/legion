/**
 * 附件卡的**纯数据部分** —— 没有 DOM、没有 Svelte、没有 ProseMirror。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 为什么从 `attachment.ts` 单独拆出来（#558）
 * ══════════════════════════════════════════════════════════════
 *
 * `AttachmentCard.svelte` 要用这四个东西（判图片 / 取名字 / 取扩展名 / 配色），
 * 而 `attachment.ts` 要用 `AttachmentCard.svelte`。
 *
 * ⇒ 两边互相 import 就成环。拆出这层纯数据，两边都依赖它、它谁都不依赖。
 *
 * 附带好处：这四个函数**天生可单测**（纯函数零依赖），
 * 现在能单独测了，不用挂着 ProseMirror 跑。
 */

/** 图片扩展名 —— 这些走缩略图，其余走格式角标 */
const IMAGE_EXT = new Set([
  "png",
  "jpg",
  "jpeg",
  "gif",
  "webp",
  "svg",
  "bmp",
  "avif",
  "ico",
]);

/**
 * 判断一个 src 是不是图片。
 *
 * ⚠️ **必须认 data URL**（踩过）：`data:image/png;base64,...` 没有扩展名，
 * 只按扩展名判断会把它误判成文件卡片。
 */
export function isImagePath(p: string | null | undefined): boolean {
  const s = (p ?? "").trim();
  if (!s) return false;
  // data URL：看 MIME（`data:` 之后、`;` 或 `,` 之前）
  if (s.startsWith("data:")) {
    return s.slice(5).split(/[;,]/, 1)[0].startsWith("image/");
  }
  const clean = s.split(/[?#]/)[0];
  return IMAGE_EXT.has(
    clean.slice(clean.lastIndexOf(".") + 1).toLowerCase(),
  );
}

/**
 * 从路径里取文件名（`/a/b/c.pdf` → `c.pdf`）。
 * 兼 macOS / Windows 分隔符。
 */
export function baseName(path: string): string {
  const s = (path ?? "").trim();
  const i = Math.max(s.lastIndexOf("/"), s.lastIndexOf("\\"));
  return i >= 0 ? s.slice(i + 1) : s;
}

/** 从路径取扩展名（小写，不带点） */
export function extOf(path: string): string {
  const name = baseName(path);
  const i = name.lastIndexOf(".");
  return i > 0 ? name.slice(i + 1).toLowerCase() : "";
}

/**
 * 附件卡的扩展名 —— **先看显示名，名字没扩展名就回落路径**。
 *
 * ⚠️⚠️ 单独抽成函数而不是现场写 `extOf(name || href)`：
 *
 * 那个写法跟它旁边那句注释**正好相反**。注释写的是「显示名可能没有扩展名
 * （用户重命名过），那就退回路径的扩展名」，代码却是 `name || href` ——
 * 有 `name` 就**永远不看** `href`，注释描述的回落从来没发生过。
 *
 * 真机上怎么显形的（#4 阶段 3，2026-11-23）：
 *
 * | 插入的东西 | `name` | 旧行为 | 新行为 |
 * |---|---|---|---|
 * | 技能卡 | `verify-discipline` | 通用图标、无 `MD` 徽章 | 退回 `SKILL.md` ⇒ `MD` ✅ |
 * | 粘贴 `a.pdf` | `a.pdf` | `PDF` | `PDF`（不变）|
 * | 拖进目录 | `a（目录名）` | 通用图标 | 目录也没扩展名 ⇒ 通用图标（本就这样）|
 *
 * ⇒ 判据：**显示名和真实文件的扩展名各管各的**，前者决定标题、后者决定图标与徽章。
 */
export function cardExtOf(name?: string, href?: string): string {
  return extOf(name || "") || extOf(href || "");
}

/**
 * 文件类型角标的配色。
 *
 * ⚠️ 这些是**数据不是样式** —— 表达「这是什么类型的文件」（PDF 红 / Excel 绿），
 * 跟主题色无关，深色模式下也不该变。
 * `check:tokens` 只查 `<style>` 块，写在 `<script>` 里的字符串不算样式
 * （脚本自己的判据：「<script>/模板里的字符串不算 —— 那是数据不是样式」）。
 * 所以这里刻意**不走 token**，走 token 反而是错的（主题切了文件类型色不该跟着切）。
 */
export const EXT_COLOR: Record<string, string> = {
  pdf: "#e0483f",
  dxf: "#3b7ddd",
  dwg: "#3b7ddd",
  doc: "#2b579a",
  docx: "#2b579a",
  xls: "#217346",
  xlsx: "#217346",
  csv: "#217346",
  ppt: "#d24726",
  pptx: "#d24726",
  zip: "#8a6d3b",
  json: "#c47c00",
  md: "#5a5a63",
  txt: "#6a6a72",
};
