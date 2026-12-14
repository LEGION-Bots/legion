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
 * ⚠️ 安全：**两个渲染面用同一套闸门**（2026-11-23 统一）
 * ══════════════════════════════════════════════════════════════
 * ## 为什么原来分两套，为什么现在收成一套
 *
 * 原来这里只给聊天气泡用，理由是「聊天内容是**不可信输入**」——
 * agent 可能读过网页 / 外部 README / 别人仓库里的文本，再把它吐回来。
 * 而 `MarkdownView.svelte`（文档阅读器）走的是**裸 `marked.parse`**。
 *
 * ⭐ 2026-11-23 煊拍：**两个面收成一份**。原因不是「文档也不可信了」，而是：
 * · 同一份 md 常同时出现在两个面上（agent 写报告 → `legion_show` 展示），
 *   渲染得不一模一样；
 * · 两套实现漂掉的不是安全，是**功能**：文档那边少了代码着色、少了 mermaid 图解
 *   （#910 发现 3）；
 * · 先例：「同一件事只有一个实现」（`streamText` 被删那次的同一判据）。
 *
 * ⚠️ 代价（知道的，不是隐形的）：文档里嵌的原始 HTML（如 `<details>`）
 *    现在也会被**转义成文字**。想要「用户自写 md 的内嵌 HTML 能渲染」，
 *    得先弄清「谁写的这份 md」—— 那是另一件事，不在本决定范围内。
 *
 * 两道闸（都不引依赖，够用且可解释）：
 *  1. **原始 HTML token 一律转义**（不是「丢弃」，见 `html` renderer 的 #437 记录）——
 *     `<script>` / `<img onerror>` 变成**看得见的文字**，构造不出元素；
 *     内容一个字不少（旧写法 `html: () => ""` 会让整段静默消失）。
 *     md 的排版能力（标题/列表/代码/链接）全保留。
 *  2. **过滤危险协议** —— `[点我](javascript:alert(1))` 这种，href 直接不认。
 */

import {
  marked,
  type Token,
  type Tokens,
  type TokenizerAndRendererExtension,
} from "marked";
import { isImagePath } from "$lib/editor/attachment";
import { parseVideoUrl, VIDEO_EMBED_MARK } from "$lib/markdown/video-embed";
import { parseVideoFileSrc, VIDEO_FILE_MARK } from "$lib/markdown/video-file";
// ⚠️ 走 `$lib/ipc` 的 `assetUrl`，**不许**直接 import `@tauri-apps/api`
//    （组件的硬约束：那样快通道就散架了）。这个文件本来就间接依赖它
//    （`attachment.ts` 已用），不是新依赖。
import { assetUrl } from "$lib/ipc";
import { highlightToHtml, languageFor } from "$lib/code/hljs";
import { escapeAttr, escapeHtml } from "$lib/markdown/escape";
import {
  collapseInjectedBlocks,
  INJECTED_PLACEHOLDER_RE,
  injectedBlockHtml,
  type InjectedBlock,
} from "$lib/markdown/injected-blocks";
import { MATH_BLOCK_EXTENSION, MATH_INLINE_EXTENSION } from "$lib/markdown/math";

// ⚠️ 语言注册表 / 别名 / 高亮函数**都在 `$lib/code/hljs.ts`**（2026-11-28 抽走）。
//    它能同时服务两个面：这里（md 里的代码块）和 `CodeView.svelte`（整份源码）。
//    以前注册表长在这个文件里，代码视图要用就只剩两个选择：抄一份（两份真相源）
//    或者让代码视图 import 这个 md 渲染器（依赖方向反了）。

/**
 * 渲染一个代码块。
 *
 * # ⚠️ 降级路径比高亮路径更重要
 *
 * 语言不认识 / 高亮抛错 / 没写语言 ⇒ **转义后原样输出**。
 * 绝不能让代码块消失或变成空白 —— 那是丢用户内容。
 *
 * # ⚠️ 这里的 `escapeHtml` 是安全底线
 *
 * 高亮路径下 `hljs.highlight()` 返回的 HTML 是**它自己转义好的**（可信）；
 * 但降级路径下 `text` 是**原文**，不转义就直接进了 `{@html}`。
 */
/**
 * ⭐ 代码块的**外层容器**（2026-11-30 加，复制按钮用）。
 *
 * # 为什么必须有一层容器，而不能把按钮塞进 `<pre>`
 *
 * `<pre>` 是 `overflow-x: auto` 的滚动容器 —— 绝对定位的子元素会**跟着横向滚走**
 * （长代码行一右滑，按钮就飞出可视区）。按钮必须是「不滚动的那一层」的孩子。
 *
 * # ⚠️ 这层**不接管外观**（故意的）
 *
 * 卡片底色 / 边框 / 圆角仍然留在 `pre` 上（两个渲染面各自的既有规则）：
 *   · `.md-body pre` → `--pane-2`（气泡里浮起一档）
 *   · `.md :global(pre)` → `--sunken`（文档纸上沉一档）
 * 这两处差别是**算过的**（见各自注释），包一层就去接管，等于把两套配色重算一遍。
 * ⇒ 本容器只做两件事：`position: relative`（按钮的定位基准）+ 让按钮在滚动区外。
 *
 * # 为什么在**渲染期**生成，而不是 enhance 时注入
 *
 * `{@html}` 每次更新都换掉整个 innerHTML ⇒ 注入型方案要**每帧重新插一遍**
 * （流式时 60 个代码块 × 每帧）。渲染期拼进去是同一批 innerHTML 的一部分，额外成本≈0，
 * 而且不存在「注入的 DOM 被冲掉又重建」的闪烁。
 *
 * ⚠️ 按钮的 **i18n 文案不在渲染期写**（这是纯函数模块，不 import i18n）——
 *    `aria-label` / `title` 由 `attachCodeCopy` 的 sweep 补上。见 `$lib/markdown/code-copy.ts`。
 */
function codeWrap(inner: string): string {
  // ⚠️ **不加 `tabindex="-1"`**：键盘用户也必须能复制（`button` 天然可聚焦）。
  //    代价是长消息里 Tab 会多在代码块上停一下 —— 比“鼠标才能复制”轻。
  return `<div class="md-code"><button type="button" class="md-code-copy" data-code-copy>${COPY_ICON}</button>${inner}</div>`;
}

/**
 * 复制按钮的图标（stroke 风格，颜色吃 `currentColor`）。
 *
 * ⚠️ 纯内联 SVG 字符串 —— 气泡渲染是字符串路径（`$lib/markdown/render-bubble` 不 import
 *    任何 Svelte 组件、也不引图标库），所以图标只能以文本形式拼进来。
 */
const COPY_ICON =
  '<svg viewBox="0 0 16 16" aria-hidden="true" focusable="false"><rect x="5.75" y="5.75" width="7.5" height="7.5" rx="1.5"/><path d="M10.25 5.75v-2a1.5 1.5 0 0 0-1.5-1.5h-5a1.5 1.5 0 0 0-1.5 1.5v5a1.5 1.5 0 0 0 1.5 1.5h2"/></svg>';

