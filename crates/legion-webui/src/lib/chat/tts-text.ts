/**
 * **聊天消息块的朗读文本抽取** —— 纯函数，判据住这里（issue #1509）。
 *
 * # 它解决什么
 *
 * 聊天消息块要加 TTS 朗读，但 agent 的回复是 **markdown**：
 * `**重点**` 不能念成「星号星号重点」，`> [!NOTE]` 不能念成「方括号感叹号 NOTE」，
 * 代码块 / 表格念出来是念经，末尾那排 `[✅ 我选这个](legion://ask)` 是拿来**点**的
 * （界面上已经渲染成按钮了），不是拿来听的。
 *
 * # ⚠️ 为什么不自己写一套 markdown 解析
 *
 * 气泡渲染那条路（`$lib/markdown/render-bubble` 的 `renderBubbleMarkdown`）已经在
 * marked 上挂了**一套扩展**（callout tokenizer / 数学公式 / 协议过滤）。
 * 这里走 **同一个 marked 实例 + 同一套扩展**（`ensureMarked()`），拿到 token 树以后
 * 只做「挑哪些 token、拼成什么文本」—— **和渲染共用同一个 parser**。
 *
 * ⇒ 一条判据：**界面上长什么样，这里就该认成什么样**。
 *   例如 `> [!NOTE]` 在界面上是 callout，这里就必须是 `callout` token ——
 *   不调 `ensureMarked()` 的话它退成 blockquote，`[!NOTE]` 会被当正文念出来。
 *
 * # 三种模式（煊 2026-12-13 拍）
 *
 * | 模式 | 自动念？ | 念什么 |
 * |---|---|---|
 * | `manual` | 不自动（用户点按钮） | 全文 |
 * | `auto` | 自动 | 全文 |
 * | `smart` | 自动 | ≤300 字：全文；＞300 字：**只念重点**（`**强调**` + callout 块）；＞300 字且零重点：**静音** |
 *
 * ⚠️ 300 字是**整条消息按总字数判一次**（不是逐段），见 `SMART_FULL_LIMIT`。
 *
 * # 念什么 / 不念什么（每条都是一条判据）
 *
 * | markdown | 念吗 | 为什么 |
 * |---|---|---|
 * | 正文、标题、列表、引用块 | ✅ 文字 | |
 * | `**强调**` | ✅ 文字；**它所在的那一行**进「重点」集 | 智能模式靠它挑重点（煊 2026-12-14：**按行念**，不拆成碎片） |
 * | `> [!NOTE]` … callout | ✅ **整块**文字，且整块进「重点」集 | 同上（整块都是提醒） |
 * | `*斜体*` / `~~删除线~~` | ✅ 文字，**不**进重点 | 斜体太常见，拿来挑重点全是噪音 |
 * | 行内 `` `code` `` | ✅ 文字 | 多半是名词/命令名，念出来还能听 |
 * | 链接 | ✅ **只念文案**（不念 href） | |
 * | `[文案](legion://ask)` | ❌ **整条跳过** | 那是渲染成按钮的选项，是点的不是听的（煊 2026-12-13 改定） |
 * | ```` ```代码块``` ```` | ❌ | 煊 2026-12-14 拍：念经一样，没必要 |
 * | 表格 | ❌ | 同上（结构化数据，念出来乱） |
 * | 图片 `![说明](x)` | ❌ | 念「说明」不如看图 |
 * | 原始 HTML | ❌ | 界面里是转义文字，来源多半是外部文本 |
 * | `---` 分隔线 / 空行 | ❌ | |
 *
 * # 「重点」的粒度：**整块**，不是强调内那几个字

 * 煊 2026-12-14：「带重点的那行念出来。按行念而不是按符号边界，不会割裂成碎片」，
 * 又钉了一次口径：「**就是按 md 的行概念，不是 html 渲染的行概念 —— 换行只是渲染视觉**」。
 *
 * ⇒ 行 = **markdown 源里用 `\n` 分隔的一行**（软换行 = text token 里的 `\n`，
 * 硬换行 = `br`）：
 *
 * - 一行里只要含一个 `**强调**`，`highlights` 里就放**这一整行**
 * - 一行里可以含很多字（不是只抠 strong 那几个字）；
 * - 同一段里换行写的**各算一行** —— 只管 md 的行，**不管**界面上自动折出来的行
 * - 列表项 / 标题：一行就是一行，不特殊。
 *
 * `*斜体*` / `~~删除线~~` 不让所在行入选（太常见，全是噪音）。
 * callout 仍是**整块**进重点（本来就是提醒，块内不再逐行划）。
 *
 * ⚠️ 别改回「按块（段）」：段内是软换行时，md 里明明是几行，按块会让整段都念。
 *
 * # 计费字符的闸（`too-long`）
 *
 * 后端 `legion-tts` 有硬上限 `TTS_MAX_BILLING_CHARS = 10000` **计费字符**
 * （`crates/legion-ides/src/media_common.rs`，汉字算 2、其它算 1）。
 * 超了就别发请求 —— 在这里先挡住，让 UI 弹一句 toast（煊 2026-12-14 拍）。
 */

