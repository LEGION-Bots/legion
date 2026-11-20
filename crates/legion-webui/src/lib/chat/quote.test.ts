import { describe, expect, it } from "vitest";
import { toQuote } from "./quote";

describe("toQuote", () => {
  it("单行 ⇒ 一行前缀", () => {
    expect(toQuote("你好")).toBe("> 你好");
  });

  it("多行 ⇒ 逐行前缀，行数不变", () => {
    expect(toQuote("第一行\n第二行\n第三行")).toBe("> 第一行\n> 第二行\n> 第三行");
  });

  it("中间空行 ⇒ `>`（不是 `> ` —— 别引入行尾空格）", () => {
    expect(toQuote("a\n\nb")).toBe("> a\n>\n> b");
  });

  it("空串 ⇒ 空串（不是 `> `）", () => {
    expect(toQuote("")).toBe("");
  });

  it("只有空白 ⇒ 空串", () => {
    expect(toQuote("   ")).toBe("");
    expect(toQuote("\n\n")).toBe("");
  });

  it("首尾换行被剥掉，不产生多余的空引用行", () => {
    expect(toQuote("\na\nb\n")).toBe("> a\n> b");
  });

  it("但首尾空格不剥 —— 缩进可能是原文的一部分", () => {
    expect(toQuote("  a  ")).toBe(">   a  ");
  });

  it("已含 `>` 的行照样加前缀（不猜用户意图，只做机械变换）", () => {
    expect(toQuote("> 别人引的")).toBe("> > 别人引的");
  });

  it("CRLF 拆行不留 `\\r` 在行尾", () => {
    expect(toQuote("a\r\nb")).toBe("> a\n> b");
  });

  it("单独的 `\\r`（老 Mac 换行）也认", () => {
    expect(toQuote("a\rb")).toBe("> a\n> b");
  });

  it("md 语法字符原样保留 —— 转不转义是编辑器的事，不是这里的事", () => {
    expect(toQuote("# 标题")).toBe("> # 标题");
    expect(toQuote("- 项")).toBe("> - 项");
  });
});
