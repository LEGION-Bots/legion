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

/**
 * 允许的**链接**协议（相对路径 / 锚点也算安全）。
 *
 * ⚠️ **不含 `data:`** —— `data:text/html,<script>` 这类是经典 XSS 载体。
 * 但图片要放行 `data:image/*`，那是另一条判据，见 `isSafeImageSrc`。
 */
function isSafeHref(href: string): boolean {
  const h = (href ?? "").trim().toLowerCase();
  if (!h) return false;
  const m = /^([a-z][a-z0-9+.-]*):/.exec(h);
  if (!m) return true; // 相对路径 / #锚点 / //host
  return ["http", "https", "mailto", "file"].includes(m[1]);
}

/**
 * 允许的**图片**地址。
 *
 * 跟链接的区别就一条：**放行 `data:image/*`**。
 *
 * 为什么安全：`data:image/png;base64,...` 只会被当成图片解码，
 * 不会执行脚本。真正危险的是 `data:text/html` / `data:image/svg+xml` 里嵌 script ——
 * 前者不是 image/*，后者**确实是** image/* 但有脚本能力。
 * ⇒ SVG 走 data URL 时按「不安全」处理（宁可这张图不显示，也不开这个口子）。
 *
 * ⚠️ 这个函数的存在本身就是个教训（2026-10-22 踩到）：
 * 一开始让链接和图片共用 `isSafeHref`，结果 `data:` 被剥掉 ⇒
 * **我们自己产出的 data URL 图片直接坏掉**（`data:image/png` → `image/png`）。
 */
function isSafeImageSrc(src: string): boolean {
  const s = (src ?? "").trim().toLowerCase();
  if (!s) return false;
  if (s.startsWith("data:")) {
    const mime = s.slice(5).split(/[;,]/, 1)[0];
    // 只认位图；`svg+xml` 有脚本能力，拒绝
    return ["image/png", "image/jpeg", "image/gif", "image/webp", "image/bmp", "image/avif"].includes(
      mime
    );
  }
  const m = /^([a-z][a-z0-9+.-]*):/.exec(s);
  if (!m) return true; // 相对路径
  return ["http", "https", "file", "asset"].includes(m[1]);
}

/**
 * 危险协议 ⇒ 去掉（保留文字）。
 *
 * ⚠️ **不含 `data:`**（2026-10-22 修正）：原来在这里把 `data:` 一起剥了，
 * 结果**我们自己产出的 data URL 图片全坏**（`](data:image/png...)` → `](image/png...)`）。
 * `data:` 的风险交给 `isSafeImageSrc` / `isSafeHref` **按用途**判 —— 图片放行位图、
 * 链接一律不认。
 */
function defangLinks(md: string): string {
  return md.replace(/\]\(\s*(javascript|vbscript):/gi, "](");
}

/**
 * ⭐ 附件在气泡里**也渲染成卡片**（2026-10-22 煊要的）。
 *
 * ## 问题
 *
 * `![合页总图.pdf](/x/a.pdf)` 是输入框插附件产出的语法 ——
 * 它表示「嵌入」，可 marked 会把它渲染成 `<img src="a.pdf">` ⇒ **破图**
 * （pdf 不是图片，浏览器画不出来）。
 *
 * ## 解法
 *
 * 非图片扩展名的 `![]()` 改成带标记的链接：
 *   `![合页总图.pdf](/x/a.pdf)` → `<a href="/x/a.pdf" data-file-card="合页总图.pdf">…</a>`
 *
 * 然后 `attachFileCards()` 在 DOM 挂载后把它**换成卡片元素** ——
 * 用的是 `createAttachmentCard`（跟输入框同一个工厂，视觉必然一致）。
 *
 * 为什么分两步（先渲染成 `<a>`、再换成卡片）而不是直接输出卡片 HTML：
 *   · 卡片 DOM 的构造逻辑在 `attachment.ts` 里（单一事实源），
 *     markdown 层不该复制一份
 *   · 也更稳：万一增强那一步没跑（比如 SSR / 纯文本降级），
 *     `<a>` 仍然是个能用的链接，不会什么都不显示
 *
 * ⚠️ 真图片（png/jpg/…）和 data URL **原样保留**，该 `<img>` 还是 `<img>`。
 */
