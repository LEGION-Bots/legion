/**
 * 「一份源码怎么放进代码视图」的判据测试（`lib/code/code-view.ts`）。
 *
 * ## 为什么这些边界值得一条条钉
 *
 * 这三条都**不会报错**，只会显示错：
 *
 * | 错了会怎样 | 用户看到 |
 * |---|---|
 * | 空文件算 0 行 | 行号槽空着，像组件没渲染 |
 * | 末尾换行没算一行 | 行号和内容差一行（越往下越离谱） |
 * | 截断边界写成 `>=` | 刚好 5000 行的文件多一条「只显示前 5000 行」 |
 */
import { describe, expect, it } from "vitest";
import {
  CODE_LINE_LIMIT,
  HIGHLIGHT_CHAR_LIMIT,
  countLines,
  shouldHighlight,
  sliceLines,
} from "./code-view";

describe("countLines：行数怎么数", () => {
  it("空文件是 **1 行**（一个空白行），不是 0 行", () => {
    expect(countLines("")).toBe(1);
  });

  it("末尾换行**也算一行** —— 跟 `<pre>` 真画出来的行数一致", () => {
    // `<pre>a\\n</pre>` 真的画出两行（第二行空白），行号必须跟着它
    expect(countLines("a\n")).toBe(2);
    expect(countLines("a\nb")).toBe(2);
    expect(countLines("a\r\nb")).toBe(2); // CRLF 按 \n 数，\r 留在行尾
  });
});

describe("sliceLines：按行数上限切一刀", () => {
  it("没超上限 ⇒ 原样返回，内容逐字节相同", () => {
    const text = "fn main() {\n    println!(\"hi\");\n}\n";
    const r = sliceLines(text);
    expect(r.truncated).toBe(false);
    expect(r.shown).toBe(text);
    expect(r.totalLines).toBe(4);
    expect(r.shownLines).toBe(4);
  });

  it("⭐ 正好等于上限 ⇒ **不截断**（边界是 `>`，不是 `>=`）", () => {
    const text = Array.from({ length: 5 }, (_, i) => `line${i}`).join("\n");
    const r = sliceLines(text, 5);
    expect(r.totalLines).toBe(5);
    expect(r.truncated).toBe(false);
    expect(r.shown).toBe(text);
  });

  it("超一个字符就截：行数说原值，显示说上限", () => {
    const text = Array.from({ length: 6 }, (_, i) => `line${i}`).join("\n");
    const r = sliceLines(text, 5);
    expect(r.totalLines).toBe(6);
    expect(r.shownLines).toBe(5);
    expect(r.truncated).toBe(true);
    // 显示的是**前 5 行**，不是「前 5 行 + 多余的换行」
    expect(r.shown).toBe("line0\nline1\nline2\nline3\nline4");
  });

  it("⭐ 截断路径不改内容：`shown` 必须是原文的**前缀**", () => {
    // 这条防的是「顺手 join/split 一下」—— 那会把 CRLF 归一成 LF，等于改内容
    const text = "a\r\nb\r\nc\r\nd\r\ne";
    const r = sliceLines(text, 2);
    expect(text.startsWith(r.shown)).toBe(true);
    expect(r.shown).toBe("a\r\nb");
  });

  it("默认上限就是导出的那个常量（两处漂了会红）", () => {
    const text = Array.from({ length: CODE_LINE_LIMIT + 1 }, () => "x").join("\n");
    expect(sliceLines(text).truncated).toBe(true);
  });
});

describe("shouldHighlight：太大了就不送高亮（内容照常显示）", () => {
  it("边界是 `<=`：正好等于上限仍然着色", () => {
    expect(shouldHighlight("x".repeat(HIGHLIGHT_CHAR_LIMIT))).toBe(true);
    expect(shouldHighlight("x".repeat(HIGHLIGHT_CHAR_LIMIT + 1))).toBe(false);
  });
});
