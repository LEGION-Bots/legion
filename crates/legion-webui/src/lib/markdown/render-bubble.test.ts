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
});
