/**
 * 数学公式（KaTeX）—— 两个 marked extension：`$$…$$` 块级 + `$…$` 行内。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 先读这段：**为什么行内 `$` 的判据是「宁可认不出」**
 * ══════════════════════════════════════════════════════════════
 *
 * `$` 在自然语言里有第二个身份：**货币符号**。一句「单价 $50，总价 $500」
 * 在贪婪匹配下会变成「单价 50，总价 500」外加两个公式 —— 那不是渲染错误，
 * 那是**把用户的钱改了**，而且不报错。
 *
 * ⇒ 采用 pandoc / katex auto-render 那一族的保守规则，**四道否定**：
 *
 * | # | 规则 | 挡的是什么 |
 * |---|---|---|
 * | ① | 开 `$` 后不能是空白 | `$ x $` 这种「大概不是公式」 |
 * | ② | 内容末尾不能是空白 | `$5 和 $` —— 货币句的典型形状 |
 * | ③ | 闭 `$` 后不能是数字 | `$x$10` |
 * | ④ | 闭 `$` 后不能是 ASCII 字母 | `$HOME$PATH`（shell 变量连写） |
 *
 * ④ 的代价：`$a$b` 不渲染。但 `$a$ b` 正常 —— 数学写法里两个公式之间
 * 本来就有分隔符。**误判的代价不对称**：漏认 → 用户看到源码（自己知道要改）；
 * 误认 → 用户看到一段被悄悄改过的文字（谁都不知道）。
 *
 * ⚠️ 中文不受 ④ 影响（`\w` 在 JS 里默认只匹配 ASCII），所以 `$x$，`
 *    这种中文标点直接跟在公式后的写法是通的。
 *
 * # 代码块 / 行内代码里的 `$` 不用管
 *
 * 实测（2026-12-03，marked 18.1.1）：```` ```\n$$x$$\n``` ```` 和
 * `` `$a$` `` 都**不会**进到 inline tokenizer —— marked 的 code tokenizer
 * 优先级更高，字符串原样落在 `<code>` 里。这一条是**实测的**，不是推理的。
 *
 * # 未闭合怎么办
 *
 * 一律**不认**（tokenizer 返回 `undefined`）⇒ 原文进段落，用户看到自己写的
 * `$$`。判据同 #437（`html: () => ""` 让整段蒸发）：**认不出来也不许吞内容**。
 * 顺带的好处：流式输出时 `$` 先到一个、`$` 后到 —— 中间那一瞬显示原文，
 * 闭合的同一帧变成公式，不需要任何额外的占位机制。
 *
 * # 为什么不像 mermaid 那样「同步占位 → 挂载后异步增强」
 *
 * 因为 `katex.renderToString` 是**同步**的（mermaid 要 `await mermaid.render`）。
 * 一个同步能算完的东西去走异步管道，等于给每个公式配一次 DOM 重建。
 * ⚠️ 代价是**流式期间每帧重算**（跟代码高亮同一条约定，量级见 render-bubble.ts
 *    里那张 0.26ms/2.15ms 的表）。katex 单条实测见本文件末尾的注释。
 *
 * # 安全（这一版只做到「katex 自己的默认」）
 *
 * `trust: false` 是 katex 的默认值，显式写出来是为了让它成为**可见的决定**：
 * `\href{javascript:…}` / `\htmlStyle{…}` 这类命令在 `trust: false` 下**不生效**，
 * 退化成一段红字原文。`throwOnError: false` 让语法错的公式也退化成红字而不是抛异常。
 *
 * ⚠️ 输出是**直接进 `{@html}` 的 HTML**（跟 `CALLOUT_EXTENSION` 同一条路，
 *    它不经过 `html` renderer 那道「原始 HTML 一律转义」的闸）——
 *    也就是说**这条路的 XSS 边界完全由 katex 的 `trust` 决定**。
 *    将来若要放开 `\color` / `\htmlClass` 之类，必须同时想清楚这一层。
 */

import katex from "katex";
import type { TokenizerAndRendererExtension } from "marked";
import { escapeHtml } from "$lib/markdown/escape";

/**
 * 公式外面那层 wrapper 的标记，给 CSS 和测试一个稳定的钩子。
 *
 * ⚠️ 值里带不上「这是第几个公式」—— 同一段文字渲染两遍必须是同一串字节，
 *    所以别在这里塞自增 id（那会让 `{@html}` 每次都整段重建）。
 */
export const MATH_MARK = "data-math";

/** 块级（`$$…$$`）与行内（`$…$`）的判别值 —— 测试和 CSS 都按这两个字面量认。 */
export type MathKind = "block" | "inline";