import { marked } from "marked";
import { ASK_INTENT, ensureMarked } from "$lib/markdown/render-bubble";

// ══════════════════════════════════════════════════════════════
//  常量
// ══════════════════════════════════════════════════════════════

/** 智能模式的阈值：消息 ≤ 这个字数 ⇒ 全念；＞ ⇒ 只念重点。（煊 2026-12-13 定） */
export const SMART_FULL_LIMIT = 300;

/**
 * 后端 `legion-tts` 的单次文本上限（**计费字符**，汉字算 2、其它算 1）。
 *
 * ⚠️ 这是**抄过来**的第二份数 —— 真源在
 *    `crates/legion-ides/src/media_common.rs` 的 `TTS_MAX_BILLING_CHARS`。
 *    抄的原因：前端要在**花钱之前**挡下来、还要弹 toast，等不到后端回 400。
 *    改后端那个常量时这里要一起改（没找到跨语言的单一真相源机制，先靠注释钉住）。
 */
export const TTS_MAX_BILLING_CHARS = 10_000;

// ══════════════════════════════════════════════════════════════
//  类型
// ══════════════════════════════════════════════════════════════

export type TtsMode = "manual" | "auto" | "smart";

/** 从一条消息的 markdown 里抽出来的两份文本 */
export type SpeechText = {
  /** 全文（剥过记号、去代码/表格/选项） —— `manual` / `auto` / `smart` ≤ 阈值 念它 */
  all: string;
  /** 重点（含 `**强调**` 的那一整行 + callout 块）—— `smart` ＞ 阈值 念它 */
  highlights: string;
  /** `all` 的字数（**码点，不含空白**）—— 智能模式的阈值判据 */
  allChars: number;
};

export type SpeechPick =
  | { speak: true; text: string; via: "all" | "highlights"; billingChars: number }
  | {
      speak: false;
      /** `empty` = 抽不出可念的字；`no-highlight` = ＞阈值且零重点；`too-long` = 超计费字符上限 */
      reason: "empty" | "no-highlight" | "too-long";
      billingChars: number;
    };

// ══════════════════════════════════════════════════════════════
//  token 树的形状（marked 的 Token 是联合类型，这里只要几个公共字段）
// ══════════════════════════════════════════════════════════════

type AnyToken = {
  type: string;
  text?: string;
  href?: string;
  tokens?: AnyToken[];
  items?: AnyToken[];
};

/** 遍历过程中的「重点」收集器 */
type Ctx = {
  highlights: string[];
  /** 已经在 callout 里 ⇒ 里面的 `**强调**` 不再单独进集（整块已经进了） */
  inCallout: boolean;
};

/** 一「行」= markdown 源里的一行（`\n` 分隔）—— **不是**界面上自动折出来的那一行 */
type MdLine = {
  text: string;
  /** 这一行里有没有 `**强调**` ⇒ 整行进「重点」集 */
  strong: boolean;
};