function normalizeFileEmbeds(md: string): string {
  // 什么都不做 —— 交给下面的 renderer.image 处理（那里能同时拿到 alt 和 url）。
  // 保留这个函数是因为调用点不想改（降级路径仍然经过它）。
  return md;
}

/**
 * 标记属性：`attachFileCards()` 靠它认出「这个占位要换成卡片」。
 */
export const FILE_CARD_MARK = "data-file-card";

let configured = false;
function ensureMarked() {
  if (configured) return;
  marked.use({
    renderer: {
      // 闸 1：丢原始 HTML
      html: () => "",

      /**
       * ⭐ `![]()` 分派：
       *  · 真图片（png/jpg/…）⇒ 正常 `<img>`
       *  · 非图片（pdf/dxf/zip…）⇒ 输出一个**卡片占位**，由 `attachFileCards()` 换成真卡片
       *
       * 为什么在这一层做：`![]()` 进来时 marked 已经把它解析成 image token，
       * 这里能一次拿到 alt（显示名）和 href（路径），不用回头改 md 源。
       *
       * 为什么输出占位而不是直接输出卡片 HTML：
       * 卡片的构造逻辑在 `attachment.ts` 的 `createAttachmentCard`（单一事实源），
       * 这里复制一份必然漂移。
       */
      image(token) {
        const { text: alt } = token;
        /**
         * ⚠️ 这里再挡一次协议（`walkTokens` 已经设过空，但**双保险**）：
         * 卡片虽然渲染成 `<span>`（不是 `<a>`，点了不会跳），
         * 但 `data-href` 会被写进 DOM —— 将来万一有人给卡片加点击行为，
         * 这就是个现成的坑。**危险的路径根本不该进 DOM**。
         */
        // ⚠️ 用**图片**的白名单（放行 data:image/*），不是链接那条
        const href = isSafeImageSrc(token.href) ? token.href : "";
        // 路径不安全（`javascript:` / `data:image/svg+xml` 之类）⇒ **退化成纯文本**，
        // 不出图也不出卡片。判据：信息（名字）要留住，危险的路径一点都不留。
        if (!href) return alt ? escapeHtml(alt) : "";
        if (isImagePath(href)) {
          // 真图片：正常渲染
          return `<img src="${escapeAttr(href)}" alt="${escapeAttr(alt ?? "")}">`;
        }
        // 非图片 ⇒ 卡片占位（内容留空，交给 attachFileCards 填）
        const name = alt || href.split(/[\\/]/).pop() || "—";
        return `<span ${FILE_CARD_MARK}="${escapeAttr(name)}" data-href="${escapeAttr(href)}"></span>`;
      },
    },
  });
  /**
   * 闸 2：协议过滤 —— **按用途分开判**（链接 / 图片的白名单不一样）。
   *
   * ⚠️ 别图省事让两者共用一个函数：链接不能认 `data:`（XSS 载体），
   *    图片必须认 `data:image/*`（我们自己就产出这个）。
   *    共用过一次，结果 data URL 图片全坏（见 `isSafeImageSrc` 的注释）。
   */
  marked.use({
    walkTokens(token: Token) {
      const t = token as Tokens.Link | Tokens.Image;
      if (!t.href) return;
      const isImage = (token as Token).type === "image";
      const ok = isImage ? isSafeImageSrc(t.href) : isSafeHref(t.href);
      if (!ok) t.href = "";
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

/**
 * 转义要放进 **HTML 属性值**（`"` 包裹）的内容。
 *
 * ⚠️ 必须做 —— 文件名里可能有 `"`（`报告"终版".pdf`），
 * 不转义就直接**破坏属性边界**，轻则显示错乱重则注入。
 */
function escapeAttr(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/"/g, "&quot;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;");
}
