import { describe, expect, it } from "vitest";
import { renderBubbleMarkdown } from "./render-bubble";
import { MATH_MARK } from "./math";

/**
 * 数学公式（KaTeX）。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 这个文件测的是「**认不认**」，不是「**好不好看**」
 * ══════════════════════════════════════════════════════════════
 *
 * 项目的 vitest 环境是 **node**（没有 jsdom），`getBoundingClientRect()`
 * 不存在 ⇒ 公式到底排成多大、上下标对没对齐、超宽滚不滚，**这里量不到**。
 * 那类只能靠快通道浏览器 + 截图验（见 PR 正文）。
 *
 * 这里钉的是两类**沉默失效**，它们在肉眼下都不像 bug：
 *
 * | 病 | 症状 | 谁会发现 |
 * |---|---|---|
 * | 货币被吃 | 「单价 $50，总价 $500」→「单价 50，总价 500」外加两个公式 | 用户，而且是很久以后 |
 * | 公式没生效 | 用户看到一堆 `$x^2$` 源码 | 用户，会以为是模型写错了 |
 *
 * ⭐ 所以每条**正向**用例都配一条**反向**用例：只验「能渲染」会漏掉
 * 「什么都能渲染」这个更糟的失效（变异验证：把行内规则换成贪婪匹配，
 * 反向用例必须红）。
 */

/** `data-math="…"` 出现的次数 —— 一个公式一次。 */
function mathCount(html: string): number {
  return (html.match(new RegExp(`${MATH_MARK}="`, "g")) ?? []).length;
}

describe("块级 $$…$$", () => {
  it("单行能吃", () => {
    const html = renderBubbleMarkdown("$$E=mc^2$$");
    expect(html).toContain('class="md-math-block"');
    expect(html).toContain(`${MATH_MARK}="block"`);
    // 真的跑过 katex（不是原样输出）—— 这两条是「渲染发生了」的最小证据
    expect(html).toContain('class="katex"');
    expect(html).not.toContain("$$E=mc^2$$");
  });

  it("跨行能吃，且首尾换行不算进 TeX", () => {
    const html = renderBubbleMarkdown("$$\n\\int_0^1 x^2 dx\n$$");
    expect(html).toContain(`${MATH_MARK}="block"`);
    expect(html).toContain('class="katex-display"');
  });

  it("后面跟文字：公式吃掉自己那几个字节，剩下的还能解析", () => {
    // tokenizer 只消费 `$$a$$`，`尾巴` 交还 lexer —— 这条是那次实测的直接断言
    // （旧的正则要求 `$$` 后是行尾，结果掉到 inline 层变成 `$<a>$`）
    const html = renderBubbleMarkdown("$$a$$ 尾巴");
    expect(html).toContain(`${MATH_MARK}="block"`);
    expect(html).toContain("尾巴");
    expect(mathCount(html)).toBe(1);
  });

  it("两个块级公式相邻，各算各的", () => {
    expect(mathCount(renderBubbleMarkdown("$$a$$\n\n$$b$$"))).toBe(2);
  });

  it("未闭合**不认** —— 原文还在，不许吞内容", () => {
    const html = renderBubbleMarkdown("$$\n未闭合的公式");
    expect(mathCount(html)).toBe(0);
    expect(html).toContain("$$");
    expect(html).toContain("未闭合的公式");
  });

  it("空公式 `$$$$` 不认（认了就是一个空盒子）", () => {
    expect(mathCount(renderBubbleMarkdown("$$$$"))).toBe(0);
  });
});

describe("行内 $…$", () => {
  it("基本能吃", () => {
    const html = renderBubbleMarkdown("设 $a_1+b_2$ 为正");
    expect(html).toContain(`${MATH_MARK}="inline"`);
    expect(html).toContain('class="katex"');
    expect(html).not.toContain("$a_1+b_2$");
  });

  it("公式里的 `*` / `_` 不被当成强调吃掉", () => {
    // 这是没接 katex 时的真实症状：`$a*b*c$` → `$a<em>b</em>c$`
    const html = renderBubbleMarkdown("$a*b*c$");
    expect(html).toContain(`${MATH_MARK}="inline"`);
    expect(html).not.toContain("<em>");
  });

  it("中文标点可以直接跟在闭定界符后面", () => {
    // 否定④只挡 ASCII 字母，中文标点/汉字都通
    expect(mathCount(renderBubbleMarkdown("得出 $x$，所以"))).toBe(1);
  });

  it("两个公式在同一段里各算各的", () => {
    expect(mathCount(renderBubbleMarkdown("$a$ 和 $b$"))).toBe(2);
  });

  it("粗体 / 列表 / 表格里的公式照样能进（inline tokenizer 会递归）", () => {
    expect(mathCount(renderBubbleMarkdown("**粗体 $a$ 里**"))).toBe(1);
    expect(mathCount(renderBubbleMarkdown("- 列表里 $x^2$"))).toBe(1);
    expect(mathCount(renderBubbleMarkdown("| $a$ |\n|---|\n| 1 |"))).toBe(1);
  });
});