/**
 * 我们自己产出的 token 形状。
 *
 * ⚠️ **不能写 `interface MathToken extends Token`** —— marked 的 `Token` 是**联合类型**
 * （`Tokens.Space | Tokens.Code | …`），`extends` 一个联合直接 TS2312。
 * renderer 拿到的静态类型也只是 `Tokens.Generic`（`[index: string]: any`），
 * 所以下面统一用 `as unknown as MathToken` 收窄 —— 这两个字段是**我们自己写的**，
 * 位置就在旁边的 tokenizer 里，收窄是安全的。
 */
interface MathToken {
  /** 交给 KaTeX 的 TeX 源码（**已去掉定界符**，且首尾空白已 trim）。 */
  text: string;
  /** `true` = `$$…$$`（display 模式，独占一行居中）。 */
  displayMode: boolean;
}

/**
 * 把一条公式渲染成 HTML。
 *
 * ## 为什么 `catch` 里还要兜一层
 *
 * `throwOnError: false` 覆盖的是**TeX 语法错**。katex 内部还有一类真异常
 * （栈溢出、`\def` 递归、极端深嵌套）在 `throwOnError: false` 下**照样抛**：
 *
 * ```text
 * RangeError: Maximum call stack size exceeded
 * ```
 *
 * 而这里抛出去的后果是**整个气泡渲染失败**（`renderBubbleMarkdown` 一整个
 * 字符串都没有了）—— 一条坏公式干掉整条消息，比公式显示不出来严重得多。
 * ⇒ 兜住，退回成 `<code>` 里的原文：**退化了，但内容还在。**
 */
function renderMath(token: MathToken, kind: MathKind): string {
  const tex = String(token.text ?? "").trim();
  if (!tex) return "";
  try {
    const html = katex.renderToString(tex, {
      displayMode: token.displayMode === true,
      throwOnError: false,
      // ⚠️ 走 token 而不是裸色值 —— `check:tokens` 扫的是字面量，
      //    而这里也正好该跟着主题走（红在浅色/深色下不是一个红）。
      errorColor: "var(--danger)",
      // 显式写 = 让「不信任输入」成为一条看得见的决定，见文件头「安全」。
      trust: false,
    });
    return `<span ${MATH_MARK}="${kind}">${html}</span>`;
  } catch {
    return `<code ${MATH_MARK}="${kind}-error">${escapeHtml(tex)}</code>`;
  }
}

/**
 * 块级：`$$…$$`（可以跨行）。
 *
 * ## 为什么正则**不要求** `$$` 后面跟行尾
 *
 * 一开始写的是 `^\$\$…\$\$[ \t]*(?:\n+|$)`（要求独占一行）。实测发现
 * `$$a$$ 后面还有文字` 会掉到 inline 层，被识别成 ``$<公式a>$`` ——
 * 一个 `$` 和一个 `$$` 各认一半，丑得没法看。
 *
 * ⇒ 块级只按「配对」匹配，吃掉 `$$…$$` 这几个字节就交还控制权，
 * 剩下的文字由 lexer 接着处理（marked 的约定就是 token.raw 决定消费多少）。
 * 于是 `$$a$$ 尾巴` = 一个公式 + 一段正文。
 *
 * ⚠️ 反过来的代价：`$$` 没闭合时会一路找到**很远**的下一个 `$$`。
 *    这是 `$$` 语法的固有形状（LaTeX 亦然），不是这里引入的 ——
 *    但它意味着「一个孤立的 `$$` 可能吞掉后面半页」。真出现时人一眼能看见
 *    （半页都变成一条公式），比静默吞内容好。
 */
export const MATH_BLOCK_EXTENSION: TokenizerAndRendererExtension = {
  name: "mathBlock",
  level: "block",
  start(src) {
    // 块级只可能在**行首**成立，先做一次廉价筛选，省掉大量无谓的 tokenizer 调用
    const i = src.search(/^\$\$/m);
    return i < 0 ? undefined : i;
  },
  tokenizer(src) {
    /**
     * 三段：开 `$$` / 中间的 TeX / 闭 `$$`。
     * `[ \t]*\n?` 让 `$$\n…\n$$` 和 `$$…$$` 是同一种 token
     * （否则用户会被「换行没换行」这种无关差异惩罚）。
     */
    const m = /^\$\$[ \t]*\n?([\s\S]+?)\n?[ \t]*\$\$/.exec(src);
    if (!m) return;
    const tex = m[1].trim();
    if (!tex) return; // 空公式 `$$$$` 不认 —— 认了就只剩一个空白的框
    return {
      type: "mathBlock",
      raw: m[0],
      text: tex,
      displayMode: true,
    };
  },
  renderer(token) {
    return `<div class="md-math-block">${renderMath(token as unknown as MathToken, "block")}</div>\n`;
  },
};

