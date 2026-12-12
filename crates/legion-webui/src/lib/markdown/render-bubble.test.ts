import { describe, expect, it } from "vitest";
import { ASK_CHOICE_PREFIX, renderBubbleMarkdown } from "./render-bubble";

/**
 * ⚠️ `<pre>` 自 2026-12-02（#1326 ③）起**会带 `data-lang`** ——
 * 语言标签靠 `pre[data-lang]::before` 画出来。
 *
 * 所以判据不能写成字面量 `toContain("<pre>")`：那是**锁住了旧形状**，
 * 一加属性就红，而红代表的不是行为变了、只是标签多了个属性。
 * 断言该关心的是「**有个 pre 元素**」，不是「它是怎么写的」。
 */
const PRE_TAG = /<pre(?:\s[^>]*)?>/;
const PRE_TAG_G = /<pre(?:\s[^>]*)?>/g;

/**
 * 代码块高亮 —— 这里守三件事，都是**坏过或差点坏**的：
 *
 * ① 认识的语言真的高亮（不是「有 class 就算」，要看有没有 hljs span）
 * ② 不认识的语言 / 裸块 **降级不崩**（内容一个字都不能少）
 * ③ 高亮失败**不能让代码块消失**（那是丢用户内容）
 */
/**
 * ⭐ 选项前缀在用户气泡里必须只是**文本**。
 *
 * ## 为什么值得测
 *
 * `[选择] 让我看 #72` 长得像 markdown 链接的开头。它现在是文本，靠的是
 * CommonMark 一条规则：`]` 和 `(` 之间**有空白就不算链接**。
 *
 * 所以前缀末尾那个空格**不是排版好看，是安全阀**：
 * 去掉它、又碰上以 `(` 开头的选项文案，就会凭空多一个可点链接。
 *
 * ⚠️ 这类变化在肉眼下完全正常 —— 多出来的 `[选择]` 变成蓝色字，
 * 没人会立刻觉得「这是 bug」。所以钉成断言。
 */
describe("选项前缀在用户气泡里是文本，不是链接", () => {
  /**
   * ⚠️ 这里**必须用 `ASK_CHOICE_PREFIX` 拼**，不能手写 `"[选择] "`。
   *
   * 第一版就是手写的 —— 把常量改成空串后，这几条**全绿**：
   * 它们测的是「那个字面量在 markdown 里是什么」，不是「我们实际发的是什么」。
   * 测试和实现脱钩，就是一种假绿。
   */
  it("被选中的选项消息原样显示", () => {
    const html = renderBubbleMarkdown(ASK_CHOICE_PREFIX + "让我看 #72");
    expect(html).toContain(ASK_CHOICE_PREFIX.trim());
    expect(html).not.toContain("<a ");
  });

  /**
   * ⭐ 这条是上一条能成立的**直接理由**。
   *
   * CommonMark：`]` 和 `(` 之间**有空白就不算链接**。
   * 所以前缀末尾那个空格不是排版，是安全阀 —— 去掉它，下文那个负向就会成真。
   */
  it("⭐ 前缀必须以空白结尾", () => {
    expect(ASK_CHOICE_PREFIX).toMatch(/\s$/);
  });

  it("⭐ 文案以 ( 开头也不会拼成链接（靠前缀末尾那个空格）", () => {
    const html = renderBubbleMarkdown(ASK_CHOICE_PREFIX + "(a|b) 二选一");
    expect(html).toContain("(a|b)");
    expect(html).not.toContain("<a ");
  });

  /**
   * 反向验证：证明上面那条的「没有 <a>」**不是本来就不会有**。
   *
   * 去掉前缀末尾的空格 ⇒ 真的变成一个 `<a>`。
   */
  it("负向：去掉末尾空格，真的会拼出链接", () => {
    const html = renderBubbleMarkdown(ASK_CHOICE_PREFIX.trimEnd() + "(/etc/passwd)");
    expect(html).toContain("<a ");
  });
});