function codeBlock(
  text: string,
  lang: string | undefined,
  withHighlight = true,
): string {
  const raw = lang?.trim().toLowerCase() ?? "";
  // 别名归一（ts → typescript）；不认识的保持原样，高亮时自然降级
  const name = languageFor(raw);

  // ⭐ 流式时跳过 hljs（issue #134）—— **结构保持一致**，只省掉着色：
  //
  // | | 带高亮（done） | 不带高亮（流式） |
  // |---|---|---|
  // | 外层 | `<pre><code class="hljs language-rust">` | **完全一样** |
  // | 内容 | `<span class="hljs-keyword">fn</span> …` | 纯文本（转义过） |
  //
  // ⇒ done 那一刻的变化只是「code 里多出 span 子节点」，不是整块重排。
  //
  // 实测（真模块、浏览器内，2026-10-29）：
  //   - 30 个代码块（5450 字）：带高亮 2.74ms / 不带 0.47ms ⇒ **hljs 占 2.27ms**
  //   - 60 个代码块（10910 字）：带 4.63ms / 不带 0.75ms ⇒ hljs 占 3.87ms
  // 而一帧预算 16.7ms（60fps）⇒ 不带高亮时**每帧渲染都绰绰有余**。
  if (withHighlight) {
    // 降级路径在 `highlightToHtml` 里（语言不认识 / 高亮抛错 ⇒ 返回 null）。
    // ⚠️ 绝不能让它抛到这里外面 —— 整块代码消失就是丢用户内容。
    const html = highlightToHtml(text, name);
    if (html !== null) {
      // ⚠️ `language-xxx` class 必须留：语法高亮的配色读它（`.hljs-*` 挂在里面）。
      // ⚠️ `data-lang` 是**给语言标签用的**（#1326 ③）：CSS 用
      //    `pre[data-lang]::before { content: attr(data-lang) }` 画在右上角。
      //    ⚠️ **不能改成往 pre 里插一个 `<span>`**：那会进 `textContent`，
      //    复制按钮取的是 `textContent` ⇒ 复制出来的代码顶上多一行「TS」。
      return codeWrap(
        `<pre data-lang="${escapeAttr(raw)}"><code class="hljs language-${escapeAttr(name)}">${html}</code></pre>`,
      );
    }
  }
  // 降级：不认识的语言 / 裸块 / 高亮失败
  // ⚠️ 语言 class 仍然写出（如果原文有），标签照样能显示
  const cls = name ? `hljs language-${escapeAttr(name)}` : "hljs";
  // ⚠️ 没有 `lang` 就不写 `data-lang` —— 裸代码块不该冒充某种语言
  const langAttr = raw ? ` data-lang="${escapeAttr(raw)}"` : "";
  return codeWrap(`<pre${langAttr}><code class="${cls}">${escapeHtml(text)}</code></pre>`);
}

/**
 * 允许的**链接**协议（相对路径 / 锚点也算安全）。
 *
 * ⚠️ **不含 `data:`** —— `data:text/html,<script>` 这类是经典 XSS 载体。
 * 但图片要放行 `data:image/*`，那是另一条判据，见 `isSafeImageSrc`。
 */
/**
 * ⚠️ **Windows 盘符必须先于 scheme 判断**（issue #530）。
 *
 * `C:\Users\x\a.png` 里的 `C` 符合 `[a-z]`，而 `[a-z0-9+.-]*` 是「零个或多个」
 * ⇒ **`C` 单独就够** ⇒ `^([a-z][a-z0-9+.-]*):` 匹配出 scheme `"c"`，
 * 不在白名单 ⇒ 本地文件被当成危险协议**整条抹掉**。
 *
 * 判据要精确：`[a-zA-Z]:` **后面必须跟分隔符**（`C:\x` / `C:/x`）。
 * `C:weird` 不算盘符 —— 那是 NTFS 的「驱动器相对路径」，webview 里本来就不工作，
 * 按 scheme `c` 拒掉是**正确**行为（负向验证 A4 就守这条）。
 *
 * ⚠️ 同一个坑 `link-click.ts` 的 `WINDOWS_DRIVE` 早修过一次（2026-10-31），
 * 这次是**渲染那一路没跟上** —— 判据散在多处，就必然会漏一处。
 */
const WINDOWS_DRIVE = /^[a-zA-Z]:[\\/]/;

/**
 * ⭐ `legion://ask` —— agent 在末尾列选项时的**唯一约定**（#157）。
 *
 * ## 语法
 *
 * ```markdown
 * [Codex 那个「tools 顺序不一致」的坑](legion://ask)
 * [subagent 对命中率的破坏有多大](legion://ask)
 * ```
 *
 * ## ⚠️ 为什么**不带 query**（数据就是链接文字本身）
 *
 * 提案最初写的是 `legion://choice=1` —— 三条选项 **href 完全一样**，
 * 点哪一条都发同一句话。**文案和 payload 分离，UI 上完全看不出来。**
 * 那类 bug 人和 agent 都会犯，而且**无法用肉眼校验**。
 *
 * 「文案即数据」之后，这个类别的 bug 根本不存在。
 *
 * 代价：选项文字不能太长。对「列选项」这个场景，这个约束是合理的。
 */
export const ASK_INTENT = "legion://ask";

/**
 * 标记属性：点击处理靠它认出「这是一条选项」。
 *
 * ⚠️ **存的是文案本身，不是 index**（理由同上）。
 */
export const ASK_CHOICE_MARK = "data-ask-choice";

/**
 * 点完选项、**发出去那条消息**的开头。
 *
 * ## 为什么需要它 —— 人称会翻转
 *
 * 选项文案是 **agent 从自己的视角**写的：
 *
 * ```
 * [让我看 #72](legion://ask)     ← 「(你)让(我 agent)看」
 * [你去吃饭](legion://ask)       ← 「(你 用户)去吃饭」
 * ```
 *
 * 用户点第一条，这条文案会**原样变成一条用户消息**。agent 下一轮读到
 * 「让我看 #72」，按用户口吻理解就成了「让**我(用户)**看 #72」⇒
 * 「好的，你去看吧，我呆着」。
 *
 * 加前缀是在告诉对面：**这条消息不是你打的，是你给的选项被选中了**，
 * 里面的人称仍是你自己的视角。
 *
 * ## ⚠️ 这是「文案 ≠ payload」—— 跟上面 `ASK_INTENT` 那段的原则冲突吗？
 *
 * 不冲突，但差别必须写清。那段反对的是**看不见的分离**：选项 A 和 B
 * 点下去发同一句话，UI 上完全看不出来。
 *
 * 这里相反 —— 前缀**在用户气泡里明明白白显示着**（发出去之后用户自己
 * 看得到「[选择] 让我看 #72」）。看得见的分离不是这个 bug 家族。
 *
 * ## ⚠️ 为什么不走 `t()`
 *
 * 因为这条前缀**是用户消息正文的一部分**，不是界面文案 ——
 * 它跟着一条消息落盘、进聊天记录、交给对面。
 *
 * 界面文案要翻译（同一段代码在不同语言下显示不同字），
 * **人说过的话不翻译** —— 同一条消息在哪个界面语言下看都该是原样。
 * 走 `t()` 会变成「切了语言之后，旧消息里的前缀还是中文、新的是英文」。
 */
// i18n-exempt: 发给 agent 的协议标记 + 消息正文，不是界面文案（翻译了 agent 就读不懂来源）
export const ASK_CHOICE_PREFIX = "[选择] ";

