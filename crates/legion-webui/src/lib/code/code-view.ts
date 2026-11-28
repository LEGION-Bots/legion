/**
 * 「一份源码怎么放进代码视图」—— 判据在这里，**不在组件里**。
 *
 * 跟 `document/text-view.ts` 同一个理由：写在 `.svelte` 里就只能靠「渲染一大段
 * 代码看输出」来测，阈值和边界都是猜测。抽出来之后它们就是普通函数调用。
 *
 * ## 两道闸，管的是两件不同的事
 *
 * | 闸 | 防什么 | 越界后 |
 * |---|---|---|
 * | 行数上限 | **DOM 节点爆炸**：每行一个 `<div>`，十万行就是十万个 | 只渲染前 N 行，**明说截了** |
 * | 字符数上限 | **高亮耗时**：hljs 是线性扫描，两兆字符要几百毫秒到几秒 | 不着色，**照样全显** |
 *
 * ⚠️ 两个闸**不能合成一个**。合成一个的话「文件很大 ⇒ 干脆不显示」或者
 * 「不显示 ⇒ 用户以为文件就这么点」，两种都是丢内容。截断要说到明处，
 * 而「没着色」只是观感降级 —— 内容一个字都不少。
 */

/**
 * 一次最多渲染多少行。
 *
 * 5000 行 ≈ 一个中等大小的源文件（`viewers.rs` 384 行，legion 里最大的
 * 单文件也就两千出头）。真要看更大的，用户该用自己熟悉的编辑器 ——
 * 右栏这一格是「瞄一眼」，不是「读一整本书」。
 */
export const CODE_LINE_LIMIT = 5000;

/**
 * 超过这个字符数就**不做语法高亮**（但仍然显示）。
 *
 * 20 万字符 ≈ 5000 行 × 40 字符，正好跟行数闸在同一个量级：
 * 到那一步，滚动本身就已经比着色更痛了。
 */
export const HIGHLIGHT_CHAR_LIMIT = 200_000;

export type CodeSlice = {
  /** 真正要渲染的那段文本（**原样切片**，一个字节都不改） */
  shown: string;
  /** 这份文件一共多少行 */
  totalLines: number;
  /** 显示了多少行（= 行号槽要画几个数字） */
  shownLines: number;
  /** 是不是截了（截了就**必须**在界面上说出来） */
  truncated: boolean;
};

/**
 * 按行数上限切一刀。
 *
 * ## ⚠️ 三个边界，每个都有人踩过
 *
 * - **空文件** → 1 行（一个空白行），不是 0 行。0 行会让行号槽是空的，
 *   看起来像「组件没渲染」。
 * - **末尾换行**（`"a\n"`）→ 2 行。`<pre>` 也真的会画出第二行空白，
 *   行号跟着它才对得上；按 `split` 去掉空尾巴会让行号和内容错开一行。
 * - **CRLF** → 按 `\n` 数行，`\r` 原样留在行尾（浏览器当空白，看不见）。
 *   这里**不做换行符归一** —— 归一就是改内容，而这是只读视图。
 */
export function sliceLines(text: string, limit: number = CODE_LINE_LIMIT): CodeSlice {
  const totalLines = countLines(text);
  if (totalLines <= limit) {
    return { shown: text, totalLines, shownLines: totalLines, truncated: false };
  }
  // 切到「第 limit 个换行」之前（不含它）⇒ 正好 limit 行，且原文一个字节不改
  let cut = 0;
  for (let i = 0; i < limit; i++) {
    const next = text.indexOf("\n", cut);
    // 理论上走不到（totalLines > limit 保证至少有 limit 个换行），
    // 但真走到了就说明上面的数法算错了 —— 宁可少显示也不越界
    if (next === -1) break;
    cut = next + 1;
  }
  return {
    shown: text.slice(0, cutEnd(text, cut)),
    totalLines,
    shownLines: limit,
    truncated: true,
  };
}

/**
 * 切到第 `cut` 个字节（它指向一个 `\n`）之前 —— 但**要连同整个换行符一起去掉**。
 *
 * ## ⚠️ 这个函数是为了一个真 bug 存在的（写测试时才发现的）
 *
 * 一开始写的是 `text.slice(0, cut - 1)`（去掉 `\n`）。对 LF 文件没问题，
 * 对 **CRLF** 就留下一个孤立的 `\r` 在最后一行末尾。而 HTML 解析器会把单独的
 * `\r` **当成换行** ⇒ 屏幕上多一行，**行号从截断那一行开始就全错位**。
 *
 * 跟「尾部换行也算一行」是同一类病：**换行符可能是两个字节（`\r\n`）**，
 * 只去掉后一个，剩下的那个就是脏数据 —— 而它在屏幕上看起来就是多一行。
 */
function cutEnd(text: string, cut: number): number {
  // `cut` 指向 `\n`（或 == text.length），先去掉它
  let end = cut > 0 && text.charCodeAt(cut - 1) === 10 ? cut - 1 : cut;
  // 前一个是 `\r` ⇒ 那是 `\r\n` 的前半，也得一起去
  if (end > 0 && text.charCodeAt(end - 1) === 13) end -= 1;
  return end;
}

/** 行数：换行符个数 + 1（见上面「末尾换行」那条）。 */
export function countLines(text: string): number {
  let n = 1;
  for (let i = 0; i < text.length; i++) if (text.charCodeAt(i) === 10) n++;
  return n;
}

/** 这段文本值不值得送去高亮（太大就不着色，见文件头那两个闸）。 */
export function shouldHighlight(text: string): boolean {
  return text.length <= HIGHLIGHT_CHAR_LIMIT;
}