describe("代码块语法高亮", () => {
  it("typescript 块会产出 hljs span（真高亮，不只是加 class）", () => {
    const html = renderBubbleMarkdown("```typescript\nconst a = 1;\n```");
    // ⚠️ 只断言 class 是不够的 —— 我第一次就是「有 class 但内容是纯文本」，
    //    测试全绿但界面没颜色。所以必须断言**有 span**。
    expect(html).toContain('class="hljs language-typescript"');
    expect(html).toMatch(/<span class="hljs-/);
    // 关键字被单独包出来
    expect(html).toContain("hljs-keyword");
  });

  it("⭐ 别名也要认识（```ts 不等于丢失高亮）", () => {
    const html = renderBubbleMarkdown("```ts\nconst a = 1;\n```");
    // `ts` 归一到 `typescript`：class 写 typescript，且真的有 span
    expect(html).toContain("language-typescript");
    expect(html).toMatch(/<span class="hljs-/);
  });

  it("不认识的语言：降级成纯文本，内容不丢", () => {
    const html = renderBubbleMarkdown("```brainfuck\n+++[>+<-]\n```");
    // 内容必须在
    expect(html).toContain("+++[&gt;+&lt;-]");
    // 不该崩、不该空
    expect(html).toMatch(PRE_TAG);
    // 语言 class 保留（用户还能看见它声明的是什么语言）
    expect(html).toContain("language-brainfuck");
    // 降级路径也要有语言标签（#1326 ③）—— 标签跟高亮是两件事，
    // 三条 return 都得带上，漏一条就是「某些语言的块没标签」。
    expect(html).toContain('data-lang="brainfuck"');
  });

  it("裸代码块（没写语言）：输出纯文本，不崩", () => {
    const html = renderBubbleMarkdown("```\nhello\n```");
    expect(html).toContain("hello");
    expect(html).toMatch(PRE_TAG);
    /**
     * ⭐ 反向断言：**裸块不许冒充某种语言**。
     * 没写语言的块如果也冒出个 `data-lang`（比如写个空串或 `text`），
     * 用户会看到一个毫无意义的小标签，而那个标签是平台编的。
     */
    expect(html).not.toContain("data-lang");
  });

  it("⭐ 半截代码（语法不完整）不能崩 —— agent 输出经常不完整", () => {
    // 少一个右括号 + 少一个字符串引号
    const html = renderBubbleMarkdown('```rust\nfn main() {\n  let s = "unterminated\n```');
    expect(html).toMatch(PRE_TAG);
    // ⚠️ 别断言 `toContain("fn main")` —— 高亮会把它们拆进两个 span
    //    （`<span>fn</span> <span>main</span>`），连续字符串当然匹配不到。
    //    这是**测试写错了**，不是代码错了 —— 第一次就栽在这。
    expect(html).toContain("main"); // 内容还在
    expect(html).toContain("unterminated"); // 半截的字符串也在
    expect(html).toContain("hljs-keyword"); // 且**真的高亮成功了**（比预期好）
  });

  it("代码里的 HTML 必须被转义（{@html} 的安全底线）", () => {
    const html = renderBubbleMarkdown('```\n<img src=x onerror="alert(1)">\n```');
    // 裸块走降级路径 ⇒ 必须自己转义
    expect(html).not.toContain("<img");
    expect(html).toContain("&lt;img");
  });

  it("认识的语言里出现 HTML 也要转义（hljs 自己会转）", () => {
    const html = renderBubbleMarkdown('```html\n<script>alert(1)</script>\n```');
    expect(html).not.toContain("<script>");
  });

  it("内联 code 不该被当成代码块（不产生 pre）", () => {
    const html = renderBubbleMarkdown("这里有 `inline` 代码");
    expect(html).toContain("<code>");
    expect(html).not.toMatch(PRE_TAG);
  });

  /**
   * ⭐⭐ 这条钉住一个**真实发生过的缺陷**（2026-10-26 慢通道截图发现）。
   *
   * 症状：HTML 代码块**整块看起来没高亮**（`<div class="x">` 全是正文色）。
   * 根因：hljs 的 xml 语言产出 `hljs-tag` / `hljs-name`，
   *      而 bubble.css 里**没有这两个 class 的规则** ⇒ 继承正文色。
   *
   * ⚠️ 为什么之前测不出来：我只测了 typescript（它用的是 keyword/title/params），
   *    没测 HTML —— **测一种语言 ≠ 测高亮机制**。
   *
   * ⚠️ 教训：补 hljs class 不能**凭记忆**列举，
   *    要把各语言真正产出的 class 收集起来对差集。
   */
  it("⭐⭐ HTML 块要真的高亮（产出 tag/name span，不是纯正文色）", () => {
    const html = renderBubbleMarkdown('```html\n<div class="c">文本</div>\n```');
    // 有 span（真进了高亮路径）
    expect(html).toMatch(/<span class="hljs-/);
    // ⭐ 关键：必须是 tag 或 name —— 这两个是 xml 语言的结构类
    //    （bubble.css 里给它们配了 --hl-kw；漏了就是「看起来没高亮」）
    expect(html).toMatch(/hljs-(tag|name)/);
  });

  /**
   * ⭐⭐ 这条钉住上面那个缺陷的**渲染层**：HTML 必须产出 tag/name span。
   *
   * ⚠️ 它守不住「CSS 有没有给 tag/name 配颜色」—— 那是**样式层**，
   *    vitest 不算样式，而且 vitest 会把 CSS 文件 stub 成空字符串
   *    （实测 `?raw` / `import.meta.glob` 都拿到长度 0）。
   *
   *    样式层的守护放在 `scripts/check-hljs-coverage.mjs`（那脚本用 node，
   *    能读文件，而且职责就跟 token 闸门同类）。
   *
   * ⚠️ 教训：**测一种语言 ≠ 测高亮机制**。
   *    我原来只测 typescript（它用 keyword/title/params），
   *    没测 HTML（它用 tag/name）⇒ 漏配了 CSS 也全绿。
   */
  it("⭐⭐ 每种语言都要真的产出 hljs span（凭记忆列举不够）", () => {
    const cases = [
      ["html", '<div class="c">x</div>'],
      ["xml", "<a><b/></a>"],
      ["python", "def f(): pass"],
      ["rust", "fn main() {}"],
      ["bash", "echo hi"],
      ["json", '{"a":1}'],
      ["css", ".a{color:red}"],
      ["yaml", "a: 1"],
      ["sql", "SELECT 1"],
      ["go", "func main() {}"],
      ["java", "class A {}"],
      ["kotlin", "fun main() {}"],
      ["swift", "let x = 1"],
      ["markdown", "# H"],
      ["diff", "+a\n-b"],
      ["ini", "[s]\nk=1"],
    ] as const;
    for (const [lang, code] of cases) {
      const html = renderBubbleMarkdown("```" + lang + "\n" + code + "\n```");
      expect(html, `${lang} 没产出任何 hljs span`).toMatch(/<span class="hljs-/);
    }
  });

  /**
   * ⭐ HTML 特殊：必须是 `tag` 或 `name` —— 这两个是 xml 语言的结构类。
   * 漏了就是「整块看起来没高亮」（真的发生过）。
   */
  it("⭐⭐ HTML 块的 span 必须是 tag/name（不是别的）", () => {
    const html = renderBubbleMarkdown('```html\n<div class="c">文本</div>\n```');
    expect(html).toMatch(/hljs-(tag|name)/);
  });
});

/**
 * 闸 1 的两条不变量（issue #437）——
 *
 * ⭐ **A1 内容不丢**：任何被 marked 判成 html token 的文本，必须原样可见。
 * ⭐ **A2 安全不降级**：`<script>` / `<img onerror>` 不进 DOM（只能以 `&lt;` 出现）。
 *
 * ⚠️ 这两条看着矛盾，其实不矛盾：**转义**同时满足两者。
 *    旧写法 `html: () => ""` 只满足 A2，把 A1 整个牺牲掉了 —— 而且是**静默**的。
 *
 * ⚠️ **为什么必须两侧都测**：症状看起来随机，真判据是「标签名是不是纯 ASCII
 *    字母数字连字符」（marked 的 inline HTML 规则）。只测 `<xxx>` 那一侧，
 *    测不出「本来就没被当 tag」的那一侧有没有被误伤。
 *
 * ⚠️ **这两组用例在旧写法下必红** —— 11 条老用例全绿、bug 活着的教训：
 *    闸门没覆盖到的地方，绿也没意义。
 */
describe("HTML 转义 —— 内容不丢，安全不降级（issue #437）", () => {
  /** issue 里那张对照表 —— 逐条都是实测过的真实输入，不是编的 */
  const mustSurvive = [
    ["看这个 <xxx> 标签", "看这个 &lt;xxx&gt; 标签"],
    ["泛型 <T>", "泛型 &lt;T&gt;"],
    ["<div>真的html</div>", "&lt;div&gt;真的html&lt;/div&gt;"],
    ["<script>alert(1)</script>", "&lt;script&gt;alert(1)&lt;/script&gt;"],
    ["<foo-bar>", "&lt;foo-bar&gt;"],
    // 下面两条**本来就不会被当 tag** —— 它们守的是「转义有没有误伤普通内容」
    ["参数是 <agent_id>", "参数是 &lt;agent_id&gt;"],
    ["a < b", "a &lt; b"],
  ] as const;

  it.each(mustSurvive)("A1 内容不丢：%s", (input, expected) => {
    expect(renderBubbleMarkdown(input)).toContain(expected);
  });

  /**
   * ⭐ **负向验证**：这是这次改动的安全底线，必须有人复核。
   *
   * 断言的是「输出里不存在真正的危险标签」，不是「输出里没有 payload 字样」——
   * 转义后 payload 当然还在（那正是 A1），但它只能是文本。
   */
  it("A2 安全不降级：危险标签进不了 DOM", () => {
    const payloads = [
      "<script>alert(1)</script>",
      '<img src=x onerror="alert(1)">',
      '<svg onload="alert(1)"></svg>',
      '<iframe src="javascript:alert(1)"></iframe>',
      '<object data="x"></object>',
    ];
    for (const payload of payloads) {
      const html = renderBubbleMarkdown(payload);
      expect(html, `${payload} 产出了活标签`).not.toMatch(
        /<(script|img|svg|iframe|object|embed)\b/i,
      );
      // 内容还在（以转义形式）—— 只满足「不输出」而不满足「不丢」是不合格的
      expect(html).toContain("&lt;");
    }
  });

  /**
   * 块级 html token 必须自己包 `<p>`。
   *
   * 不包的话是**裸串**进 `{@html}` —— 多块会粘成一行（实测
   * `<div>a</div>\n<div>b</div>` 是**一个** block token，内含换行，
   * 而 HTML 把换行塌成空格）。
   */
  it("块级 html 包在 <p> 里（不传裸串）", () => {
    expect(renderBubbleMarkdown("<T>").trim()).toBe("<p>&lt;T&gt;</p>");
  });

  /**
   * 句中（inline）的 html token **不能**额外包 `<p>` ——
   * 那会把一句话切断成两段。
   */
  it("句中的 html token 不额外包 <p>", () => {
    const html = renderBubbleMarkdown("看这个 <xxx> 标签");
    expect(html).not.toContain("<p>&lt;xxx&gt;</p>");
    expect(html).toContain("看这个 &lt;xxx&gt; 标签");
  });

  /**
   * **A4 代码块不受影响** —— 代码块走的是另一个 renderer（`code`），
   * 但两者都在「不丢内容」这条线上，顺手守一道。
   *
   * ⚠️ 别把这条写成「代码块里有 `&lt;` 就算过」—— 那测不出高亮是否还活着，
   *    必须断言真有 `hljs-` span（老用例守的就是这个，这里只补内容侧）。
   */
  it("A4 代码块里的 HTML 内容一个字不少", () => {
    const html = renderBubbleMarkdown('```html\n<div class="c">文本</div>\n```');
    expect(html).toContain("&lt;");
    expect(html).toContain("文本");
  });

  /**
   * **转义不能误伤普通 markdown** —— 这是最容易被我忽略的一面：
   * 光想着「HTML 要显示」，可能顺手把 `**粗体**` 也转义了。
   */
  it("普通 markdown 不受影响（不该出现转义字符）", () => {
    const html = renderBubbleMarkdown("**粗** 和 *斜* 和 `code`");
    expect(html).toContain("<strong>粗</strong>");
    expect(html).toContain("<em>斜</em>");
    expect(html).not.toContain("&lt;");
  });
});

/**
 * 图解围栏（```` ```mermaid ````）
 *
 * 这里守四件事，都是**会静默失效**的那种：
 *
 * ① 认出 mermaid ⇒ 输出占位（不是代码块）
 * ② 不认识的围栏**仍是代码块**（别把普通代码当图渲染）
 * ③ 源码能**原样取回**（中文 / 引号 / 换行 / 反引号都不许丢）
 * ④ 精确匹配 —— `not-mermaid` 不该被当成 mermaid
 *
 * ⚠️ 这里**不测渲染出来的图**（那要真 DOM + 真 mermaid，属于快通道/人肉的活）。
 *    这层只守「同步部分对不对」—— 占位的形状是跟 `mermaid-figure.ts` 的契约。
 */
describe("mermaid 图解围栏", () => {
  /** 从占位里把源码还原回来（跟 `attachMermaidFigures` 里同一个解码方式） */
  const readSrc = (html: string): string => {
    const m = /data-src="([^"]*)"/.exec(html);
    return m ? decodeURIComponent(m[1]) : "";
  };

  it("```mermaid 输出图解占位，不是代码块", () => {
    const html = renderBubbleMarkdown('```mermaid\nflowchart LR\n  A --> B\n```');
    expect(html).toContain("data-mermaid");
    // ⚠️ 关键：不能落进代码块 —— 那会让用户看到一堆源码而不是图
    expect(html).not.toMatch(PRE_TAG);
    expect(html).not.toContain("language-mermaid");
  });

  it("⭐ 源码能原样取回（中文 / 引号 / 换行）", () => {
    const src = 'xychart-beta\n    title "本周提交量"\n    x-axis ["周一", "周二"]\n    bar [12, 18]';
    const html = renderBubbleMarkdown("```mermaid\n" + src + "\n```");
    /**
     * ⚠️ 判据不是「包含某个子串」，而是**取回来一字不差**。
     * 我第一次只想断言 contains("周一") —— 那测不出换行被吃掉、引号被转义。
     */
    expect(readSrc(html).trim()).toBe(src);
  });

  it("⭐ 反引号 / HTML 尖括号也能安全往返（编码不能炸）", () => {
    const src = "flowchart LR\n  A[`code`] --> B[<div>]";
    const html = renderBubbleMarkdown("```mermaid\n" + src + "\n```");
    const back = readSrc(html).trim();
    expect(back).toBe(src);
    // ⚠️ 属性值里绝不能出现裸的 `"` 或 `<` —— 那会截断属性 / 破坏 DOM
    const rawAttr = /data-src="([^"]*)"/.exec(html)?.[1] ?? "";
    expect(rawAttr).not.toContain("<");
    expect(rawAttr).not.toContain('"');
  });

  it("不认识的围栏仍然是代码块（别把普通代码当图）", () => {
    const html = renderBubbleMarkdown("```rust\nfn main() {}\n```");
    expect(html).toMatch(PRE_TAG);
    expect(html).not.toContain("data-mermaid");
  });

  it("⭐ 精确匹配 —— `not-mermaid` 不算 mermaid", () => {
    /**
     * 这条守的是 `isMermaidLang` 用 `===` 而不是 `includes`。
     * 写成 `includes("mermaid")` 的话，这段本该是**代码**的内容
     * 会被当成 mermaid 去渲染，然后报一个看不懂的词法错误。
     */
    const html = renderBubbleMarkdown("```not-mermaid\nsome text\n```");
    expect(html).not.toContain("data-mermaid");
    expect(html).toMatch(PRE_TAG);
  });

  it("大小写不敏感（```Mermaid 也该认）", () => {
    const html = renderBubbleMarkdown("```Mermaid\nflowchart LR\n  A --> B\n```");
    expect(html).toContain("data-mermaid");
  });
});

