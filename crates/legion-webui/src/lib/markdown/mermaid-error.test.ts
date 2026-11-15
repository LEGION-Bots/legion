import { describe, it, expect } from "vitest";
import { parseMermaidError } from "./mermaid-figure";

/**
 * #548 —— mermaid 语法错**要说出该怎么改**，不能只说「渲染失败」。
 *
 * ## ⚠️ 为什么这组测试重要
 *
 * 2026-11-15 真机：一张 timeline 图因为时间点写了 `16:51:05`（冒号撞了
 * timeline 的分隔符）而渲染失败。卡片上只写「⚠ 图渲染失败，下面是原始内容」——
 * user 看到后的结论是「**mermaid 不支持 timeline**」。
 *
 * 那不是“看错了”，而是**系统给的信息只支持这个结论**。
 * 而 mermaid 真正的报错（`Parse error on line 3: … got 'INVALID'`）
 * 一直就在手上，只是被 `console.warn` 吞掉了。
 *
 * ⇒ 这组测试钉的是：**那句报错必须被取出来、且取对**。
 */

/** 2026-11-15 实测拿到的真实错误串（一个字没改） */
const REAL = `Parse error on line 3:
...6-11-15 真机时间线    16:51:05 : legion 启动（新
----------------------^
Expecting 'EOF', 'SPACE', 'NEWLINE', 'title', 'acc_title', 'acc_descr', 'acc_descr_multiline_value', 'section', 'period', 'event', got 'INVALID'`;

describe("parseMermaidError —— 从报错里取出「该改哪行」", () => {
  it("⭐ 真实错误串：行号 3、消息带 Parse error 和 got 'INVALID'", () => {
    const d = parseMermaidError(new Error(REAL));
    expect(d.line).toBe(3);
    expect(d.message).toContain("Parse error on line 3");
    expect(d.message).toContain("INVALID");
  });

  it("⚠️ 只要**首个** got —— 不能把整串 Expecting 列表塞进摘要", () => {
    const d = parseMermaidError(new Error(REAL));
    // 摘要必须是一行，且不含那一大串 Expecting
    expect(d.message).not.toContain("Expecting");
    expect(d.message.length).toBeLessThan(120);
  });

  it("原文保留（给折叠区看），但空白被归一化、长度有上限", () => {
    const d = parseMermaidError(new Error(REAL));
    expect(d.raw).toContain("INVALID");
    // 多行被压平
    expect(d.raw).not.toContain("\n");
    // 长错误串不能无限长
    const huge = parseMermaidError(new Error("x".repeat(5000)));
    expect(huge.raw.length).toBeLessThanOrEqual(601);
    expect(huge.raw.endsWith("…")).toBe(true);
  });

  it("拿不到行号 ⇒ line 是 null（不是 0，也不能编一个）", () => {
    const d = parseMermaidError(new Error("Something went wrong"));
    expect(d.line).toBeNull();
    expect(d.message).toBe("Something went wrong");
  });

  it("不是 Error 的输入也不炸（string / null / undefined / 对象）", () => {
    expect(parseMermaidError("plain string").message).toBe("plain string");
    expect(parseMermaidError(null).message).toBe("未知错误");
    expect(parseMermaidError(undefined).message).toBe("未知错误");
    expect(parseMermaidError({}).message).not.toBe("");
  });

  it("空消息也有兜底文案（不能渲染出一个空折叠标题）", () => {
    expect(parseMermaidError(new Error("")).message).toBe("未知错误");
    expect(parseMermaidError(new Error("   ")).message).toBe("未知错误");
  });

  it("⚠️ 文本里带 HTML 尖括号也不会被当成标签（下游用 textContent）", () => {
    const d = parseMermaidError(new Error(`Parse error on line 1:\n<b>x</b> & y got 'INVALID'`));
    // 函数不改写内容（转义是 DOM 层的事），但**必须原样保留**，
    // 这样 textContent 写进去就是安全的字面量
    expect(d.raw).toContain("<b>");
    expect(d.line).toBe(1);
  });
});
