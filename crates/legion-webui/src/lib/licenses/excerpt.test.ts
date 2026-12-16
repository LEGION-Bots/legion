/**
 * 开源许可「截取」的纯函数判据（#1587）。
 *
 * 最要命的一条是**不许在围栏代码块里认标题 / 切在代码块里** —— 真清单里
 * 许可正文就是几千行的 ``` 围栏，里面满是 `## 1. Provision of the Data` 这种行。
 */
import { describe, expect, it } from "vitest";
import { excerptMarkdown } from "./excerpt";

/** 一小段仿真的清单：标题 / 口径 / 分布表 / ### 节 + 大围栏 + 再一节。 */
function sampleDoc(): string {
  const licenseBody = [
    "```",
    "Apache License, Version 2.0",
    "",
    "## 1. Definitions",
    "",
    ...Array.from({ length: 80 }, (_, i) => `   license text line ${i}`),
    "```",
  ].join("\n");
  return [
    "# 第三方开源许可 / Third-Party Notices",
    "",
    "intro line",
    "",
    "## 口径",
    "",
    "- some rule",
    "",
    "## Rust crates",
    "",
    "| 许可 | crate 数 |",
    "|---|---|",
    "| MIT License | 595 |",
    "",
    "### Apache License 2.0",
    "",
    "**Used by**",
    "",
    licenseBody,
    "",
    "### MIT License",
    "",
    "**Used by**",
    "",
    "```",
    "MIT text",
    "```",
  ].join("\n");
}

describe("excerptMarkdown", () => {
  it("放得下就原样返回，不截断", () => {
    const src = "# a\n\n## b\n\nbody";
    const r = excerptMarkdown(src, 10_000);
    expect(r.truncated).toBe(false);
    expect(r.text).toBe(src);
    expect(r.shownLines).toBe(r.totalLines);
  });

  it("⭐ 在放得下的最后一个标题前切（不在许可正文的围栏中间切）", () => {
    const src = sampleDoc();
    const r = excerptMarkdown(src, 400);
    expect(r.truncated).toBe(true);
    expect(r.text).toContain("# 第三方开源许可");
    expect(r.text).toContain("## Rust crates");
    expect(r.text).toContain("| MIT License | 595 |");
    // 切在 `### Apache License 2.0` 之前 ⇒ Apache 那一整节（含它的围栏）都没进来
    expect(r.text).not.toContain("### Apache License 2.0");
    expect(r.text).not.toContain("license text line");
    expect(r.shownLines).toBeLessThan(r.totalLines);
  });

  it("⭐ 围栏里的 `## …` 不算标题边界", () => {
    // 唯一的「标题」在围栏里 → 不能把围栏块的内容当节边界切出去
    const src = ["```", "## fake heading", "```", "", "## real", "", "body", "more", "tail"].join("\n");
    const r = excerptMarkdown(src, 30);
    expect(r.truncated).toBe(true);
    // 只能切到 `## real` 之前（围栏整块都保留，且是闭合的）
    expect(r.text).toContain("## fake heading");
    expect(r.text).not.toContain("## real");
    expect(r.text.trimEnd().endsWith("```")).toBe(true);
  });

  it("一条标题边界都没有 ⇒ 退到「放得下的最后一行」", () => {
    const src = "alpha\nbeta\ngamma\ndelta\n";
    const r = excerptMarkdown(src, 10);
    expect(r.truncated).toBe(true);
    expect(r.text).toBe("alpha\nbeta");
    expect(r.shownLines).toBe(2);
  });

  it("兜底切点不会落进围栏里（切完围栏是闭合的）", () => {
    // 没标题；预算够放进围栏之前的那行，不够放进整块围栏
    const src = ["before", "```", "code 1", "code 2", "```", "after"].join("\n");
    const r = excerptMarkdown(src, 15);
    expect(r.truncated).toBe(true);
    expect(r.text).toBe("before");
  });

  it("总行数如实报（截了多少行 / 全文多少行）", () => {
    const src = sampleDoc();
    const r = excerptMarkdown(src, 400);
    expect(r.totalLines).toBe(src.split("\n").length);
    expect(r.shownLines).toBe(r.text.split("\n").length);
  });
});