/**
 * 代码块右上角的复制按钮（2026-11-30）
 *
 * ⚠️ 这里**只能验结构** —— 全仓只有 node 环境测试（没装 jsdom，见 `link-click.test.ts` 头部），
 *    「点一下到底把什么塞进剪贴板」在 `code-probe.html` 真机验：
 *    `__probeCopyCheck()` 会逐个点按钮、把剪贴板**读回来**跟 `code.textContent` 比。
 *
 * ⇐ 但结构本身有一条会真红的不变量：**每一个 `<pre>` 都必须被 `.md-code` 包着、各带一个按钮**。
 *    高亮路径 / 降级路径 / 流式路径是三条 return —— 漏一条就有代码块没按钮。
 *    那类 bug 的症状是「大多数块能复制，唯独某种语言的不能」，不说原因很难查。
 */
describe("代码块的复制按钮（结构）", () => {
  const count = (html: string, re: RegExp) => (html.match(re) ?? []).length;

  it("⭐ 每一个 pre 都被 .md-code 包着，且各带一个按钮（三条 return 都要覆盖）", () => {
    const md = [
      "```rust",
      "fn main() {}",
      "```",
      "",
      "```",
      "没有语言标签的裸块",
      "```",
      "",
      "```brainfuck",
      "+++",
      "```",
    ].join("\n");
    const html = renderBubbleMarkdown(md);
    /** 高亮（rust） / 裸块 / 不认识的语言 —— 三条路各一块 */
    const pres = count(html, PRE_TAG_G);
    expect(pres).toBe(3);
    expect(count(html, /<div class="md-code">/g)).toBe(pres);
    expect(count(html, /data-code-copy/g)).toBe(pres);
    /**
     * ⭐ 三条路径都要带语言标签（#1326 ③）—— 但**裸块不带**。
     * 所以这里是 2 而不是 3：高亮（rust）+ 不认识（brainfuck）有，裸块没有。
     * 写死 3 的话，将来有人“顺手”给裸块补个 `text` 标签也不会被拦。
     */
    expect(count(html, /data-lang=/g)).toBe(2);
  });

  it("⭐ 按钮在 pre **外面** —— 塞进滚动容器就会跟着横向滚走", () => {
    const html = renderBubbleMarkdown("```rust\nfn main() {}\n```");
    // `.md-code` 里除了按钮和 pre 没有别的元素（图标 svg 不是 div）
    const wrap = /<div class="md-code">([\s\S]*?)<\/div>/.exec(html)?.[1] ?? "";
    expect(wrap).toContain("data-code-copy");
    expect(wrap).toMatch(PRE_TAG);
    /** 顺序判据：按钮在前 = 兄弟关系；若将来有人把它挪进 pre，这里会红 */
    const preAt = wrap.search(PRE_TAG);
    expect(preAt).toBeGreaterThan(-1);
    expect(wrap.indexOf("data-code-copy")).toBeLessThan(preAt);
  });

  it("流式（不做高亮）也有按钮 —— 按钮跟高亮是两件事", () => {
    const html = renderBubbleMarkdown("```rust\nfn main() {}\n```", { withHighlight: false });
    expect(html).toContain('class="md-code"');
    expect(html).toContain("data-code-copy");
  });

  it("mermaid 块不出复制按钮（那是图，不是代码）", () => {
    const html = renderBubbleMarkdown("```mermaid\nflowchart LR\n  A --> B\n```");
    expect(html).not.toContain("data-code-copy");
  });
});