/**
 * 行内：`$…$`，以及**掉到行内层的** `$$…$$`。
 *
 * ## 为什么行内层也要认 `$$`
 *
 * 见 `MATH_BLOCK_EXTENSION` 那段：块级只吃掉自己那几个字节，所以
 * `a $$b$$ c`（`$$` 不在行首）会落到这里。跑分两档，display 优先 ——
 * 否则 `$$b$$` 会被单 `$` 的规则切成 `$<b>$`（同一个「认一半」的形状）。
 */
export const MATH_INLINE_EXTENSION: TokenizerAndRendererExtension = {
  name: "mathInline",
  level: "inline",
  start(src) {
    const i = src.indexOf("$");
    return i < 0 ? undefined : i;
  },
  tokenizer(src) {
    // ① display：`$$…$$`（可跨行）。跟块级同一个形状，只是落在了行内。
    const d = /^\$\$([\s\S]+?)\$\$/.exec(src);
    if (d) {
      const tex = d[1].trim();
      if (tex) {
        return { type: "mathInline", raw: d[0], text: tex, displayMode: true };
      }
    }

    /**
     * ② inline：`$…$`。四道否定逐条对应文件头那张表。
     *
     * ⚠️ `[^$\n]` 里的 `\n` 是**故意的**：行内公式不跨行。
     *    跨行的 `$` 在段落里更可能是「上一段末尾一个美元、下一段开头一个」，
     *    连起来渲染成一条公式是完全无法解释的。
     */
    const m = /^\$(?![\s$])([^$\n]*?[^\s$])\$(?![\dA-Za-z])/.exec(src);
    if (!m) return;
    return {
      type: "mathInline",
      raw: m[0],
      text: m[1],
      displayMode: false,
    };
  },
  renderer(token) {
    const t = token as unknown as MathToken;
    /**
     * 行内层的 display 公式要**自己独占一行**（`<div>`），否则它会被
     * 塞在 `a` 和 `c` 之间的行内流里，居中效果完全出不来。
     */
    if (t.displayMode) {
      return `<div class="md-math-block">${renderMath(t, "block")}</div>`;
    }
    return renderMath(t, "inline");
  },
};

/* ══════════════════════════════════════════════════════════════
   ⭐ 实测记录（2026-12-03）—— 文件头「见本文件末尾的注释」指的就是这里

   ## 稳态渲染代价（vite-node，node 环境，`renderBubbleMarkdown(…, {withHighlight:false})`）

   | 输入 | 时间 |
   |---|---|
   | 对齐臂：无公式 640 字符（20 段同样的正文） | 0.073 ms |
   | 1 组 = 2 行内 + 1 块级（78 字符） | 0.252 ms |
   | 30 组 = 60 行内 + 30 块级（2340 字符） | 3.679 ms |

   ⇒ 摊下来 ≈ **0.04ms / 条公式**（3.679 − 0.073 对齐臂的差 ÷ 90）。
   流式一帧 16.7ms 的预算里，90 条公式只吃掉 22%。

   ⚠️ 这是**稳态重渲**（同一份源反复 parse），不是首帧。首帧还要算模块加载和
   字体，别拿这个数说「打开一条消息只要 3.7ms」。

   ## 浏览器里（`math-probe.html`，headless Chromium，dev server）

   - 686 字符 / 7 个 `data-math`：`renderBubbleMarkdown` 一次 **15.40ms**
     （含首次 katex 模块预热 + 字体检查，不是稳态值）
   - `document.fonts` 里 KaTeX_Main / Math / Size1 / Size2 / AMS 五个家族都在册
     —— 证明 `bubble.css` 里那句 `@import` 真的把字体带进来了
   - 窄容器（326px）里超宽公式：`scrollWidth=430 > clientWidth=326`，
     `overflow-x: auto` 真的在滚，气泡没被撑破

   ## 生产构建

   `npm run build` → 59 个 `KaTeX_*` 字体进 `dist/`，产物 CSS 里 554 处 `katex` 规则。

   ⚠️ **没验过的**：真 Tauri 窗口（WebView2）里的渲染。快通道是 Chromium，
   WebView2 同核但字体回退链不同 —— 要等打包后在真壳里看一眼才算数。
   ══════════════════════════════════════════════════════════════ */