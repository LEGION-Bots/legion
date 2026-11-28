/**
 * 语言判据 + 高亮降级的测试（`lib/code/hljs.ts`）。
 *
 * ## 为什么「降级」比「高亮成功」更值得测
 *
 * 高亮失败（语言不认识 / hljs 抛错 / 没写语言）走的是 `null` 那条路 ——
 * 调用方必须**转义后原样输出**。这条路一旦错，表现是「代码块消失 / 空白」，
 * 那是**丢用户内容**，而它不会报错、测试不覆盖就永远不知道。
 */
import { describe, expect, it } from "vitest";
import {
  extensionOf,
  highlightToHtml,
  isKnownLanguage,
  languageFor,
  languageOfPath,
} from "./hljs";

describe("extensionOf：后缀怎么取", () => {
  it("普通路径 / 大写后缀 / 带空格的中文路径", () => {
    expect(extensionOf("/tmp/a.rs")).toBe("rs");
    expect(extensionOf("/tmp/A.RS")).toBe("rs");
    expect(extensionOf("/tmp/带 空格/的文件.Go")).toBe("go");
  });

  it("⚠️ Windows 路径（反斜杠也要认）", () => {
    expect(extensionOf("C:\\work\\a\\main.ts")).toBe("ts");
  });

  it("没有后缀 / 隐藏文件 ⇒ **空串**（不许把 `.gitignore` 的后半当语言）", () => {
    expect(extensionOf("/tmp/Makefile")).toBe("");
    expect(extensionOf("/tmp/.gitignore")).toBe("");
    expect(extensionOf("a.")).toBe("");
  });

  it("目录名里的点不算后缀（只看文件名那一段）", () => {
    expect(extensionOf("/tmp/v1.2.3/Makefile")).toBe("");
    expect(extensionOf("/tmp/v1.2.3/main.rs")).toBe("rs");
  });
});

describe("languageFor / languageOfPath：后缀 → 着色语言", () => {
  it("⭐ 别名归一：写进 HTML 的 class 必须是规范名", () => {
    // 这条是 `render-bubble.test.ts` 那条契约的同源版本：```ts 必须变成 typescript
    expect(languageFor("ts")).toBe("typescript");
    expect(languageFor("RS")).toBe("rust");
    expect(languageFor(" shell ")).toBe("bash");
  });

  it("常见后缀都落到一门**已注册**的语言（否则用户看到的是「没高亮」）", () => {
    for (const [path, expected] of [
      ["/tmp/a.rs", "rust"],
      ["/tmp/a.ts", "typescript"],
      ["/tmp/a.tsx", "typescript"],
      ["/tmp/a.js", "javascript"],
      ["/tmp/a.py", "python"],
      ["/tmp/a.go", "go"],
      ["/tmp/a.json", "json"],
      ["/tmp/a.toml", "ini"],
      ["/tmp/a.yml", "yaml"],
      ["/tmp/a.diff", "diff"],
      ["/tmp/a.sh", "bash"],
      ["/tmp/a.css", "css"],
      ["/tmp/a.svelte", "xml"],
    ] as const) {
      expect(languageOfPath(path), path).toBe(expected);
      expect(isKnownLanguage(expected), `${path} ⇒ ${expected} 没注册`).toBe(true);
    }
  });

  it("⚠️ 认不出的后缀**不假装**认识（返回原文，不着色）", () => {
    // 这些语言我们没注册（.cs / .rb / .lua …）——硬映射到别的语言会画错颜色
    expect(isKnownLanguage(languageOfPath("/tmp/a.cs"))).toBe(false);
    expect(isKnownLanguage(languageOfPath("/tmp/a.rb"))).toBe(false);
    expect(isKnownLanguage(languageOfPath("/tmp/a.lua"))).toBe(false);
  });
});

describe("highlightToHtml：降级路径", () => {
  it("认识的 Rust ⇒ 有 hljs span（真的着了色）", () => {
    const html = highlightToHtml("fn main() {}", "rust");
    expect(html).not.toBeNull();
    expect(html).toContain('class="hljs-keyword"');
  });

  it("⭐ 不认识的 / 没写语言 ⇒ `null`（调用方据此走「转义后原样输出」）", () => {
    expect(highlightToHtml("x = 1", "")).toBeNull();
    expect(highlightToHtml("x = 1", "cobol-not-registered")).toBeNull();
  });

  it("半截代码不能炸（agent 的输出经常不完整）", () => {
    // 语法没写完、引号没闭合 —— `ignoreIllegals` 兜住，不许抛
    expect(() => highlightToHtml('fn f( { let s = "unclosed', "rust")).not.toThrow();
  });

  it("⭐ 用户内容里的尖括号必须被转义（这是 XSS 底线，不是观感）", () => {
    for (const lang of ["rust", "xml", "typescript"]) {
      const html = highlightToHtml("let x = <script>alert(1)</script>;", lang) ?? "";
      expect(html, lang).not.toContain("<script>");
    }
  });
});
