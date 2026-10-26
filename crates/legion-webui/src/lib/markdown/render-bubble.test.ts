import { describe, expect, it } from "vitest";
import { renderBubbleMarkdown } from "./render-bubble";

/**
 * 代码块高亮 —— 这里守三件事，都是**坏过或差点坏**的：
 *
 * ① 认识的语言真的高亮（不是「有 class 就算」，要看有没有 hljs span）
 * ② 不认识的语言 / 裸块 **降级不崩**（内容一个字都不能少）
 * ③ 高亮失败**不能让代码块消失**（那是丢用户内容）
 */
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
    expect(html).toContain("<pre>");
    // 语言 class 保留（用户还能看见它声明的是什么语言）
    expect(html).toContain("language-brainfuck");
  });

  it("裸代码块（没写语言）：输出纯文本，不崩", () => {
    const html = renderBubbleMarkdown("```\nhello\n```");
    expect(html).toContain("hello");
    expect(html).toContain("<pre>");
  });

  it("⭐ 半截代码（语法不完整）不能崩 —— agent 输出经常不完整", () => {
    // 少一个右括号 + 少一个字符串引号
    const html = renderBubbleMarkdown('```rust\nfn main() {\n  let s = "unterminated\n```');
    expect(html).toContain("<pre>");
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
    expect(html).not.toContain("<pre>");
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
