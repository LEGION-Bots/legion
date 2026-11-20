/**
 * ⭐ **mermaid 源码的「已知坑」修复**（#640 续）—— 纯函数，可单测。
 *
 * ## 为什么需要它（2026-11-20 真机事故）
 *
 * 我给煊画的一张流程图渲染失败 **23 次**，一次都不知道 —— 失败只进日志。
 * 罪魁是边标签里写了 `\"` 想转义引号：
 *
 * ```text
 * C -->|"format!(\"{e:#}\")"| D[...]
 * ```
 *
 * 而 mermaid **引号内没有反斜杠转义**（官方 MERMAID-FORMAT.md 原话：
 * “Mermaid has no escape inside quotes”）。所以 `\"` 不是一个字符，是
 * 「字面反斜杠 + 闭合引号」⇒ 标签在 `\"` 处就关了，后面的 `{` 掉到语法位置上，
 * 解析器把它当**菱形开始**，报：
 *
 * ```text
 * Parse error on line 4: got 'DIAMOND_START'
 * ```
 *
 * ⇒ 报错方向和真因**完全相反**（让人去数花括号）。这就是为什么需要兜底，
 *   而不是只靠 guidance。
 *
 * ## ⚠️ 判据：为什么不能「见到 `\"` 就改」
 *
 * 因为 **`\"` 有时是合法的**：
 *
 * ```text
 * A["C:\"]      ← 合法！label 就是 C:\ ，那个引号是正常的闭合引号
 * ```
 *
 * 无条件替换会把 `C:\` 改成 `C:"` —— 语法不坏，**内容坏了**（实测过）。
 * 那比报错更糟：用户看到一张画错的图，还以为是对的。
 *
 * ### 所以判据是「引号配对扫描」，不是「找反斜杠」
 *
 * mermaid 的标签开引号一定紧跟在 `[` `(` `{` `|` 之后。从这个开引号起扫，
 * 遇到的**第一个**裸引号就是闭合引号 —— 闭合之后**必须**是对应的闭合括号
 * （`[`→`]`、`(`→`)`、`{`→`}`、`|`→`|`）。
 *
 * - 对上了 ⇒ 这是个正常标签，**一个字节都不动**（no-op 保证）
 * - 对不上 ⇒ 那次「闭合」是误判，真正意图是内容里的引号 ⇒ 换成 `#34;`
 *
 * 拿 `A["format!(\"{e:#}\")"]` 走一遍：
 *
 * | 步骤 | 扫到 | 闭合引号后面是 | 判定 |
 * |---|---|---|---|
 * | ① | `format!(\` 后的 `"` | `{` | 对不上 `]` ⇒ 改 `#34;` |
 * | ② | `{e:#}\` 后的 `"` | `)` | 对不上 `]` ⇒ 改 `#34;` |
 * | ③ | 末尾 `"]` 的 `"` | `]` | 对上 ⇒ 完成 |
 *
 * 结果 `A["format!(#34;{e:#}#34;)"]`，label 渲染出来是 `format!("{e:#}")`
 * —— 逐字正确（实测 charCode 比对过，没有残留反斜杠）。
 *
 * ## ⚠️ 为什么用 `#34;` 而不是 `#quot;`
 *
 * 两种都能用（都是 HTML 实体），但 mermaid **自己的打印器**用十进制
 * （`MERMAID-FORMAT.md`：`"` as `#34;`）。跟官方一致，减少一种写法。
 *
 * ## ⚠️ 为什么**不**按报错行号定位
 *
 * 因为行号会骗人。实测：标签引号**根本没闭合**时，解析器会一路吃下去，
 * 最后在**后面某个箭头**上才放弃（Mermaid2Img 的排查指南也这么说：
 * “the next arrow is where it finally gives up”）。
 *
 * ⇒ 整图扫描，判据只依赖源码本身。合法输入上必然 no-op。
 */

/**
 * 修复规则 id —— **同时也是 help 文案的 key**。
 *
 * ⚠️ 规则 id 对应的是**代码形态**（「标签里的引号写成 `\"`」），
 * 不是报错里的 token 名。实测同一个 `\"` 在不同位置会报
 * `DIAMOND_START` 或 `STR`，**按 token 名归因方向就是错的**。
 */