function isSafeHref(href: string): boolean {
  const h = (href ?? "").trim().toLowerCase();
  if (!h) return false;
  // ⓪ Windows 盘符先判 —— 否则 `C:` 会被下面匹配成 scheme `"c"`（见 WINDOWS_DRIVE）
  if (WINDOWS_DRIVE.test(h)) return true;
  const m = /^([a-z][a-z0-9+.-]*):/.exec(h);
  if (!m) return true; // 相对路径 / #锚点 / //host
  /**
   * ⭐ `legion:` —— **只放行 `legion://ask` 这一个精确值**（#157）。
   *
   * ⚠️ 不写成 `if (m[1] === "legion") return true`：
   * 那会给整个 `legion:` scheme 开口子，将来有人加 `legion://edit` /
   * `legion://delete` 就默认全是「安全」的。**只认确定要用的那一个。**
   *
   * 放行之后 `legion://other` 仍然会被清成空串 ⇒ 不会变成可点的 `<a>`。
   */
  if (m[1] === "legion") return h === ASK_INTENT;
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
  // ⓪ Windows 盘符先判（同 `isSafeHref`）—— 否则本地图被 scheme `"c"` 拒掉（issue #530）
  if (WINDOWS_DRIVE.test(s)) return true;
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

/**
 * 标记属性：`attachMermaidFigures()` 靠它认出「这个占位要渲染成图」。
 *
 * ⭐ 为什么要占位、而不是在这里直接渲染：
 * `renderBubbleMarkdown` 是**同步纯函数**，而 `mermaid.render()` 是**异步**的。
 * 硬塞进来就得把整个渲染链改成 async（`$derived` 撑不住 async）。
 *
 * 所以照抄仓库里已有的那套「**同步占位 → DOM 挂载后异步增强**」
 * （`FILE_CARD_MARK` + `attachFileCards` 就是同一个模式，2026-10-22 起就在用）。
 * 判据：**同一个问题用同一个解法**，别为这件事开第二条架构。
 */
export const MERMAID_MARK = "data-mermaid";

/**
 * `data-src` 存源码的方式：`encodeURIComponent`。
 *
 * ⚠️ **不能用 `escapeAttr` 直接塞源码** —— 源码是**用户可控的任意文本**，
 * 里面有换行 / 引号 / 反引号。`escapeAttr` 只处理 `& " < >`，
 * 而换行在 HTML 属性里的解析行为各实现有差异（不值得赌）。
 * 用一个**纯 ASCII 且可逆**的编码最稳：编码后只剩 `%XX` 和字母数字。
 *
 * 代价：体积膨胀（中文约 3×）。一个 5 行的 mermaid 图 ≈ 200 字符 → 500。
 * 可以接受 —— 这个占位在 DOM 里活不过一次 enhance。
 */
function encodeMermaidSrc(src: string): string {
  return encodeURIComponent(src);
}

/**
 * 这个围栏语言算不算 mermaid？
 *
 * ⚠️ **只认精确匹配**（大小写归一 + 去空格），不做「包含」匹配：
 * 用 `includes("mermaid")` 会让 ```` ```not-mermaid ```` 也命中 —— 那类误判
 * 会让一段**本来就是代码**的内容被当成图渲染，而且报一个看不懂的解析错。
 */
function isMermaidLang(lang: string | undefined): boolean {
  return (lang ?? "").trim().toLowerCase() === "mermaid";
}

/**
 * 这个 `src` 要不要转成 `asset://`？（2026-10-31）
 *
 * ## 为什么需要判断，不能无脑转
 *
 * | 输入 | 要不要转 | 为什么 |
 * |---|---|---|
 * | `/Users/x/a.png` | ✅ | **本地绝对路径** —— webview 加载不了，必须走 asset 协议 |
 * | `C:\x\a.png` | ✅ | Windows 盘符，同上 |
 * | `data:image/png;base64,…` | ❌ | 自带数据，已经是可加载的 URL |
 * | `https://x.com/a.png` | ❌ | 远程图，浏览器直接能加载 |
 * | `asset://localhost/…` | ❌ | 已经转过了（**幂等**，别转两遍） |
 * | `bench/a.png` | ❌ | **相对路径** —— 转了也没用（它本来就解析不到），保留原样 |
 *
 * ⚠️ 最后一条是诚实的取舍：相对路径在气泡里**本来就不工作**
 * （它按 legion 进程的 cwd 解析，不是 agent 的家）。转成 `asset://` 只会得到
 * 一个更莫名其妙的失败。保持原样，让「失效」的语义简单一致。
 *
 * ⚠️ **纯函数** —— 好测（真正调 `convertFileSrc` 的那步在快通道里是恒等变换，
 * 所以单测只能验「该不该转」这个判断；转换本身靠真机验）。
 */
export function needsAssetScheme(src: string): boolean {
  if (!src) return false;

  // Windows 盘符先判（`C:` 会被下面的 scheme 正则匹配成 scheme）—— 判据见 `WINDOWS_DRIVE`
  if (WINDOWS_DRIVE.test(src)) return true;

  // 任何带 scheme 的（http(s)/data/asset/file/blob…）都不动
  if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(src)) return false;

  // POSIX 绝对路径
  if (src.startsWith("/")) return true;

  // 相对路径：保留原样（见上面最后一条）
  return false;
}

/** 有没有 URL scheme（`http:` / `data:` / `asset:` …）—— 注意 Windows 盘符会命中它，见 `WINDOWS_DRIVE` */
const URL_SCHEME = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;

/**
 * 把 md 里的**相对路径**按「这份 md 所在目录」解析成绝对路径。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 为什么不早做（2026-12-03 才加）
 * ══════════════════════════════════════════════════════════════
 *
 * `needsAssetScheme()` 的判据表最后一行写着「相对路径 ⇒ 不转，保留原样」，
 * 理由在它的注释里：相对路径按 **legion 进程的 cwd** 解析，转了也没用。
 *
 * 那句话对**聊天气泡**成立（气泡没有「所在目录」这个参照物），
 * 对**文档阅读器**不成立 —— 文档有确定的所在目录，相对路径有唯一的正确解。
 *
 * 所以这里不是推翻旧判据，是**补上旧判据管不到的那一面**：
 * 调用方给了 `baseDir` 才解析，没给（气泡 / 笔记）一个字节都不动。
 *
 * ## 判据表
 *
 * | 输入 src | `baseDir` | 输出 | 为什么 |
 * |---|---|---|---|
 * | `img/a.png` | `C:\\doc` | `C:\\doc\\img\\a.png` | 真·相对路径，唯一要干活的一类 |
 * | `./img/a.png` | `/doc` | `/doc/img/a.png` | `.` 段直接丢掉 |
 * | `../up.png` | `C:\\doc\\sub` | `C:\\doc\\up.png` | `..` 弹栈 |
 * | `img%20x/a.png` | `C:\\doc` | `C:\\doc\\img x/a.png` | ⭐ **先解码**，见下 |
 * | `https://…` `data:` `asset:` | 任意 | 原样 | 已经是可加载的 URL |
 * | `C:\\x\\a.png` | 任意 | 原样 | 盘符绝对路径，不能二次拼接 |
 * | `/abs/a.png` | 任意 | 原样 | POSIX 绝对，交给 `needsAssetScheme` 那条老路 |
 * | `\\\\srv\\share\\a.png` | 任意 | 原样 | UNC —— **拼接会毁掉它** |
 * | `a.png?raw=1` | 任意 | 原样 | `?`/`#` 是 URL 语义，不是文件路径，**不猜** |
 * | 任意 | `""` / undefined | 原样 | 没有参照物 ⇒ 回到旧行为 |
 *
 * ## ⚠️ 为什么要 decode
 *
 * md 作者写空格有两种写法：`![](my photo.png)`（md 里其实要 `<…>` 包）和
 * `![](my%20photo.png)`。后者是**文件名的 URL 编码**，浏览器加载 `file://`
 * 时同样会解码 —— 我们拼完再交给 `assetUrl()`（它自己会 encode 一次），
 * 不在这一步解开就变成 `a%20b.png` 这个**不存在的文件名**。
 *
 * 解不开（孤立 `%`）就保留原样，不抛 —— 一个坏路径不该炸掉整篇文档。
 *
 * ## ⚠️ `..` 越过根怎么办
 *
 * 忽略（不弹、也不留 `..` 段）。越根没有合法落点，猜一个比不动更糟；
 * 而且这不是安全边界（asset 协议 scope 本来就覆盖本机任意路径）。
 *
 * ⚠️ **纯函数**，好在单测里逐个钉住上面每一行。
 */