/**
 * Windows 盘符 vs URL scheme（issue #530）
 *
 * ⭐ 这是**安全边界**的一次放宽，所以每条放宽都配了一条负向验证。
 * 判据：`[a-zA-Z]:` **后面必须跟分隔符**才认盘符 —— 别把 `C:weird` 放进来。
 */
describe("Windows 盘符不被当成 scheme（#530）", () => {
  const winImg = "![图](C:\\Users\\kalul\\AppData\\Local\\Temp\\legion-paste-abc.png)";
  const winImgFwd = "![图](C:/Users/kalul/AppData/Local/Temp/legion-paste-abc.png)";

  it("⭐ A1 反斜杠盘符：图片真的出 <img>，不是只剩文件名", () => {
    const html = renderBubbleMarkdown(winImg);
    // ⚠️ 别只断言包含路径 —— 真正的回归是「图被换成 alt 文本」
    expect(html).toContain("<img");
    expect(html).toMatch(/src="[^"]*legion-paste-abc\.png"/);
  });

  it("A1 正斜杠盘符也一样（用户/agent 两种写法都有）", () => {
    const html = renderBubbleMarkdown(winImgFwd);
    expect(html).toContain("<img");
    expect(html).toMatch(/src="[^"]*legion-paste-abc\.png"/);
  });

  it("A2 回归：macOS 绝对路径照旧出图（别修 Windows 坏了 Mac）", () => {
    const html = renderBubbleMarkdown("![图](/var/folders/xy/T/legion-paste-abc.png)");
    expect(html).toContain("<img");
    expect(html).toMatch(/src="[^"]*legion-paste-abc\.png"/);
  });

  it("A3 回归：我们自己产出的 data:image/png 仍然出图", () => {
    const dataUrl = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg==";
    const html = renderBubbleMarkdown(`![图](${dataUrl})`);
    expect(html).toContain("<img");
    expect(html).toContain("data:image/png");
  });

  it("⭐ A4 负向：危险协议仍然被抹掉（安全边界没被冲垮）", () => {
    // data:text/html 是 XSS 载体；data:image/svg+xml 有脚本能力
    for (const bad of ["data:text/html,<script>alert(1)</script>", "data:image/svg+xml,<svg onload=alert(1)>"]) {
      const html = renderBubbleMarkdown(`![图](${bad})`);
      expect(html).not.toContain("<img");
    }
    const js = renderBubbleMarkdown("![图](javascript:alert(1))");
    expect(js).not.toContain("<img");
  });

  it("⭐ A4 负向：`C:weird` 不是盘符 —— 单字母冒号没分隔符，照旧拒掉", () => {
    // 判据是 `[a-zA-Z]:[\\/]`，不是 `[a-zA-Z]:`
    const html = renderBubbleMarkdown("![图](C:weird)");
    expect(html).not.toContain("<img");
  });

  it("⭐ A5 文字链接指向 Windows 路径：是链接，不是纯文本", () => {
    const html = renderBubbleMarkdown("[看这个](C:\\Users\\kalul\\a.md)");
    expect(html).toContain("<a ");
    expect(html).toMatch(/href="[^"]*a\.md"/);
    expect(html).toContain("看这个");
  });

  it("A5 负向：`[x](javascript:alert(1))` 仍然不出 href", () => {
    const html = renderBubbleMarkdown("[点我](javascript:alert(1))");
    expect(html).not.toMatch(/href="javascript/i);
    expect(html).toContain("点我");
  });
});

/**
 * ⭐ **链接 / 选项的渲染**（#157、#910 发现 3）
 *
 * ⚠️ 这一段原来**嵌在「Windows 盘符」那个 describe 里**（2026-11-23 顺手摆正）——
 * 跑出来的用例名会显示成 `Windows 盘符不被当成 scheme（#530） > legion://ask …`，
 * 读起来像在测盘符。**内容一个字没改**，只是把父子关系摆正。
 */
describe("链接 / 选项的渲染（#157）", () => {

  /**
   * ⭐ **重写 `renderer.link` 不得弄丢 `title`**（#157）。
   *
   * ## 为什么要专门守这条
   *
   * #157 给 `renderer` 加了个 `link` 分支（渲染 `legion://ask` 选项）。
   * **重写 `link` 等于接管全部链接** —— 包括 `title` 这种“不常用”的属性。
   *
   * 实测过：marked 默认会输出 `title="…"`，而我的第一版实现把它丢了。
   * ⚠️ **现有 37 条测试一条都没红** —— 因为从来没人给 title 写过断言。
   * 这就是【全量测试绿 ≠ 没弄坏东西】的典型现场。
   */
  it("⭐ `[]()` 的 title 属性不能丢（重写 link 的回归护栏）", () => {
    const html = renderBubbleMarkdown('[点我](https://a.com "这是提示")');
    expect(html).toContain('title="这是提示"');
    expect(html).toMatch(/href="https:\/\/a\.com"/);

    // 负向：没写 title 就不该凭空出个 title=""
    const noTitle = renderBubbleMarkdown("[点我](https://a.com)");
    expect(noTitle).not.toContain("title=");
  });

  /**
   * ⭐⭐ **`[选项](legion://ask)` 渲染成可点按钮**（#157）。
   *
   * 煊的原话：「这个只是用户快捷消息而已，不要想得太复杂。它的作用就是
   * 节省用户打字，直接点了就构造用户消息帮发了。」
   *
   * ⇒ 零状态、无提交按钮、不做问卷引擎。
   */
  describe("legion://ask —— 选项点一下就发（#157）", () => {
    it("⭐ 渲染成 <button data-ask-choice>，不是 <a>", () => {
      const html = renderBubbleMarkdown("[subagent 命中率](legion://ask)");
      expect(html).toContain("<button");
      expect(html).not.toContain("<a ");
      expect(html).toContain('data-ask-choice="subagent 命中率"');
    });

    /**
     * ⚠️ **这是本 issue 最核心的一条测试**。
     *
     * 提案最初写的是 `legion://choice=1` —— 三条选项 href 完全一样，
     * 点哪一条都发同一句话。文案和 payload 分离，**UI 上完全看不出来**。
     *
     * 所以 `data-ask-choice` 必须存**文案本身**，不能存 index。
     * 这条测试就是钉死那个决定：**文案不同 ⇒ payload 必须不同**。
     */
    it("⭐⭐ 文案不同的选项，payload 必须不同（不能都指向同一个 id）", () => {
      const html = renderBubbleMarkdown(
        [
          "[选项 A](legion://ask)",
          "",
          "[选项 B](legion://ask)",
          "",
          "[选项 C](legion://ask)",
        ].join("\n\n"),
      );
      const got = [...html.matchAll(/data-ask-choice="([^"]*)"/g)].map((m) => m[1]);
      expect(got).toEqual(["选项 A", "选项 B", "选项 C"]);
    });

    it("⚠️ 文案里的引号 / 尖括号不能逃出属性（XSS 底线）", () => {
      const html = renderBubbleMarkdown('[a"><img src=x onerror=alert(1)>](legion://ask)');
      // 不能真的造出一个 <img>
      expect(html).not.toContain("<img");
      // data-ask-choice 里的引号必须是转义过的
      expect(html).toContain("&quot;");
    });

    it("大小写不敏感（agent 可能写 Legion://Ask）", () => {
      const html = renderBubbleMarkdown("[x](Legion://Ask)");
      expect(html).toContain("<button");
    });

    it("空文案退化成纯文本，不出空按钮", () => {
      const html = renderBubbleMarkdown("[](legion://ask)");
      expect(html).not.toContain("<button");
    });

    /**
     * ⚠️ **负向护栏 —— 只放行 `legion://ask` 这一个精确值**。
     *
     * 如果把 `isSafeHref` 写成「scheme 是 legion 就放行」，
     * 将来有人加 `legion://edit` / `legion://delete` 就默认全是“安全”的。
     */
    it("⭐ 负向：`legion://other` 不放行（不给出 href）也不出按钮", () => {
      const html = renderBubbleMarkdown("[x](legion://other)");
      expect(html).not.toContain("<button");
      // href 被清空 ⇒ 一个点不动的 <a>，但**文字还在**（降级不丢内容）
      expect(html).toContain("x");
    });

    /**
     * ⚠️ **最重要的负向护栏**：不能把所有链接都变成按钮。
     *
     * 重写 `renderer.link` 之后，所有 `[]()` 都走这个分支。
     * 退化的第一个可能就是把普通链接也当选项。
     */
    it("⭐⭐ 负向：普通链接（http / 本地路径 / 销点）仍然是 <a>", () => {
      for (const md of [
        "[外链](https://example.com)",
        "[本地](C:/Users/x/a.md)",
        "[销点](#section)",
        "[邮件](mailto:a@b.com)",
      ]) {
        const html = renderBubbleMarkdown(md);
        expect(html, md).toContain("<a ");
        expect(html, md).not.toContain("<button");
      }
    });
  });

  /**
   * ⭐ **文档阅读器那一侧：同一份渲染，但不出按钮**（2026-11-23，#910 发现 3）。
   *
   * 判据：选项按钮的全部意义是「点一下就发一条用户消息」—— 而文档阅读器
   * （外部 viewer 窗口 / 右栏文档 app）里**没有输入框、没有会话**。
   * 所以那里传 `askButtons: false`，退化成纯文字：**内容一个字不少**，
   * 只是不再是个按下去不会响的控件。
   */
  describe("askButtons: false —— 文档界面不要选项按钮", () => {
    it("⭐ 出纯文字，不出 <button>，也不留个点不动的 <a>", () => {
      const html = renderBubbleMarkdown("[看 PR](legion://ask)", { askButtons: false });
      expect(html).not.toContain("<button");
      expect(html).not.toContain("<a ");
      // ⚠️ 文案必须还在（这是「降级」不是「删内容」）
      expect(html).toContain("看 PR");
    });

    it("文案里的尖括号仍然被转义（降级不等于开闸）", () => {
      const html = renderBubbleMarkdown("[<b>x</b>](legion://ask)", { askButtons: false });
      expect(html).not.toContain("<b>");
      expect(html).toContain("&lt;b&gt;");
    });

    /**
     * ⚠️ **这条测的是什么（说准一点）**：上一轮的「文档模式」不能串到下一轮。
     *
     * ## 为什么不是「守住 `finally` 里那行恢复」
     *
     * 实测（2026-11-23 负向注入）：把 `finally { currentAskButtons = prevAsk; }`
     * 那行**删掉**，本文件、整个前端 1966 条**全绿**。
     *
     * 这里其实有**两道保护**，所以单拆任何一道都不会红：
     *
     * | 只拆这一道 | 结果 |
     * |---|---|
     * | 删 `finally { currentAskButtons = prevAsk; }` | 🟢 全绿（实测）|
     * | 入口改成 `if (opts?.askButtons !== undefined) …`（条件赋值）| 🟢 全绿（实测）|
     * | **两道同时拆** | 🔴 本条 + 「默认值仍是 true」那条，2 条红（实测）|
     *
     * 原因：入口是**无条件赋值** ⇒ 上一次的值本来读不到；
     * 而 `finally` 又把值恢复成进入前的样子 ⇒ 从后面也漏不出去。
     *
     * `finally` 那道留着是为了将来 `parse` 变 async 时不用重想（跟 `withHighlight` 一样）。
     *
     * ⚠️ **别把它写成「这条守 finally」** —— 单删 `finally` 它是绿的，
     *    那就是把一个拆了也绿的东西说成守卫（该防的假绿）。
     *
     * ## 它真正能抓住的东西
     *
     * 一种看起来很像优化的改法：
     *
     * `if (opts?.askButtons !== undefined) currentAskButtons = opts.askButtons;`
     *
     * —— 那一下就让「文档模式」真正漏进下一轮聊天，而且只有
     * 「先看文档、再看聊天」这个顺序会出错（刷新后重现不了）。
     */
    it("⚠️ 上一轮的文档模式不许串进下一轮（两道保护，同时拆才红）", () => {
      renderBubbleMarkdown("[文档](legion://ask)", { askButtons: false });
      const html = renderBubbleMarkdown("[聊天](legion://ask)");
      expect(html).toContain("<button");
    });

    it("⚠️ 负向：默认值仍是 true（聊天那边不能跟着变）", () => {
      const html = renderBubbleMarkdown("[默认](legion://ask)", { withHighlight: false });
      expect(html).toContain("<button");
    });
  });
});

/**
 * ⭐ 视频站 URL ⇒ 播放器占位（#719）。
 *
 * 这一组守的是**渲染层**的落点，不是 `parseVideoUrl` 本身（那个在
 * `video-embed.test.ts` 里）。判据：**认出来之后，输出长什么样**。
 */
describe("视频站 URL 渲染成播放器占位（#719）", () => {
  const BILI = "https://www.bilibili.com/video/BV1xx411c7mD";

  it("markdown 链接 ⇒ 出占位", () => {
    const html = renderBubbleMarkdown(`[我的视频](${BILI})`);
    expect(html).toContain("data-video-embed");
    expect(html).toContain("https://www.bilibili.com/video/BV1xx411c7mD");
  });

  /**
   * ⭐ 链接文字必须留在 `<a>` 里 —— 卡片的「**用户文字优先**」全靠它（第二刀）。
   *
   * `buildCard` 读的是 `placeholder.textContent`：有文字就当日标，没有
   * （裸 URL 的 label 就是 URL 本身）才退回站方标题。
   * ⇒ **文字丢了，那个优先级就静默失效** —— 卡片会显示站方标题，看上去
   *    也没什么不对，只是用户给这条起的名字没了。
   */
  it("⭐ markdown 链接的文字要留在 `<a>` 里（卡片标题的第一优先级）", () => {
    const html = renderBubbleMarkdown(`[我给它起的名字](${BILI})`);
    expect(html).toContain(">我给它起的名字</a></span>");
  });

  /**
   * ⚠️ 裸 URL 的 `<a>` 文字**就是 URL 本身** —— 这不是巧合，是
   * `buildCard` 里 `rawLabel !== ref.originalUrl` 那条判断的**前提**。
   *
   * 哪天 marked 改成「裸 URL 只输出 href 不输出文字」，那张判断会变成
   * 「永远拿不到 label」—— 卡片会默默丢失用户文字（如果有的话）。
   */
  it("裸 URL 的 `<a>` 文字就是 URL 本身", () => {
    const html = renderBubbleMarkdown(BILI);
    expect(html).toContain(`>${BILI}</a></span>`);
  });

  /**
   * ⭐ 裸 URL 也得出占位 —— 靠的是 marked 的 GFM autolink 把它变成 link token。
   *
   * ⚠️ 这条是**取证**，不是保险：哪天 marked 升级把 autolink 关了，
   *    「贴一条 b 站链接」这个最常见的用法会静默退化成普通文本。
   */
  it("裸 URL ⇒ 出占位（autolink）", () => {
    const html = renderBubbleMarkdown(`看这个 ${BILI}`);
    expect(html).toContain("data-video-embed");
  });

  /**
   * ⚠️ 代码块里的 URL **不许**被认成视频。
   *
   * 这是我们免费拿到的（代码块走 `code` renderer，不过 `link`），
   * 但它值得钉住 —— agent 讲「怎么贴视频链接」时会把 URL 放进代码块，
   * 那里变成播放器就是明显的错。
   */
  it("代码块里的 URL 不出占位", () => {
    const html = renderBubbleMarkdown("```\n" + BILI + "\n```");
    expect(html).not.toContain("data-video-embed");
  });

  it("行内代码里的 URL 不出占位", () => {
    const html = renderBubbleMarkdown("`" + BILI + "`");
    expect(html).not.toContain("data-video-embed");
  });

  /**
   * ⭐⭐ **非白名单必须一个字都不变**（不回归）。
   *
   * 单子验收第 2 条：「功能关掉 / 非白名单 URL ⇒ 输出逐字等于现在的样子」。
   * 这里选一个跟视频毫无关系的链接，断言它仍然是原来那个 `<a>` 的形状。
   */
  it("普通链接完全不受影响", () => {
    const html = renderBubbleMarkdown("[文档](https://example.com/a/b)");
    expect(html).not.toContain("data-video-embed");
    expect(html).toContain('<a href="https://example.com/a/b">文档</a>');
  });

  /**
   * ⚠️ 占位里必须**留着**可点的原链接（降级形态）。
   *
   * `attachVideoEmbeds()` 没跑的时候（别的渲染器只调本函数、不挂增强），
   * 空壳就是内容消失 —— 比没这个功能更糟。
   * 断言：占位内部有一个指向原站的 `<a>`。改成空壳这条会红。
   */
  it("占位里有降级用的原链接（attach 没跑也不会丢内容）", () => {
    const html = renderBubbleMarkdown(`[我的视频](${BILI})`);
    expect(html).toContain(`<a href="${BILI}"`);
    expect(html).toContain("我的视频");
  });

  it("`legion://ask` 不会被误认成视频", () => {
    const html = renderBubbleMarkdown("[让我看](legion://ask)");
    expect(html).not.toContain("data-video-embed");
    expect(html).toContain("<button");
  });
});

/**
 * 视频**文件**（本地 mp4 / 网络直链）渲染成播放器占位（#962）。
 *
 * ⚠️ 这一组测的是**分派**，不是播放 —— 能不能播要真浏览器 + 真文件
 * （project vitest 环境是 node，没有 jsdom，见 `bubble-css.test.ts` 头部）。
 *
 * 判据：**危险 / 认不出的地址必须落回原来的形态**（文件卡 / 普通链接 / 空），
 * 不能凭空变成一块 `<video>`。
 */
describe("视频文件渲染成播放器占位（#962）", () => {
  const LOCAL = "C:/Users/x/a.mp4";
  const REMOTE = "https://cdn.x/a.mp4";

  it("`![]()` + 本地路径 ⇒ 出占位，且 data-href 是原地址", () => {
    const html = renderBubbleMarkdown(`![片](${LOCAL})`);
    expect(html).toContain("data-video-file");
    expect(html).toContain(`data-href="${LOCAL}"`);
  });

  it("`[]()` + 本地路径 ⇒ 也出占位（agent 交付文件走的就是这条）", () => {
    const html = renderBubbleMarkdown(`[成片](${LOCAL})`);
    expect(html).toContain("data-video-file");
    /**
     * ⚠️ 占位里必须**保留 `<a>`** —— 增强没跑时它就是一条普通链接，
     * 跟改之前一模一样（判据同 embed 那支）。
     */
    expect(html).toContain(`<a href="${LOCAL}"`);
    expect(html).toContain(">成片</a>");
  });

  it("远程直链 ⇒ 出占位", () => {
    const html = renderBubbleMarkdown(`![片](${REMOTE})`);
    expect(html).toContain("data-video-file");
  });

  /**
   * ⭐ 占位里**要有文字**。
   *
   * `attachVideoFiles` 没跑（别的渲染器只调本函数、不挂增强）时，空壳就是
   * **内容消失** —— 比没有这个功能更糟。最差应该是「一段文字 + 文件名」。
   */
  it("⭐ 没写 alt 时占位里是文件名，不是空壳", () => {
    const html = renderBubbleMarkdown(`![](${LOCAL})`);
    expect(html).toContain(">a.mp4</span>");
  });

  it("写了 alt 就用 alt（用户的话优先）", () => {
    const html = renderBubbleMarkdown(`![我的录屏](${LOCAL})`);
    expect(html).toContain(">我的录屏</span>");
  });

  /** ⚠️ 裸 HTML 一律转义、永不变活 DOM —— 视频这条路**不许**开这个口子。 */
  it("⭐ 输出里不许出现 `<video` 标签（活 DOM 只能靠占位 + 增强长出来）", () => {
    for (const md of [`![片](${LOCAL})`, `[成片](${LOCAL})`, `![片](${REMOTE})`]) {
      expect(renderBubbleMarkdown(md)).not.toContain("<video");
    }
  });

  it("负向：`mov` 不认（扩展名像但容器解不了）⇒ 仍走文件卡", () => {
    const html = renderBubbleMarkdown(`![片](C:/Users/x/a.mov)`);
    expect(html).not.toContain("data-video-file");
    expect(html).toContain("data-file-card");
  });

  it("负向：相对路径不认（`<video>` 没有「失效」降级，只会黑框）⇒ 文件卡", () => {
    const html = renderBubbleMarkdown("![片](bench/a.mp4)");
    expect(html).not.toContain("data-video-file");
    expect(html).toContain("data-file-card");
  });

  it("负向：`javascript:` 被闸 2 清成空串，既不出视频也不出文件卡", () => {
    const html = renderBubbleMarkdown("![x](javascript:alert(1))");
    expect(html).not.toContain("data-video-file");
    expect(html).not.toContain("javascript:");
  });

  /**
   * ⚠️ 顺序护栏：视频站链接**不许**被视频文件那一支抢走。
   *
   * 现在两者靠扩展名天然不撞（`bilibili.com/video/BV…` 没有 `.mp4`），
   * 但这条钉的是「谁先判」——哪天有人给视频站加个 `.mp4` 路由，
   * 先判的赢，而先判的必须是**有 host 白名单**的那一支。
   */
  it("⭐ 顺序：bilibili 链接仍走 embed 占位，不是文件占位", () => {
    const html = renderBubbleMarkdown("https://www.bilibili.com/video/BV1xx411c7mD");
    expect(html).toContain("data-video-embed");
    expect(html).not.toContain("data-video-file");
  });

  /**
   * ⚠️ 代码块里的路径也不许被认成视频（同 embed 那条，免费拿到但要钉住）：
   * agent 讲「怎么贴本地视频」时会把路径放进代码块。
   */
  it("代码块里的 mp4 路径不出占位", () => {
    const html = renderBubbleMarkdown("```\n" + LOCAL + "\n```");
    expect(html).not.toContain("data-video-file");
  });
});

/**
 * 音频文件渲染成播放器占位（#1495）。
 *
 * 跟视频那一支**共用同一个占位标记**（`data-video-file`）—— 名字里的 video
 * 是历史（见 `video-file.ts` 文件头）。真正的分派在增强阶段：点击时
 * `parseVideoFileSrc` 再解析一次、读出 `media` 决定建 `<video>` 还是 `<audio>`。
 *
 * ⇒ 这里能验的只有「占位出没出、内容丢没丢」；**验不到「建的是 audio」** ——
 * 那要真 DOM + 真点击，属于真机边界。
 */
describe("音频文件渲染成播放器占位（#1495）", () => {
  const LOCAL = "C:/Users/x/a.mp3";

  it("`![]()` + 本地 mp3 ⇒ 出占位，且 data-href 是原地址", () => {
    const html = renderBubbleMarkdown(`![配音](${LOCAL})`);
    expect(html).toContain("data-video-file");
    expect(html).toContain(`data-href="${LOCAL}"`);
  });

  it("`[]()` + 本地 wav ⇒ 也出占位，且保留 `<a>`", () => {
    const html = renderBubbleMarkdown("[配音](C:/Users/x/a.wav)");
    expect(html).toContain("data-video-file");
    expect(html).toContain('<a href="C:/Users/x/a.wav"');
    expect(html).toContain(">配音</a>");
  });

  it("远程音频直链 ⇒ 出占位", () => {
    expect(renderBubbleMarkdown(`![配音](https://cdn.x/a.mp3)`)).toContain("data-video-file");
  });

  it("⭐ 没写 alt 时占位里是文件名，不是空壳", () => {
    expect(renderBubbleMarkdown(`![](${LOCAL})`)).toContain(">a.mp3</span>");
  });

  /**
   * ⭐ 跟 `<video` 那条同一条铁律：**裸 HTML 不许变活 DOM**。
   * 音频多一个坑 —— `<audio>` 默认**不报错也不显眼**，漏上去没人看得见。
   */
  it("⭐ 输出里不许出现 `<audio` 标签（活 DOM 只能靠占位 + 增强长出来）", () => {
    for (const ext of ["mp3", "wav", "flac", "ogg", "m4a"]) {
      expect(renderBubbleMarkdown(`![配音](C:/x/a.${ext})`), ext).not.toContain("<audio");
    }
  });

  /**
   * ⭐ `.ogg`（音频）和 `.ogv`（视频）只差一个字母 —— 两条都得能出占位。
   * 具体归哪类由 `parseVideoFileSrc` 的 `media` 决定（那边有专门一条钉死）。
   */
  it("⭐ `.ogg` 与 `.ogv` 都出占位（类别由 media 定，不是由这里定）", () => {
    expect(renderBubbleMarkdown("![a](C:/x/a.ogg)")).toContain("data-video-file");
    expect(renderBubbleMarkdown("![a](C:/x/a.ogv)")).toContain("data-video-file");
  });

  it("负向：`wma` 不认（Chromium 解不了）⇒ 仍走文件卡", () => {
    const html = renderBubbleMarkdown("![配音](C:/Users/x/a.wma)");
    expect(html).not.toContain("data-video-file");
    expect(html).toContain("data-file-card");
  });

  it("负向：相对路径不认（`<audio>` 没有「失效」降级）⇒ 文件卡", () => {
    const html = renderBubbleMarkdown("![配音](bench/a.mp3)");
    expect(html).not.toContain("data-video-file");
    expect(html).toContain("data-file-card");
  });

  it("代码块里的 mp3 路径不出占位", () => {
    expect(renderBubbleMarkdown("```\n" + LOCAL + "\n```")).not.toContain("data-video-file");
  });
});

/**
 * ══════════════════════════════════════════════════════════════
 * #1326 · md 渲染的结构块
 * ══════════════════════════════════════════════════════════════
 * 这四块共同的问题：**agent 现在用 emoji 承担结构**（✅/❌/⚠️），
 * 而 emoji 是散在字里的单字符，渲染后和正文同色同重 —— 从一堆 md 里扫不出来。
 *
 * 所以每条测试都尽量守一个**行为**，而不是守一串 HTML：
 *  · 认得的就长成块，认不得的**内容一个字不丢**（#437 同族）
 *  · 已经能走的路径不许被新逻辑带坏（普通列表 / 普通引用 / 普通表格）
 */
describe("#1326 任务列表", () => {
  it("勾了 / 没勾 —— 两种 li 形状", () => {
    const html = renderBubbleMarkdown("- [x] 做完了\n- [ ] 没做\n");
    expect(html).toContain('<li class="md-task md-task-done">');
    // ⚠️ 不能写成 `toContain('<li class="md-task">')`：那样匹配不到 done 那条，
    //    但反过来 done 那条**包含** `md-task` 前缀，所以必须用**精确的**完整属性串。
    expect(html).toContain('<li class="md-task"><span class="md-task-box"');
    expect(html.match(/md-task-done/g)?.length).toBe(1);
  });

  /**
   * ⭐ 这条是 ① 的**核心**，也是它跟「marked 默认行为」的唯一区别。
   *
   * marked 自带的 task list 会输出 `<input checked disabled type="checkbox">` ——
   * 那是个**控件**。而这个东西是 agent 写下来的状态，不该能点。
   * 更难查的是**双框**：我们的方框 + 那个 input 并排，看起来像样式错。
   */
  it("⭐ 绝不出 <input> —— 方框是只读状态，不是控件", () => {
    const html = renderBubbleMarkdown("- [x] 甲\n- [ ] 乙\n");
    expect(html).not.toContain("<input");
    // 但状态必须留下：一个 done 一个不 done
    expect(html).toContain("md-task-done");
  });

  it("⭐ 普通列表不受影响（别把 markdown 的基本能力改坏）", () => {
    const html = renderBubbleMarkdown("- 甲\n- 乙\n");
    expect(html).toContain("<li>");
    expect(html).not.toContain("md-task");
    expect(html).not.toContain("md-tasklist");
  });

  it("有序列表不会被套上 tasklist 的缩进规则", () => {
    const html = renderBubbleMarkdown("1. 甲\n2. 乙\n");
    expect(html).toContain("<ol>");
    expect(html).not.toContain("md-tasklist");
  });

  it("混合列表：有 todo 就整块对齐（some 而不是 every）", () => {
    const html = renderBubbleMarkdown("- [x] 甲\n- 补充说明\n");
    expect(html).toContain('class="md-tasklist"');
    // 普通项还是普通 li
    expect(html).toContain("<li>补充说明</li>");
  });

  it("loose 列表（项间有空行）也认", () => {
    const html = renderBubbleMarkdown("- [x] 甲\n\n- [ ] 乙\n");
    expect(html.match(/md-task-box/g)?.length).toBe(2);
  });
});

describe("#1326 Callout", () => {
  const kinds = ["note", "tip", "important", "warning", "caution"];

  it("五种类型都认，各自带自己的 class", () => {
    for (const k of kinds) {
      const html = renderBubbleMarkdown(`> [!${k.toUpperCase()}]\n> 内容。\n`);
      expect(html, k).toContain(`md-callout md-callout-${k}`);
      // 标题是英文原样（CSS uppercase 显示）—— 不是被吞掉的标记
      expect(html, k).toContain(`<div class="md-callout-h">${k}</div>`);
    }
  });

  /**
   * ⚠️ **未知类型降级成普通引用，内容一个字不能丢** —— #437 同族。
   *
   * 手滑写 `[!Info]` 或干脆写中文 `[!提示]` 的概率不低，
   * 而「整块消失」是这个仓库已经栽过一次的坑
   * （`html: () => ""` 让 `<script>…</script>` 那段蒸发）。
   */
  it("⭐ 未知类型退回普通引用，标记和内容都留着", () => {
    const html = renderBubbleMarkdown("> [!Info]\n> 手滑写错的类型名。\n");
    expect(html).toContain("<blockquote>");
    expect(html).not.toContain("md-callout");
    expect(html).toContain("[!Info]");
    expect(html).toContain("手滑写错的类型名。");
  });

  it("普通引用不受影响", () => {
    const html = renderBubbleMarkdown("> 就是一句引用。\n");
    expect(html).toContain("<blockquote>");
    expect(html).not.toContain("md-callout");
  });

  it("同行标题进正文（不能把用户写的字当标记丢掉）", () => {
    const html = renderBubbleMarkdown("> [!TIP] 一句话的提示\n");
    expect(html).toContain("md-callout-tip");
    expect(html).toContain("一句话的提示");
  });

  it("callout 里的 markdown 照常渲染（列表 / 行内代码）", () => {
    const html = renderBubbleMarkdown("> [!NOTE]\n> 注意：\n>\n> - 甲\n> - 乙\n");
    expect(html).toContain("<li>甲</li>");
    expect(html).toContain("注意：");
  });

  /**
   * ⭐⭐ **安全回归**：callout 是自定义 token，必须声明 `childTokens`
   * 才能让 marked 的 `walkTokens` 递归进去 —— 否则闸 2（协议过滤）
   * 对 callout 内部的链接**完全失效**。
   *
   * 没这条断言的话，加 callout 的人不会知道自己开了一个洞：
   * 外面写 `[点我](javascript:…)` 会被清掉，写进 callout 里却能活下来。
   */
  it("⭐⭐ callout 里的危险协议照样被过滤（childTokens 的回归线）", () => {
    const html = renderBubbleMarkdown("> [!WARNING]\n> [点我](javascript:alert(1))\n");
    expect(html).not.toContain("javascript:");
    expect(html).toContain("点我");
  });
});

describe("#1326 表格溢出", () => {
  it("表格被包进滚动容器", () => {
    const html = renderBubbleMarkdown("| 甲 | 乙 |\n|---|---|\n| 1 | 2 |\n");
    expect(html).toContain('<div class="md-table"><table>');
  });

  /**
   * ⚠️ 容器包在外面，而不是给 table 加 `display: block` ——
   * 后者会让**窄表也占满整行**（表头跟内容脱节），也改了 table 的语义。
   * 判据：`table` 标签本身**不许**带 style / display。
   */
  it("⭐ table 自己不许带 display —— 那会毁掉窄表", () => {
    const html = renderBubbleMarkdown("| 甲 |\n|---|\n| 1 |\n");
    expect(html).not.toMatch(/<table[^>]*style=/);
    expect(html).not.toMatch(/<table[^>]*display/);
  });

  it("表头 / 单元格 / 对齐都保留", () => {
    const html = renderBubbleMarkdown("| 甲 | 乙 |\n|:---|---:|\n| 1 | 2 |\n");
    expect(html).toContain("<th align=\"left\">甲</th>");
    expect(html).toContain("<td align=\"right\">2</td>");
  });

  it("表格里的危险链接照样被过滤", () => {
    const html = renderBubbleMarkdown("| 甲 |\n|---|\n| [点我](javascript:alert(1)) |\n");
    expect(html).not.toContain("javascript:");
  });

  it("不是表格的竖线文本不受影响", () => {
    const html = renderBubbleMarkdown("a | b 只是文字\n");
    expect(html).not.toContain("md-table");
  });
});
