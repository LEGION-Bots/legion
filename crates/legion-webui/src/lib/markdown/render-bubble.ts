/**
 * 聊天气泡的 markdown 渲染。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么需要它（2026-10-22 立）
 * ══════════════════════════════════════════════════════════════
 * 输入侧换成富文本之后，产出的是 **markdown**：
 *   `你好\` + 换行 + `我不知道`（CommonMark 硬换行）
 *   `![合页总图.pdf](/x/a.pdf)`（内联附件）
 * 而 `ChatMessage.svelte` 原来是纯文本插值 `<p>{message.content}</p>`
 * ⇒ **md 源码直接漏进气泡**：用户看到 `你好\` 和一个 `![](...)` 原文。
 *
 * **修法不是去掉 `\`**（它是必需的，见下），而是让气泡**渲染 md**。
 *
 * 为什么 `\` 必需（实测，用本项目自己的 marked）：
 * | md | 渲染结果 |
 * |---|---|
 * | `你好\` + 换行 | `<p>你好<br>我不知道</p>` ✅ |
 * | `你好` + 单换行 | `<p>你好 我不知道</p>` ❌ 换行被吃掉 |
 * 换「行尾两个空格」也不行 —— 项目里到处 `.trim()`，尾随空格会被删。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 安全：这里和 `MarkdownView.svelte` 的信任级别**不同**
 * ══════════════════════════════════════════════════════════════
 * `MarkdownView` 渲染的是**用户自己指定打开的文件**，所以它敢直接 `{@html}` 不做清洗。
 * 聊天气泡不一样：**assistant 的内容是不可信输入** ——
 * agent 可能读过网页 / 外部 README / 别人仓库里的文本，再把它吐回来。
 * ⇒ 直接 `{@html}` 等于给自己开 XSS 门。
 *
 * 两道闸（都不引依赖，够用且可解释）：
 *  1. **丢弃原始 HTML token** —— md 里嵌的 `<script>` / `<img onerror>` 一律不输出。
 *     md 的排版能力（标题/列表/代码/链接）全保留，不需要嵌入 HTML。
 *  2. **过滤危险协议** —— `[点我](javascript:alert(1))` 这种，href 直接不认。
 */

import { marked, type Token, type Tokens } from "marked";
import { isImagePath } from "$lib/editor/attachment";

/** 允许的链接协议（相对路径 / 锚点也算安全） */
function isSafeHref(href: string): boolean {
  const h = (href ?? "").trim().toLowerCase();
  if (!h) return false;
  // 有协议的：只认这几种
  const m = /^([a-z][a-z0-9+.-]*):/.exec(h);
  if (!m) return true; // 相对路径 / #锚点 / //host
  return ["http", "https", "mailto", "file"].includes(m[1]);
}

/** 危险协议 ⇒ 去掉链接（保留文字） */
function defangLinks(md: string): string {
  // 只处理 md 链接语法里的 http 变体，避免误伤正文
  return md.replace(/\]\(\s*(javascript|data|vbscript):/gi, "](");
}

/**
 * ⭐ 气泡**不做卡片**（煊 2026-10-22 定）：卡片是**输入框**的事，气泡里就渲染原味 md。
 *
 * 但有一个必须处理的例外：**非图片文件的 `![]()`**。
 *
 * `![合页总图.pdf](/x/a.pdf)` 是输入框插附件产出的语法 ——
 * 它表示「嵌入」，可 marked 会把它渲染成 `<img src="a.pdf">` ⇒ **破图**。
 * 破图是失控的失败态（用户分不清「坏了」还是「没加载完」）。
 *
 * ⇒ 非图片扩展名的 `![]()` 降级成普通链接 `[]()`，渲染成 `<a>合页总图.pdf</a>`：
 *   · 可读（显示文件名）· 可点 · 不破图
 *   · 语义也更对 —— `![]()` 本意是「嵌入一张图」，而 pdf 本来就不是图
 *
 * ⚠️ 真图片（png/jpg/…）和 data URL **原样保留**，该 `![]()` 还是 `![]()`。
 */
function normalizeFileEmbeds(md: string): string {
  return md.replace(
    /!\[([^\]]*)\]\(([^)\s]+)((?:\s+"[^"]*")?)\)/g,
    (whole, alt: string, url: string, title: string) => {
      if (isImagePath(url)) return whole;
      const label = alt || url.split(/[\\/]/).pop() || url;
      return `[${label}](${url}${title || ""})`;
    }
  );
}

let configured = false;
function ensureMarked() {
  if (configured) return;
  // 闸 1：丢原始 HTML
  marked.use({
    renderer: {
      html: () => "",
    },
  });
  // 闸 2：链接协议过滤（对 image/a 都生效）
  marked.use({
    walkTokens(token: Token) {
      const t = token as Tokens.Link | Tokens.Image;
      if (t.href && !isSafeHref(t.href)) {
        t.href = "";
      }
    },
  });
  configured = true;
}

/**
 * 把 md 渲染成可安全塞进 `{@html}` 的 HTML 串。
 *
 * ⚠️ 性能：这是 O(n)，**流式吐字时每帧都会跑**。
 *    先用着，如果量出来掉帧再加记忆化（判据：先证明慢，再优化）。
 */
export function renderBubbleMarkdown(source: string): string {
  ensureMarked();
  const src = normalizeFileEmbeds(defangLinks(source ?? ""));
  try {
    const out = marked.parse(src, { async: false });
    return typeof out === "string" ? out : "";
  } catch {
    // 渲染失败不能让气泡消失 —— 退化成纯文本（转义后）
    return escapeHtml(src);
  }
}

function escapeHtml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}
