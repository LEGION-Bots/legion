/**
 * 「开源许可」清单的**截取**（#1587，煊 2026-12-16 拍）。
 *
 * 那份 md 是 1 MB / 22,598 行 —— 整份丢给 `MarkdownBody` 实测要 ~260 ms 首帧、
 * 9,232 个 DOM 节点。煊：截一段，剩下的给「查看更多」用系统 opener 打开整份文件。
 *
 * ## 在哪儿切
 *
 * 1. **标题前**（`#` / `##` / `###`，且**不在围栏代码块里**）—— 切出来是完整的几节。
 *    这份文件里 `### Apache License 2.0` 的许可正文是一个 ~2,000 行的代码块，
 *    按字数硬切会切在代码块正中间。
 *    实测（真文件 + 6,000 字预算）：最后一条放得下的标题边界是
 *    `### Apache License 2.0` 之前（480 字符 / 24 行 ⇒ 标题 + 一句引言 + 版本行 +
 *    Rust crates 分布表）。⚠️ 这两个数字跟着文件变：2026-12-16 砍掉「口径」那一节
 *    后从 1,793 字 / 39 行降到现在的值 —— 改产物开头就重新量一次。
 * 2. 预算里一条标题边界都没有 ⇒ 退到「最后一行放得下的、**不在围栏里**的行」。
 *
 * ⚠️ 围栏跟踪**按行首**判：许可正文住在 ``` 围栏里，里面满是 `## 1. Provision…`
 *    这种行 —— 不认围栏就会在代码块里认出一个「标题」然后切在它前面。
 */

/** 一行是不是围栏边界（``` 或 ~~~，前面最多允许 3 个空格）。 */
function isFenceLine(line: string): boolean {
  return /^\s{0,3}(```|~~~)/.test(line);
}

/** 一行是不是 markdown 标题（1~3 级 —— 这份文件只用到这三档）。 */
function isHeadingLine(line: string): boolean {
  return /^#{1,3} /.test(line);
}

export type Excerpt = {
  /** 截出来的那段 md（未截断时就是原文） */
  text: string;
  /** 截了多少行（没截断 = 全文行数） */
  shownLines: number;
  /** 全文多少行 */
  totalLines: number;
  truncated: boolean;
};

/**
 * 从 `source` 截出开头一段（预算 `maxChars` 字符）。
 *
 * @param source   整份 md
 * @param maxChars 字符预算（按 JS 字符串长度 —— 这份文件里基本是 ASCII）
 */
export function excerptMarkdown(source: string, maxChars: number): Excerpt {
  const lines = source.split("\n");
  const totalLines = lines.length;

  if (source.length <= maxChars || maxChars <= 0) {
    return { text: source, shownLines: totalLines, totalLines, truncated: false };
  }

  // 每行在 source 里的起始偏移
  const starts: number[] = new Array<number>(lines.length);
  let acc = 0;
  for (let i = 0; i < lines.length; i++) {
    starts[i] = acc;
    acc += lines[i].length + 1;
  }

  // ── 1) 标题边界：最后一条放得下、且不在围栏里的标题 ──
  let inFence = false;
  let headingCut = -1;
  for (let i = 0; i < lines.length; i++) {
    if (starts[i] > maxChars) break;
    const line = lines[i];
    if (!inFence && isHeadingLine(line)) {
      headingCut = i;
      continue; // 标题行本身不是围栏行 —— 别去 toggle
    }
    if (isFenceLine(line)) inFence = !inFence;
  }
  if (headingCut > 0) {
    return {
      text: lines.slice(0, headingCut).join("\n"),
      shownLines: headingCut,
      totalLines,
      truncated: true,
    };
  }

  // ── 2) 兜底：最后一行放得下、且切完不在围栏里 ──
  let cut = 0;
  inFence = false;
  for (let i = 0; i < lines.length; i++) {
    if (starts[i] + lines[i].length > maxChars) break;
    if (isFenceLine(lines[i])) inFence = !inFence;
    if (!inFence) cut = i + 1;
  }
  if (cut === 0) cut = 1; // 预算小到连第一行都放不下：至少不给空串
  return {
    text: lines.slice(0, cut).join("\n"),
    shownLines: cut,
    totalLines,
    truncated: cut < totalLines,
  };
}