function isAskOption(t: AnyToken): boolean {
  // ⚠️ 跟 render-bubble 的 `isSafeHref` 同一口径（`trim().toLowerCase()`）——
  //    不然 `LEGION://ASK` 会被渲染成按钮、这里却当成普通链接念出来。
  return typeof t.href === "string" && t.href.trim().toLowerCase() === ASK_INTENT;
}

// ══════════════════════════════════════════════════════════════
//  inline：按 **md 行**摊平（`lines` 的最后一项是当前行）
// ══════════════════════════════════════════════════════════════

/** 往当前行追字；字里带 `\n`（软换行）就另起一行 */
function appendText(lines: MdLine[], s: string): void {
  const parts = s.split("\n");
  lines[lines.length - 1].text += parts[0];
  for (let i = 1; i < parts.length; i++) lines.push({ text: parts[i], strong: false });
}

function inlineWalk(tokens: AnyToken[] | undefined, ctx: Ctx, lines: MdLine[]): void {
  for (const t of tokens ?? []) {
    switch (t.type) {
      case "text":
      case "escape":
      case "codespan":
        // 软换行：marked 把 `\n` 留在 text token 里（不是 br）
        appendText(lines, t.text ?? "");
        break;
      case "strong": {
        // ⚠️ 只**标记强调所在的那一行**，不把 strong 内那几个字抠出来进集 ——
        //    煊 2026-12-14：按 md 行念，别割成碎片（整行由 emitBlock 推）
        const from = lines.length - 1;
        const fromLen = lines[from].text.length;
        inlineWalk(t.tokens, ctx, lines);
        if (!ctx.inCallout) {
          for (let i = from; i < lines.length; i++) {
            const seg = i === from ? lines[i].text.slice(fromLen) : lines[i].text;
            if (seg.trim() !== "") lines[i].strong = true;
          }
        }
        break;
      }
      case "em":
      case "del":
        inlineWalk(t.tokens, ctx, lines);
        break;
      case "link":
        // 选项（legion://ask）是拿来点的，不是听的 ⇒ 连文案一起跳过
        if (!isAskOption(t)) inlineWalk(t.tokens, ctx, lines);
        break;
      case "br":
        // 硬换行（行尾两空格 / `\`）—— md 里也是另起一行
        lines.push({ text: "", strong: false });
        break;
      case "image":
      case "html":
      case "checkbox":
        break;
      default:
        // 不认识的 inline token：有 tokens 就递归进去，只有 text 就用 text。
        // （宁可漏一层壳，也不要把正文丢了 —— 同 render-bubble 的「不丢内容」判据）
        if (t.tokens) inlineWalk(t.tokens, ctx, lines);
        else appendText(lines, t.text ?? "");
        break;
    }
  }
}

// ══════════════════════════════════════════════════════════════
//  block：一块一块往 out 里推（块里的**每一 md 行**各推一条）
// ══════════════════════════════════════════════════════════════

/**
 * 把一个「块」（标题 / 段 / 列表项）的 inline 摊成 md 行，**逐行**推。
 *
 * 行里含 `**强调**` ⇒ **这一整行**进 `highlights`（「按 md 行念，不拆碎片」）。
 */
function emitBlock(tokens: AnyToken[] | undefined, ctx: Ctx, out: string[]): void {
  const lines: MdLine[] = [{ text: "", strong: false }];
  inlineWalk(tokens, ctx, lines);
  for (const l of lines) {
    const s = l.text.trim();
    if (!s) continue;
    out.push(s);
    if (l.strong && !ctx.inCallout) ctx.highlights.push(s);
  }
}