export function resolveDocSrc(src: string, baseDir?: string | null): string {
  if (!src || !baseDir) return src;

  // ① 绝对地址（盘符 / scheme / UNC / 协议相对 / POSIX 绝对）：一个字不动
  if (WINDOWS_DRIVE.test(src)) return src;
  if (URL_SCHEME.test(src)) return src;
  // UNC（`\\\\srv\\share`）和协议相对（`//host/x`）都以两个分隔符开头 ——
  // 拼上去会变成 `C:\\doc\\\\srv\\share`，**比不动更坏**
  if (/^[\\/]{2}/.test(src)) return src;
  if (src.startsWith("/")) return src;
  // ② `?` / `#` 是 URL 语义，不是文件路径
  if (/[?#]/.test(src)) return src;

  // ③ 到这里只剩真·相对路径
  let rel = src;
  try {
    rel = decodeURIComponent(src);
  } catch {
    // 孤立 `%`：保留原样。坏路径不该炸掉整篇文档。
  }

  // 分隔符跟 `baseDir` 走 —— Rust 给的 Windows 路径是 `\`，拼接后保持同形
  const sep = baseDir.includes("\\") ? "\\" : "/";
  const base = baseDir.replace(/[\\/]+$/, "");
  if (!base) return src;

  const parts = base.split(/[\\/]+/);
  // 根段不许被 `..` 弹掉：Windows 的 `C:`、POSIX 的 `""`（`/x` split 后第一格）
  const rootLen = 1;
  for (const seg of rel.split(/[\\/]+/)) {
    if (!seg || seg === ".") continue;
    if (seg === "..") {
      if (parts.length > rootLen) parts.pop();
      continue;
    }
    parts.push(seg);
  }
  return parts.join(sep);
}

let configured = false;
/**
 * 「这次渲染要不要跑 hljs」—— 给 marked 的 `code` renderer 读。
 *
 * # 为什么可以用模块级变量（而不是给 marked 造两个实例）
 *
 * 因为 `marked.parse(src, { async: false })` 是**同步**的：
 *
 * ```ts
 * export function renderBubbleMarkdown(source, opts) {
 *   const prev = currentWithHighlight;
 *   currentWithHighlight = opts?.withHighlight ?? true;
 *   try { return marked.parse(...) }   // 同步，中间不会被别的调用插进来
 *   finally { currentWithHighlight = prev; }
 * }
 * ```
 *
 * JS 单线程 + 同步执行 + `finally` 恢复 ⇒ **不存在串场**。
 *
 * ⚠️ 判据：**这段必须是同步的**。哪天有人把 `parse` 改成 `async: true`，
 *    这个模块级变量立刻变成竞态源 —— 那时必须改成「两个 marked 实例」
 *    （ides 的做法：`createMarked(true)` / `createMarked(false)`）。
 */
let currentWithHighlight = true;

/**
 * 「这次渲染要不要把 `legion://ask` 出成按钮」—— 给 `link` renderer 读。
 *
 * ⚠️ 跟 `currentWithHighlight` 同一套约定：**只在同步的 `parse` 期间有效**，
 *    由 `renderBubbleMarkdown` 在 `finally` 里恢复。
 *
 * | 渲染方 | 值 | 为什么 |
 * |---|---|---|
 * | 聊天气泡 / 笔记 | `true` | 那里有输入框，点了真能发出去 |
 * | **文档阅读器**（viewer / 右栏）| `false` | 没有会话，按钮点不动 ⇒ 退成纯文字 |
 */
let currentAskButtons = true;

/**
 * 「这一轮渲染要不要把相对路径当**文档相对路径**解析」—— 给 `image` renderer 读。
 *
 * `null` = 不解析（聊天气泡 / 笔记：没有「所在目录」这个参照物）；
 * 非空 = 这是文档阅读器传来的**所在目录**。
 *
 * ⚠️ 跟上面两位同一套约定：**只在同步的 `parse` 期间有效**。
 *
 * | 渲染方 | 值 | 为什么 |
 * |---|---|---|
 * | 聊天气泡 / 笔记 | `null` | 旧行为，一个字节不变 |
 * | **文档阅读器**（viewer / 右栏）| md 所在目录 | 相对路径有唯一解 |
 */
let currentBaseDir: string | null = null;

/**
 * 这一轮要还原的**注入块**（`html` renderer 按占位下标取）。
 *
 * 同 `currentWithHighlight` 的约定：**只在同步 `parse` 期间有效**，
 * 由 `renderBubbleMarkdown` 在 `finally` 里恢复。
 *
 * ⚠️ 生命周期真的短：`parse` 返回后这个数组就清空 —— 所以占位**必须**
 *    在这一轮里被替换掉（漏一个就只剩一行 `<div …>` 裸在气泡里，看得见）。
 */
let currentInjected: InjectedBlock[] = [];

/**
 * 这个 html token 是不是**我们自己的**折叠占位？是就返回折叠条的 HTML。
 *
 * ⚠️ **安全边界就在这里**：下标必须落在 `currentInjected` 范围内 ——
 *    agent 正文里写一个同形的 `<div data-injected-collapsed="7"></div>`
 *    时，没有对应块 ⇒ 返回 `null` ⇒ 走**普通的转义**（可见文字，不是元素）。
 *    没有这条，任何人都能绕过闸 1 输出活 DOM。
 */
function injectedPlaceholderHtml(text: string): string | null {
  const m = INJECTED_PLACEHOLDER_RE.exec(text.trim());
  if (!m) return null;
  const block = currentInjected[Number(m[1])];
  return block ? injectedBlockHtml(block) : null;
}

/**
 * GitHub 的 callout 语法：`> [!NOTE]` / `[!TIP]` / `[!IMPORTANT]` / `[!WARNING]` / `[!CAUTION]`。
 *
 * # 为什么要在 tokenizer 层做，而不是修补 blockquote 的 token
 *
 * 实测（2026-12-02，marked 18.1.1）：`this.parser.lexer` **不存在**
 * （Parser 上只有 `options` / `renderer` / `textRenderer`），所以
 * 「在 blockquote renderer 里剥掉标记再递归 lex」那条路走不通。
 * 而 blockquote token 里的 `[!WARNING]` 是 **inline text token 的一段**，
 * 直接改 `paragraph.text` 不影响渲染（`paragraph` renderer 读的是 `token.tokens`）。
 * ⇒ 唯一干净的位置就是**在它变成一个 block 之前**把它认出来。
 *
 * # 为什么未知类型不报错、直接不认
 *
 * `[!Info]` / `[!提示]` 这种写错的类型名会落到**默认的 blockquote** ——
 * 也就是「退化成普通引用，内容一个字不丢」。
 * 判据同 #437（`html: () => ""` 让整段蒸发）：**认不出来也不许吞内容**。
 *
 * # `childTokens` 不是必需的 —— 但保留，并把真实的机制写在这里
 *
 * ⚠️ 我一开始在这里写的是「不写 `childTokens`，`walkTokens` 就不会递归进
 *    callout 内部，闸 2（协议过滤）**完全失效**」。
 *    **这是错的。**实测（变异验证，2026-12-02）：把那行删掉、跑
 *    「callout 里的危险协议照样被过滤」那条 —— **仍然绿**。
 *
 *    真实机制在 marked 18 的 `walkTokens` 里：
 *
 *    ```js
 *    default: {
 *      const ext = this.defaults.extensions?.childTokens?.[token.type];
 *      if (ext) ext.forEach(field => walk(token[field]));
 *      else if (token.tokens) walk(token.tokens);   // ← 兜底就在这里
 *    }
 *    ```
 *
 *    ⇒ 只要字段名就叫 `tokens`（不叫 `items` / `rows` 这种），
 *    不写 `childTokens` 也会递归。`childTokens` 是给**非标准字段名**用的。
 *
 *  保留它的理由：显式 > 依赖兜底分支（将来 marked 改了那段 else，
 *  没声明的形状会静默漏掉）。但在写进注释前，那个「有洞」的归因是错的 ——
 *  跟 2026-11-27 那次「探针在测自己」同一族。
 */
const CALLOUT_KINDS = ["note", "tip", "important", "warning", "caution"] as const;

const CALLOUT_EXTENSION: TokenizerAndRendererExtension = {
  name: "callout",
  level: "block",
  childTokens: ["tokens"],
  start(src) {
    // 只在行首出现才可能是 callout，提前退出能少建很多一次性的正则匹配
    const i = src.search(/^>[ \t]*\[!/m);
    return i < 0 ? undefined : i;
  },
  tokenizer(src) {
    /**
     * ⚠️ 必须从 `src` **头部**匹配（marked 的约定）：
     * tokenizer 拿到的永远是当前位置开始的那一段，不是全文。
     *
     * 三段：`[!KIND]` / 同一行标题 / 后续的 `>` 行。
     */
    const m = /^>[ \t]*\[!([A-Za-z]+)\][ \t]*([^\n]*)\n?((?:>[^\n]*(?:\n|$))*)/.exec(src);
    if (!m) return;
    const kind = m[1].toLowerCase();
    // 白名单 —— 未知类型**不认**，让它退回默认 blockquote（内容不丢）
    if (!(CALLOUT_KINDS as readonly string[]).includes(kind)) return;
    const heading = m[2].trim();
    const rest = m[3] ? m[3].replace(/^>[ \t]?/gm, "") : "";
    /**
     * `> [!TIP] 一句话` 这种写在同一行的，把标题当成正文的第一段。
     * ⚠️ 不能直接丢掉它 —— 那是用户真的写的字。
     */
    const inner = heading ? `${heading}\n${rest}` : rest;
    return {
      type: "callout",
      raw: m[0],
      kind,
      tokens: this.lexer.blockTokens(inner, []),
    };
  },
  renderer(token) {
    /**
     * 标题文本用**英文原样**（`warning`）而不是中文 —— 不是偏爱英文，是
     * `check:i18n` 会捞 `.ts` 里的中文硬编码，而本文件不 import i18n
     * （它是个不依赖 Svelte / i18n 的纯函数模块，见 `codeWrap` 那条注释）。
     *
     * 顺带的好处：跟 GitHub 原样一致，模型和用户都认得；
     * 视觉上用 `text-transform: uppercase` 小字号 + 有色，读起来是
     * **一枚标记**而不是一句人话 —— 跟代码块的 `TS` 标签同一档。
     */
    const kind = String(token.kind ?? "");
    const body = this.parser.parse((token.tokens ?? []) as Token[]);
    return `<div class="md-callout md-callout-${escapeAttr(kind)}"><div class="md-callout-h">${escapeHtml(kind)}</div>${body}</div>\n`;
  },
};

/**
 * 把 marked 的扩展（callout / math / 协议过滤）挂到**全局的 marked 实例**上 —— 只跑一次。
 *
 * ⚠️ 导出它是为了 #1509 的**朗读文本抽取**（`$lib/chat/tts-text`）：
 *    那条路也走 `marked.lexer`，要的正是**同一套**扩展 ——
 *    不调这一下，`> [!NOTE]` 只是个普通 blockquote（`[!NOTE]` 会被当成正文念出来），
 *    而界面上它渲染成有色 callout ⇒ 「看到的」和「念的」两套。
 *
 * ⚠️ 别在别处再 `marked.use` 一份扩展 —— 那就是第二份真相源。
 */
export function ensureMarked() {
  if (configured) return;
  // ⚠️ 语言注册已经挪到 `$lib/code/hljs.ts` 的**模块加载期**（import 进去就必然注过），
  //    这里不再需要显式调用 —— 以前漏掉那一行的症状是「class 对了但里面是纯文本」。
  marked.use({
    renderer: {
      /**
       * 闸 1：**不输出原始 HTML** —— 转义成文本显示（2026-11-13 改，issue #437）。
       *
       * ## 为什么从「丢弃」改成「转义」
       *
       * 判据：**闸 1 的目的是「不让外部 HTML 变成活 DOM」，不是「把 HTML 从内容里删掉」。**
       * 这两件事的安全效果**完全一样**（转义后进 `{@html}` 只会渲染成文字，
       * 构造不出任何元素），但对「不丢用户内容」的差别是毁灭性的。
       *
       * 旧写法 `html: () => ""` 的实际症状（2026-11-13 实测，marked 自己的判定）：
       *
       * ```text
       * 输入                          旧（丢弃）              现在（转义）
       * "看这个 <xxx> 标签"        →  "看这个  标签"         "看这个 &lt;xxx&gt; 标签"
       * "泛型 <T>"                 →  "泛型 "               "泛型 &lt;T&gt;"
       * "<div>真的html</div>"      →  ""   ← 整块蒸发        "&lt;div&gt;真的html&lt;/div&gt;"
       * "<script>alert(1)</script>"→  ""                    "&lt;script&gt;alert(1)&lt;/script&gt;"
       * ```
       *
       * ⚠️ **静默失败**：不报错、不留占位、无从判断哪一段没了。
       * 更糟的是它打的是 agent 自己 —— agent 说「我发现了 `<script>alert(1)</script>`
       * 这种注入」，整句话消失，用户只觉得它答非所问。
       *
       * ⚠️ 症状看起来随机，其实是 **marked 的标签名规则**在决定：
       *    `<xxx>` / `<T>` / `<foo-bar>` → 判成 html token（旧写法下消失）
       *    `<agent_id>` / `<你的名字>` / `a < b` → 本就是普通文本（一直正常）
       * 所以只测 `<>` 那一侧是测不出来的 —— 见 `render-bubble.test.ts` 的用例表。
       *
       * ## 为什么块级要包 `<p>`
       *
       * 块级 token 返回裸字符串时**没有 `<p>` 包裹**，多块会粘成一行
       * （实测 `<div>a</div>\n<div>b</div>` 是**一个** block token，内含换行；
       * HTML 里换行塌成空格）。包一层 `<p>` 让每块独占一行。
       * ⚠️ 多行 HTML 块内部的换行仍会塌成空格 —— 内容一个字不少，只是视觉上连成一行，
       *    刻意不为此加复杂度（要真保留得靠 `white-space: pre-wrap`，那是另一件事）。
       */
      /**
       * ⭐ 任务列表（#1326 ①）—— GFM 的 `- [x]` / `- [ ]`，渲染成**只读**的方框。
       *
       * # 为什么先干掉 marked 自己塞的那个 checkbox
       *
       * 实测（marked 18.1.1）：task 项的 `token.tokens` **第一个就是**
       * `{ type: "checkbox", checked, raw: "[x] " }` —— marked 自动往里面塞的。
       * 不滤掉的话，自定义的方框旁边会多出一个真的
       * `<input disabled type="checkbox">`（旧渲染就是这个），
       * **两个方框并排**，其中一个还是控件。
       *
       * ⭐ **只读是刻意的**：它是 agent 写下来的状态，不是让用户去勾的控件。
       * 做成可点的话，点一下视觉上打勾、刷新就复原 ——「看着能用、其实不落盘」
       * 是比「不能点」更坏的反馈。
       */
      listitem(token) {
        const children = token.task
          ? token.tokens.filter((t) => t.type !== "checkbox")
          : token.tokens;
        /**
         * ⚠️ marked 18 的 `parse()` **只收一个参数**（`parse(tokens)`）——
         * 老版本的 `parse(tokens, loose)` 已经没有，loose 早在 lexer 阶段
         * 就体现成「tokens 里是 paragraph 还是 inline」了。
         * `d.ts` 里那句 `Expected 1 arguments, but got 2` 就是这么来的。
         */
        const body = this.parser.parse(children);
        if (!token.task) return `<li>${body}</li>\n`;
        const done = token.checked ? " md-task-done" : "";
        return (
          `<li class="md-task${done}">` +
          `<span class="md-task-box" aria-hidden="true"></span>` +
          `<span class="md-task-body">${body}</span></li>\n`
        );
      },

      /**
       * 给「至少有一个 task 项」的无序列表挂 class，CSS 靠它把挂号和 `::marker` 拆掉。
       *
       * ⚠️ 用 `some` 而不是 `every`：混合列表（上面几项是 todo、下面几项是补充说明）
       * 也很常见，只要有一项是 todo 就该整块对齐。
       */
      list(token) {
        let body = "";
        for (const item of token.items) body += this.listitem(item);
        const tag = token.ordered ? "ol" : "ul";
        const isTasklist = !token.ordered && token.items.some((i) => i.task);
        const cls = isTasklist ? ' class="md-tasklist"' : "";
        const start =
          typeof token.start === "number" && token.start !== 1
            ? ` start="${token.start}"`
            : "";
        return `<${tag}${cls}${start}>\n${body}</${tag}>\n`;
      },

      /**
       * 表格包一层滚动容器（#1326 ④）。
       *
       * ⚠️ **只能包在 `table` 外面**，不能给 `table` 自己加 `display: block` ——
       * 那会让**窄表也占满整行**（表头和内容脱节），而且对读屏器改了 table 的语义。
       * 包容器的话：窄表 `width: fit-content` 贴内容，宽表 `max-width: 100%` 自己在框里滚。
       */
      table(token) {
        const parseInline = this.parser.parseInline.bind(this.parser);
        const cell = (c: Tokens.TableCell, head: boolean): string => {
          const tag = head ? "th" : "td";
          const align = c.align ? ` align="${escapeAttr(c.align)}"` : "";
          return `<${tag}${align}>${parseInline(c.tokens)}</${tag}>`;
        };
        const head = `<tr>${token.header.map((c) => cell(c, true)).join("")}</tr>`;
        const rows = token.rows
          .map((row) => `<tr>${row.map((c) => cell(c, false)).join("")}</tr>`)
          .join("");
        return `<div class="md-table"><table><thead>${head}</thead><tbody>${rows}</tbody></table></div>\n`;
      },

      html: (token) => {
        const text = token.text ?? "";
        /**
         * ⭐ 注入上下文块的折叠占位（issue #1318）—— **先于转义判**。
         *
         * 占位是我们自己在 `collapseInjectedBlocks` 里写进去的
         * （`<div data-injected-collapsed="0"></div>`），marked 把它当
         * block html token 交到这里。认出它就返回折叠条 HTML。
         *
         * ⚠️ **闸 1 一个字没改**：这里只多了一条「认自己占位」的分支，
         *    认不出（下标越界 / 不是那个形状）就走下面原样的转义。
         *    安全性不靠「相信输入」，靠「只认自己刚写下的下标」。
         */
        const injected = injectedPlaceholderHtml(text);
        if (injected !== null) return injected;

        const escaped = escapeHtml(text);
        return token.block ? `<p>${escaped}</p>` : escaped;
      },

      /**
       * 代码块 —— 语法高亮。
       *
       * ⭐ **只在这里跑，流式时不跑**：
       *    `MarkdownBody` 在 `streaming` 时走纯文本路径，
       *    `$derived` 惰性求值 ⇒ `renderBubbleMarkdown` **根本不会被调用**
       *    （见 MarkdownBody.svelte 的 bodyHtml）。
       *    ⇒ 高亮**每条消息只跑一次**（定稿那次），不是吐字时每帧跑。
       *
       * ⚠️ 别把高亮挪到「渲染后遍历 DOM 再高亮」——
       *    那会在 `{@html}` 更新时重复跑，而且改完 DOM 还要跟 Svelte 抢控制权。
       */
      code(token) {
        /**
         * ⭐ ```` ```mermaid ```` 围栏 ⇒ 输出**图解占位**（不做语法高亮）。
         *
         * ## 为什么必须是 mermaid 而不是自创语法
         *
         * ```` ```mermaid ```` 是 GitHub README 里的标准写法，模型训练时见过**海量**样本；
         * 自创 ```` ```svg ```` 让它手算坐标 —— 实测布局缺陷率 20/24（83%），
         * 而 mermaid 只有 7/24。**这是训练分布问题，不是能力问题**，改提示词补不上。
         *
         * ## 现状是「安全的」，这只是在它上面开一扇门
         *
         * 改之前 ```` ```mermaid ```` 落到 `codeBlock` 的降级路径 ——
         * hljs 没有 mermaid 语言 ⇒ 渲染成 `hljs language-mermaid` 的纯文本代码块。
         * 也就是说**今天画了会显示成源码**，不是消失。所以这个改动是纯增益。
         */
        if (isMermaidLang(token.lang)) {
          return `<span ${MERMAID_MARK} data-src="${encodeMermaidSrc(token.text ?? "")}"></span>`;
        }
        return codeBlock(token.text, token.lang, currentWithHighlight);
      },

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

        /**
         * ⭐ **文档面才解析相对路径**（2026-12-03）。
         *
         * `currentBaseDir` 为 `null`（气泡 / 笔记）时这行是恒等变换 ——
         * 旧行为一个字节不变（`resolveDocSrc` 第一行就返回）。
         *
         * ⚠️ **只给图片用，文件卡 / 视频仍用 `href`**：
         * 那两类的下一步是「点一下 → IPC → 系统程序打开」，
         * 那条路的判据（`link-click` 的 `localPath`）还没量过相对路径，
         * 没量过就不改它 —— 一个 PR 只解一件事。
         */
        const docHref = resolveDocSrc(href, currentBaseDir);

        if (isImagePath(docHref)) {
          // 真图片：正常渲染
          //
          // ⚠️⚠️ **本地绝对路径必须过 `assetUrl()`**（2026-10-31，t1 真机实测出来的）。
          //
          // 直接把 `/Users/x/a.png` 塞进 `src` 的话，webview 会把它当
          // **http 相对路径**去请求（dev 下 = `localhost:1420/Users/x/a.png`）⇒ 404
          // ⇒ `attachImageFallback` 把它换成「失效」chip。
          // **文件明明存在，显示却是失效** —— 跟「文件真的不存在」表现一模一样。
          //
          // `convertFileSrc` 会拼成 `asset://localhost/...`（Tauri 注册的特殊协议）。
          // 前提：Cargo.toml 有 `protocol-asset` feature + config 里
          // `assetProtocol.enable = true` + `scope` 覆盖 —— **三样缺一样都是静默 404**。
          const src = needsAssetScheme(docHref) ? assetUrl(docHref) : docHref;
          return `<img src="${escapeAttr(src)}" alt="${escapeAttr(alt ?? "")}">`;
        }
        // 视频**文件** ⇒ 播放器占位（#962）。
        //
        // ⚠️ 位置不能换：必须在 `isImagePath` 之后、文件卡之前。
        //   放前面会抢走图片（两者扩展名不撞，但“先判谁”决定了将来加新
        //   扩展名时谁能赢）；放后面就成了死代码。
        //
        // ⚠️ 占位里塞文件名（不是空壳）：`attachVideoFiles` 没跑时最差是
        //   一段文字，而不是内容消失（判据同 video-embed 的占位）。
        const vfile = parseVideoFileSrc(href);
        if (vfile) {
          const shown = alt || vfile.name;
          return `<span ${VIDEO_FILE_MARK} data-href="${escapeAttr(vfile.original)}">${escapeHtml(shown)}</span>`;
        }
        // 非图片 ⇒ 卡片占位（内容留空，交给 attachFileCards 填）
        const name = alt || href.split(/[\\/]/).pop() || "—";
        return `<span ${FILE_CARD_MARK}="${escapeAttr(name)}" data-href="${escapeAttr(href)}"></span>`;
      },

      /**
       * ⭐ `[](legion://ask)` —— agent 末尾列的选项，渲染成**可点按钮**（#157）。
       *
       * ## 形状
       *
       * ```markdown
       * [Codex 那个「tools 顺序不一致」的坑](legion://ask)
       * ```
       * ⇒ `<button type="button" data-ask-choice="Codex 那个「tools 顺序不一致」的坑">`
       *
       * ## 为什么在这里分派（而不是像 mermaid 那样出占位）
       *
       * mermaid 必须出占位是因为 `mermaid.render()` 是**异步**的，
       * 而 `renderBubbleMarkdown` 是同步纯函数。
       * 按钮没有这个约束 —— 直接出 `<button>` 就完了。
       * 判据：**能同步出完的就别开第二条增强路径。**
       *
       * ## ⚠️ 数据存在 `data-ask-choice` 里，存的是**文案本身**
       *
       * 不是 index。理由见 `ASK_INTENT` 那段：index 会和文案分离，
       * 一旦对不上，UI 上看不出来，点下去发的和看到的不一样。
       *
       * ## ⚠️ 用 `escapeAttr` 包文案
       *
       * 文案是 **assistant 可控文本** —— 里面可能有 `"` / `<`。
       * 不转义就能从属性里逃出去，造出真 DOM。
       *
       * ## 降级
       *
       * 如果哪天 `isSafeHref` 又不放行 `legion` 了（或别的渲染器不认），
       * 最差表现是：href 被清空 ⇒ 一个**点不动的 `<a>`，文字还在**。
       * **不会整段消失** —— 这是选「标准链接 + renderer 分支」而不是内联 HTML 的理由之一。
       */
      link(token) {
        const { href, text, title } = token;
        // ⚠️ `toLowerCase()` 只用于**比较**；存进 DOM 的仍然是原文（大小写/中文原样）
        const isAsk = (href ?? "").trim().toLowerCase() === ASK_INTENT;
        if (isAsk) {
          /**
           * ⭐ **文档里不出选项按钮**（2026-11-23，`askButtons: false`）。
           *
           * 选项按钮的全部意义是「点一下就发一条用户消息」—— 而文档阅读器
           * （外部 viewer 窗口 / 右栏文档 app）里**没有输入框、没有会话**，
           * 那个按钮点下去什么也不会发生。
           *
           * 判据：**不做「看着能点、点了没反应」的控件**。
           * 退化成纯文字，内容一个字都不少（跟空文案那条同一个退化方向）。
           */
          if (!currentAskButtons) return escapeHtml(text);
          // 空文案的选项没意义（点了发什么？）⇒ 退化成纯文本，不出按钮
          if (!text.trim()) return escapeHtml(text);
          return `<button type="button" class="lg-ask-choice" ${ASK_CHOICE_MARK}="${escapeAttr(text)}">${escapeHtml(text)}</button>`;
        }
        /**
         * 其余照旧。
         *
         * ⚠️ **重写了 `link` 就等于接管了全部链接** —— 不能只处理一个分支就撒手。
         *
         * ⚠️ `title` 必须带（实测标过）：marked 默认会输出 `title="…"`，
         * 写成 `[x](url "提示")` 时那个 hover 提示就是它。
         * 丢掉 = 静默回归（现有 37 条测试一条都不会红 —— 没人为 title 写过断言）。
         *
         * ⚠️ `href` 可能是空串（`isSafeHref` 判死之后 `walkTokens` 设的）。
         */
        /**
         * ⭐ 视频站 ⇒ 出「点击播放」占位（#719）。
         *
         * ## 为什么在这里分派
         *
         * marked 的 GFM autolink 会把**裸 URL** 也变成 link token ⇒
         * 这一个分支同时覆盖两种情况：
         *
         * ```markdown
         * [我的视频](https://www.bilibili.com/video/BV1xx411c7mD)   ← md 链接
         * https://www.bilibili.com/video/BV1xx411c7mD              ← 裸 URL（autolink）
         * ```
         *
         * 反过来说：代码块里的 URL 走 `code` renderer，**不会**被认成视频。
         * 这是免费的（不用额外排除）。
         *
         * ## ⚠️ 占位里塞的是「文字 + 原链接」，不是空壳
         *
         * `attachVideoEmbeds()` 没跑的时候（别的渲染器只调本函数、不挂增强），
         * 空壳就是**内容消失** —— 比没有这个功能更糟。
         * 现在最差表现是：一个普通的、能点的链接。**跟改成之前一模一样。**
         * 判据同 `ASK_CHOICE`：「最差是点不动的 `<a>`，文字还在」，不是「整段消失」。
         *
         * ⚠️ `data-video-href` 存**原 URL**（不是拼好的 embed 地址）——
         * 点击那一刻由 `parseVideoUrl()` 重新拼。理由见 `video-embed.ts` 头部：
         * 拼好的 src 一旦进 DOM，「唯一入口」就破了。
         */
        const video = parseVideoUrl(href ?? "");
        if (video) {
          const videoTitle = title ? ` title="${escapeAttr(title)}"` : "";
          return `<span ${VIDEO_EMBED_MARK} data-video-href="${escapeAttr(video.originalUrl)}"><a href="${escapeAttr(href ?? "")}"${videoTitle}>${escapeHtml(text)}</a></span>`;
        }
        const titleAttr = title ? ` title="${escapeAttr(title)}"` : "";
        /**
         * ⭐ 视频**文件**同样出播放器占位（#962）。
         *
         * ## 为什么链接这条路也要管
         *
         * 这个仓里 agent 交付文件用的是 `[名字](绝对路径)`，**不是**
         * `![]()`（那是图片）。而 #962 真正要堵的回路正是「agent 自己产的
         * mp4」——只认 `![]()` 的话，它们还是只能递一个文件链接、等人用
         * 系统播放器打开。
         *
         * ⚠️ 顺序：必须在 `parseVideoUrl` **之后** —— 视频站链接（如
         *    `bilibili.com/video/BV…`）没有 `.mp4` 扩展名，两条不会撞；
         *    但将来谁给视频站加个 `.mp4` 路由，先判的赢，得是 embed 那套
         *    （它有 host 白名单），而不是扩展名。
         *
         * ⚠️ 占位里保留 `<a>`（跟 embed 那支一致）：增强没跑时它就是一条
         *    普通链接，跟改之前一模一样。
         */
        const vfile = parseVideoFileSrc(href ?? "");
        if (vfile) {
          return `<span ${VIDEO_FILE_MARK} data-href="${escapeAttr(vfile.original)}"><a href="${escapeAttr(href ?? "")}"${titleAttr}>${escapeHtml(text)}</a></span>`;
        }
        return `<a href="${escapeAttr(href ?? "")}"${titleAttr}>${escapeHtml(text)}</a>`;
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
    // ⚠️ callout 的 extension 必须注册在**这一层**（跟协议过滤同一批），
    //    而且它自己声明了 `childTokens` —— 否则 `walkTokens` 不会递归进去，
    //    callout 里的 `javascript:` 链接会绕过滤网。
    //
    // ⭐ 数学公式（2026-12-03，#1345）走**同样的路**：tokenizer 层就把源码吃成
    //    一个 token，renderer 直接返回 KaTeX 生成的 HTML。⇒ 它**不经过**
    //    `html` renderer 那道「原始 HTML 一律转义」的闸（那是给用户写的 HTML 的）。
    //    ⚠️ 所以这条路的 XSS 边界由 `trust: false` 一个人撑着 —— 见 `math.ts` 文件头。
    //
    //    块级在前、行内在后：两者 `level` 不同（`block` / `inline`），
    //    顺序只影响同 level 的尝试先后，跟 callout 无交无叉（`>` vs `$$`）。
    extensions: [CALLOUT_EXTENSION, MATH_BLOCK_EXTENSION, MATH_INLINE_EXTENSION],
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
 * @param opts.withHighlight 代码块要不要跑 highlight.js。
 *   - `true`（默认）= 定稿渲染，带语法着色
 *   - `false` = **流式渲染**，跳过着色但**保留同样的结构**
 *     （`<pre><code class="hljs language-x">`，内容为转义纯文本）
 *
 * # 为什么流式也要渲染 md（issue #134）
 *
 * 原来流式期间走**纯文本**（绕开 `{@html}`），代价是用户会看到
 * `**粗体**`、```` ```rust ```` 这些**源码**，然后 done 那一刻整段突然变成
 * 渲染好的样子 —— 视觉上「闪一下 / 跳一下」。
 *
 * ⚠️ 当初选纯文本的判据是「`{@html}` 重建 DOM 比纯文本慢 32 倍」（#134 引 commit 9336a0b）。
 *    这次实测（真模块、浏览器内、2026-10-29）发现**单条消息的成本远没到那个量级**：
 *
 * | 规模 | render | DOM 更新 | 单帧总 |
 * |---|---|---|---|
 * | 2 代码块 / 363 字 | 0.26ms | **0.06ms** | 0.32ms |
 * | 30 代码块 / 5450 字 | 2.15ms | **0.73ms** | 2.88ms |
 * | 60 代码块 / 10910 字 | 3.82ms | **1.45ms** | 5.26ms |
 *
 * ⇒ DOM 更新只占 render 的 1/3~1/5。那个「32 倍」大概是**N 条消息每条都重建**
 *   的场景，不是单条的成本。一帧预算 16.7ms，单条流式渲染完全够。
 *
 * ⚠️ 性能：这是 O(n)。**调用频率决定一切** —— 本函数不知道自己在流式里，
 *    也**不应该**自己排队帧（`$derived` 是同步求值，rAF 写在这里只会得
 *    「每次求值都排一帧」，帧数一点不减）。节流在**事件入口**：
 *    `chat/chatStore.svelte.ts` 的 `flush()` / `FLUSH_MIN_INTERVAL_MS`。
 *
 *    ⚠️ 这里曾写着「流式期间**每帧一次**（由调用方的 rAF 节流保证）」——
 *    那个节流**从 2026-10-29 到 2026-11-22 一直不存在**（承诺挂了近一个月）。
 *    它不存在时的真实形状是一**条增量一次**：50 KB 正文每次 20~60ms，
 *    持续掉帧。现在已经有了，但位置不在 rAF，在 `chatStore` 的帧 + 最小间隔。
 *    先用着，如果量出来掉帧再加记忆化（判据：先证明慢，再优化）。
 */
export function renderBubbleMarkdown(
  source: string,
  opts?: {
    withHighlight?: boolean;
    askButtons?: boolean;
    collapseInjected?: boolean;
    /**
     * 这份 md 所在的**目录** —— 给了才把相对路径解析成绝对（见 `resolveDocSrc`）。
     *
     * ⚠️ 传**目录**不传整路径：这个参数描述的是「参照系」，不是「这篇文章」。
     * 传文件路径进来就得在每个调用点写一次 dirname（= 第二个真相源）。
     */
    baseDir?: string | null;
  },
): string {
  ensureMarked();
  const normalized = normalizeFileEmbeds(defangLinks(source ?? ""));

  /**
   * ⭐ 注入上下文块剥壳（issue #1318）。
   *
   * 为什么在**这里**（而不是库里、不是 DOM 挂载后）：
   * · 这是气泡正文的**唯一出口**（`MarkdownBody` 和 `MarkdownView` 都走它）；
   * · raw 是历史 —— 不洗不迁不改写，脏是既成事实，**出口转码**；
   * · 发生在 `marked` **之前**，所以被折的正文不会被当 markdown 渲染出来。
   *
   * ⚠️ 默认开 —— 新调用点忘了传，默认落在「止血」那一侧（宁可折，不让原文裸奔）。
   *    真的不该折的面（文档阅读器，见 `MarkdownView.svelte`）**显式传 false**。
   */
  const collapsed =
    opts?.collapseInjected ?? true
      ? collapseInjectedBlocks(normalized)
      : { src: normalized, blocks: [] as InjectedBlock[] };
  const src = collapsed.src;

  // ⚠️ 同步设置 + finally 恢复（见 `currentWithHighlight` 的注释：
  //    `parse` 是同步的，所以不存在串场）
  const prev = currentWithHighlight;
  const prevAsk = currentAskButtons;
  const prevInjected = currentInjected;
  const prevBaseDir = currentBaseDir;
  currentWithHighlight = opts?.withHighlight ?? true;
  currentAskButtons = opts?.askButtons ?? true;
  currentInjected = collapsed.blocks;
  // ⚠️ `|| null` 而不是 `?? null`：空串和 undefined 是同一件事（「没有参照物」），
  //    留一个空串进去会让 `resolveDocSrc` 多跑一次无意义的分支。
  currentBaseDir = opts?.baseDir || null;
  try {
    const out = marked.parse(src, { async: false });
    return typeof out === "string" ? out : "";
  } catch {
    /**
     * 渲染失败不能让气泡消失 —— 退化成纯文本（转义后）。
     *
     * ⚠️ 用 `normalized` 而**不是** `src`：`src` 里注入块已被占位替换，
     *    拿它退纯文本会**把块内容弄丢**（只剩一行 `<div …>`）。
     *    降级路上宁可展原文，不可丢内容。
     */
    return escapeHtml(normalized);
  } finally {
    currentWithHighlight = prev;
    currentAskButtons = prevAsk;
    currentInjected = prevInjected;
    currentBaseDir = prevBaseDir;
  }
}

// ⚠️ `escapeHtml` / `escapeAttr` 已搬到 `$lib/markdown/escape.ts`（2026-12-02，issue #1318）：
//    `injected-blocks.ts` 也要用它们，留在这里就成了循环依赖。