/**
 * ⭐ 反向：**什么不该被认成公式**。
 *
 * 这一组是全文件最重要的 —— 正向用例全绿只证明「能渲染」，
 * 换成正则 `/\$([^$]+)\$/`（贪婪）正向用例**照样全绿**，
 * 而下面这些会全红。
 */
describe("不该被认成公式的（误认的代价不对称：用户看不见自己的字被改了）", () => {
  const shouldStayText: [string, string][] = [
    ["单价 $50，总价 $500，省了", "货币：内容末尾是空格 / 闭定界符后是数字"],
    ["卖 $5 一 $10", "货币：内容末尾空格"],
    ["$HOME$PATH", "shell 变量连写：闭定界符后是字母（否定④）"],
    ["$ a $", "开 / 闭定界符后是空格"],
    ["\\$a\\$", "转义过的美元符号不该当定界符"],
  ];

  for (const [src, why] of shouldStayText) {
    it(`${JSON.stringify(src)} —— ${why}`, () => {
      const html = renderBubbleMarkdown(src);
      expect(mathCount(html)).toBe(0);
      // 内容一个字都不能少（#437 那条判据）
      expect(html).toContain(src.replace(/\\\$/g, "$"));
    });
  }

  it("代码块里的 `$$` 是代码，不是公式", () => {
    const html = renderBubbleMarkdown("```\n$$E=mc^2$$\n```");
    expect(mathCount(html)).toBe(0);
    expect(html).toContain("$$E=mc^2$$");
  });

  it("行内代码里的 `$` 是代码，不是公式", () => {
    const html = renderBubbleMarkdown("写成 `$a$` 就行");
    expect(mathCount(html)).toBe(0);
    expect(html).toContain("$a$");
  });

  it("链接的 href 里的 `$` 不动", () => {
    const html = renderBubbleMarkdown("[链接](http://x/$y$) 文本");
    expect(mathCount(html)).toBe(0);
    expect(html).toContain("http://x/$y$");
  });
});

describe("降级：一个坏公式不能干掉整条消息", () => {
  /**
   * ⚠️ 判据用 **`var(--danger)`**（= 我们传的 `errorColor`），不用 `katex-error`。
   *
   * 实测（2026-12-03）：`throwOnError: false` 下 katex 有**两种**降级形状 ——
   *
   * | 输入 | 产物 |
   * |---|---|
   * | 括号 / 环境不匹配（`ParseError`）| `<span class="katex-error" title="…">原文</span>` |
   * | **未知命令**（`\badcmd`）| `<mstyle mathcolor="var(--danger)">` + 红字原文，**没有 `katex-error` 这个 class** |
   *
   * 第二行是这里第一次写测试时栽的：断言 `toContain("katex-error")` 直接红了。
   * ⇒ 钉住的是「**红了 + 原文还在**」这两个**行为**，不是某一种 class 写法 ——
   * 后者是 katex 的内部实现细节，版本一升就可能换。
   */
  it("TeX 语法错 → 红字，原文还在", () => {
    const html = renderBubbleMarkdown("$\\badcmd$");
    expect(html).toContain("var(--danger)");
    // ⚠️ 判据是「原文没丢」—— 不许静默吞掉（同 #437）
    expect(html).toContain("badcmd");
  });

  it("坏公式旁边的好公式照常渲染", () => {
    const html = renderBubbleMarkdown("$\\badcmd$ 和 $a^2$");
    expect(html).toContain("var(--danger)");
    expect(mathCount(html)).toBe(2);
  });

  it("一段有公式、一段有坏公式，前后正文都在", () => {
    const html = renderBubbleMarkdown("前面 $\\badcmd$ 后面");
    expect(html).toContain("前面");
    expect(html).toContain("后面");
  });
});

/**
 * 安全边界。这一版**只靠 katex 的 `trust: false`** —— 见 `math.ts` 文件头。
 * 哪天有人为了「让 `\color` 能用」把它翻成 true，这两条必须红。
 */
describe("trust: false 的边界", () => {
  it("`\\href{javascript:…}` 不生成可点链接", () => {
    const html = renderBubbleMarkdown("$\\href{javascript:alert(1)}{x}$");
    expect(html).not.toContain('href="javascript');
    // 不生效，但要退化成看得见的红字原文，不能静默消失
    expect(html.toLowerCase()).toContain("href");
  });

  it("`\\htmlClass` / `\\htmlStyle` 不生效", () => {
    // ⚠️ 不能断言「输出里没有 evil」：katex 会把**整段原文**存进 MathML 的
    //    `<annotation encoding="application/x-tex">` 里（供复制/无障碍用），
    //    所以 `evil` 必然出现。判据只能是「它没变成**属性值**」。
    const html = renderBubbleMarkdown("$\\htmlClass{evil}{x}$");
    expect(html).not.toContain('class="evil"');
    expect(html).not.toContain("style=\"color:evil");
  });
});