export type MermaidRuleId = "escapedQuote";

export type MermaidRepair = {
  /** 修好的源码（只在规则命中时才返回，否则整个结果是 `null`） */
  src: string;
  /** 命中的规则与次数 —— UI 靠它决定「已自动修正」和 help 文案 */
  rules: { id: MermaidRuleId; count: number }[];
};

/** 标签的开括号 → 它必须配对的闭括号 */
const CLOSER: Record<string, string> = {
  "[": "]",
  "(": ")",
  "{": "}",
  "|": "|",
};

/** 误用引号的替换目标（官方打印器用的十进制实体码） */
const QUOTE_ENTITY = "#34;";

/**
 * 扫描**一行**，把误用的引号换成实体码。
 *
 * 纯字符串操作，不碰 DOM、不认识 mermaid 语法树 —— 只认「开括号 + 引号」
 * 这个局部形态。认不出的东西一律不动（宁可修不好，也不改坏）。
 */
function repairLine(input: string): { text: string; count: number } {
  let line = input;
  let count = 0;

  /**
   * ⚠️ 每次替换都会让字符串变**长**（`\"` 两字符 → `#34;` 四字符），
   * 所以不能用「长度变短 ⇒ 结束」当终止条件。真正的终止依据是
   * **每次替换都吃掉一个裸引号**（图中的引号是有限的）。
   *
   * `guard` 只是最后一道保险：防止将来改坏了变成死循环。
   */
  let i = 0;
  let guard = 0;
  while (i < line.length && guard++ < 1000) {
    const ch = line[i]!;
    const closer = CLOSER[ch];
    if (!closer) {
      i++;
      continue;
    }

    /** 开括号后面必须**紧跟**引号才算标签（`A[ "x" ]` 不认，保守跳过） */
    if (line[i + 1] !== '"') {
      i++;
      continue;
    }

    /** 从开引号之后找第一个裸引号 —— mermaid 没有转义，它就是闭合引号 */
    const close = line.indexOf('"', i + 2);
    if (close < 0) {
      /** 引号根本没闭合：不是本规则能处理的，交给原文报错 */
      i++;
      continue;
    }

    /** 跳过闭合引号后的空白（`A["x"] --> B` 里标签和空格之间是正常形态） */
    let after = close + 1;
    while (after < line.length && (line[after] === " " || line[after] === "\t")) {
      after++;
    }

    if (line[after] === closer) {
      /** 合法标签 —— **一个字节都不动** */
      i = after + 1;
      continue;
    }

    /**
     * 闭合引号后面不是该有的闭括号 ⇒ 这个引号其实是**内容**
     * ⇒ 换成实体码。如果它前面紧挨着反斜杠（作者想转义），
     * 那个反斜杠也一起吃掉 —— 留着它会变成字面反斜杠显示在图上。
     */
    const hasBackslash = close > 0 && line[close - 1] === "\\";
    const cutFrom = hasBackslash ? close - 1 : close;
    line = line.slice(0, cutFrom) + QUOTE_ENTITY + line.slice(close + 1);
    count++;
    /** ⚠️ 不推进 `i` —— 标签还没闭合，继续在同一个标签里扫 */
  }

  return { text: line, count };
}

/**
 * 修一整张图。**没有规则命中时返回 `null`**（= 原样，调用方不该重渲染）。
 *
 * ⚠️ 这个函数**不做验证**。修完能不能 parse 必须由调用方**重新渲染一次**确认 ——
 * 「改对了」和「改完能跑」是两件事，只有后者算数（实测数据：
 * mermaid.tools/fix 也是这个规矩，“every rule is a no-op on valid Mermaid”）.
 */
export function repairMermaidSource(src: string): MermaidRepair | null {
  let total = 0;
  const text = src
    .split("\n")
    .map((line) => {
      const r = repairLine(line);
      total += r.count;
      return r.text;
    })
    .join("\n");

  if (total === 0) return null;
  return { src: text, rules: [{ id: "escapedQuote", count: total }] };
}