function blockText(tokens: AnyToken[], ctx: Ctx, out: string[]): void {
  for (const t of tokens) {
    switch (t.type) {
      case "heading":
      case "paragraph":
        emitBlock(t.tokens, ctx, out);
        break;
      case "text":
        if (t.tokens) emitBlock(t.tokens, ctx, out);
        else if ((t.text ?? "").trim() !== "") out.push((t.text ?? "").trim());
        break;
      case "blockquote":
        blockText(t.tokens ?? [], ctx, out);
        break;
      case "callout": {
        // 整块 callout 都是重点：块内文字既进全文，也**整块**进重点
        const prev = ctx.inCallout;
        ctx.inCallout = true;
        const inner: string[] = [];
        blockText(t.tokens ?? [], ctx, inner);
        ctx.inCallout = prev;
        const s = inner.join("\n").trim();
        if (s) {
          out.push(s);
          ctx.highlights.push(s);
        }
        break;
      }
      case "list":
        for (const item of t.items ?? []) blockText(item.tokens ?? [], ctx, out);
        break;
      case "list_item":
        blockText(t.tokens ?? [], ctx, out);
        break;
      case "code":
      case "table":
      case "html":
      case "hr":
      case "space":
      case "def":
        // 不念：代码/表格念出来是念经；html 是外部来的；分隔线没有字
        break;
      default:
        if (t.tokens) blockText(t.tokens, ctx, out);
        else if (typeof t.text === "string" && t.text.trim() !== "") out.push(t.text.trim());
        break;
    }
  }
}

// ══════════════════════════════════════════════════════════════
//  对外
// ══════════════════════════════════════════════════════════════

/** 字数：**码点**，且**不含空白**（空白是排版，不是字数）。 */
function countChars(text: string): number {
  let n = 0;
  for (const ch of text) if (!/\s/.test(ch)) n++;
  return n;
}

/**
 * 计费字符（**必须跟后端 `media_common::billing_chars` 一致**）：
 * 汉字算 2、其它算 1。汉字的码点范围也照抄 Rust 那边 `is_han` 的四段。
 *
 * ⚠️ 只用来**提前挡**超长（`too-long`）—— 真计费以东边 dgc 的响应头为准。
 */
export function billingChars(text: string): number {
  let n = 0;
  for (const ch of text) {
    const cp = ch.codePointAt(0) ?? 0;
    const han =
      (cp >= 0x3400 && cp <= 0x4dbf) ||
      (cp >= 0x4e00 && cp <= 0x9fff) ||
      (cp >= 0xf900 && cp <= 0xfaff) ||
      (cp >= 0x20000 && cp <= 0x3ffff);
    n += han ? 2 : 1;
  }
  return n;
}

/**
 * 抽出一条消息的「全文」和「重点」两份文本。
 *
 * ⚠️ 调用前**不用**自己调 `ensureMarked()` —— 这个函数里会调（它是幂等的）。
 */
export function extractSpeech(source: string): SpeechText {
  ensureMarked();
  const tokens = (marked.lexer(source ?? "") ?? []) as unknown as AnyToken[];
  const ctx: Ctx = { highlights: [], inCallout: false };
  const blocks: string[] = [];
  blockText(tokens, ctx, blocks);

  const all = blocks.join("\n").trim();
  const highlights = ctx.highlights
    .map((s) => s.replace(/[ \t]*\n[ \t]*/g, "\n").trim())
    .filter((s) => s !== "")
    .join("\n")
    .trim();

  return { all, highlights, allChars: countChars(all) };
}

/**
 * 按模式挑出**这一次要念的文本**。
 *
 * - `manual` / `auto` ⇒ 全文（差别只在自动不自动，那是调用方的事）
 * - `smart` ⇒ ≤ `SMART_FULL_LIMIT` 字念全文；＞ 只念重点；零重点 ⇒ 静音
 * - 超 `TTS_MAX_BILLING_CHARS` ⇒ 不念（`too-long`），由 UI 弹 toast
 */
export function pickSpeech(source: string, mode: TtsMode): SpeechPick {
  const parts = extractSpeech(source);

  // ⚠️ 阈值是**整条消息按总字数判一次**，不是逐段判
  const useHighlights = mode === "smart" && parts.allChars > SMART_FULL_LIMIT;
  const text = useHighlights ? parts.highlights : parts.all;

  if (text.trim() === "") {
    return {
      speak: false,
      reason: useHighlights ? "no-highlight" : "empty",
      billingChars: 0,
    };
  }

  const billing = billingChars(text);
  if (billing > TTS_MAX_BILLING_CHARS) {
    return { speak: false, reason: "too-long", billingChars: billing };
  }

  return {
    speak: true,
    text,
    via: useHighlights ? "highlights" : "all",
    billingChars: billing,
  };
}
