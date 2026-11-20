import { describe, it, expect } from "vitest";
import { repairMermaidSource } from "./mermaid-repair";

/**
 * #640 续 —— mermaid 引号兜底。
 *
 * ## 这组测试钉的两件事，优先级不一样
 *
 * | # | 钉什么 | 为什么这个顺序 |
 * |---|---|---|
 * | ① | **合法输入必须 no-op** | 改坏一张本来正确的图，比修不好五张更糟 |
 * | ② | 坏输入要修对 | 修不对就是白跑一趟 |
 *
 * ## ⚠️ 每条「合法」用例都是从实测里抄的
 *
 * 2026-11-20 用真浏览器跑 mermaid 12.3.0（legion 装的那份）拿到的事实，
 * 不是照着文档推的：
 *
 * - `A["C:\"]` **PASS** —— 所以 `\"` 不是永远非法，无条件替换会把它改成 `C:"`
 * - `A["format!(\"{e:#}\")"]` **FAIL DIAMOND_START** —— 这次事故的原形
 * - `A["x#quot;y"]` PASS —— 实体码这条路是通的
 */

/** 这次事故的原图（节选，形态一个字没改） */
const BROKEN_EDGE = `flowchart LR
  B --> C["ChatMessage.svelte:698<br/>✕ message.error"]
  C --> D["format!(\\"{e:#}\\")"]`;

describe("repairMermaidSource —— 合规输入必须一个字节都不动", () => {
  it("⭐ 合法的反斜杠引号（Windows 路径）：不能改成 C:&quot;", () => {
    /**
     * 这是整套设计的**首要不变量**。`A["C:\"]` 是合法的
     * （label 就是 `C:\`，那个引号是正常闭合引号）。
     * 无条件替换会让 text 变成 `C:"` —— 语法不坏、内容坏了，
     * 用户看到一张画错的图还以为是对的。
     */
    expect(repairMermaidSource('flowchart LR\n  A["C:\\"] --> B["ok"]')).toBeNull();
  });

  it("反斜杠后面不是引号（普通路径）：不动", () => {
    expect(repairMermaidSource('flowchart LR\n  A["C:\\temp\\x"] --> B')).toBeNull();
  });

  it("标签里有 HTML 实体码：不动", () => {
    expect(repairMermaidSource('flowchart LR\n  A["x#34;y"] --> B')).toBeNull();
  });

  it("中文 + <br/> + emoji：不动（实测 PASS 的形态）", () => {
    const src = `flowchart TD
  A["第一行<br/>第二行 🐱"] --> B{"是？"}
  B -->|"反正"| C["完成"]`;
    expect(repairMermaidSource(src)).toBeNull();
  });

  it("圆括号 / 花括号节点：不动", () => {
    const src = `flowchart TD
  A("圆角") --> B{"菱形"}
  B --> C(("双圆"))`;
    expect(repairMermaidSource(src)).toBeNull();
  });

  it("没引号的标签、timeline、xychart：不动", () => {
    const src = `timeline
  title 历史
  16.51.05 : legion 启动
  17.00.00 : 第一次画图`;
    expect(repairMermaidSource(src)).toBeNull();
  });

  it("引号根本没闭合：不猜，交给原文报错", () => {
    /** 半开引号不是本规则的范围 —— 猜下去只会改得更乱 */
    expect(repairMermaidSource('flowchart LR\n  A["没闭合 --> B')).toBeNull();
  });
});

describe("repairMermaidSource —— 该修的修对", () => {
  it("⭐ 事故原形：边标签里的 `\\\"` → `#34;`", () => {
    const r = repairMermaidSource(BROKEN_EDGE);
    expect(r).not.toBeNull();
    expect(r!.src).not.toContain('\\"');
    expect(r!.src).toContain("format!(#34;{e:#}#34;)");
  });

  it("节点标签里的 `\\\"`（不是边标签）：同样修", () => {
    const r = repairMermaidSource('flowchart LR\n  A["format!(\\"{e:#}\\")"] --> B');
    expect(r!.src).toBe('flowchart LR\n  A["format!(#34;{e:#}#34;)"] --> B');
  });

  it("规则 id 和次数要报出来（UI 靠它决定说什么）", () => {
    const r = repairMermaidSource('flowchart LR\n  A["x(\\"a\\")"] --> B');
    expect(r!.rules).toEqual([{ id: "escapedQuote", count: 2 }]);
  });

  it("多处坏标签一次修完", () => {
    const src = `flowchart LR
  A["x(\\"a\\")"] --> B["y(\\"b\\")"]`;
    const r = repairMermaidSource(src);
    expect(r!.src).not.toContain('\\"');
    expect(r!.rules[0]!.count).toBe(4);
  });

  it("修完的源码，每个标签的引号都配对了（结构性硬判据）", () => {
    /**
     * ⚠️ 这只是**必要条件**，不是充分条件 —— 「引号配对」不等于「能 parse」。
     * 真正算数的判据是拿真 mermaid 跑一遍（见 mermaid-repair.browser.test 的
     * 手工验证记录），单测里没有 DOM 起不了 mermaid，所以这里只钉结构。
     */
    const r = repairMermaidSource(BROKEN_EDGE)!;
    for (const line of r.src.split("\n")) {
      const quotes = (line.match(/"/g) ?? []).length;
      expect(quotes % 2, `引号数为奇数：${line}`).toBe(0);
    }
    expect(r.src).not.toContain("\\");
  });

  it("只改该改的那一行，别的行原样", () => {
    const src = `flowchart LR
  A["C:\\"] --> B["ok"]
  C["x(\\"a\\")"] --> D`;
    const r = repairMermaidSource(src);
    const before = src.split("\n");
    const after = r!.src.split("\n");
    expect(after[1]).toBe(before[1]); // 合法的那行一字不动
    expect(after[0]).toBe(before[0]);
    expect(after[3]).toBe(before[3]);
    expect(after[2]).not.toBe(before[2]);
  });
});
