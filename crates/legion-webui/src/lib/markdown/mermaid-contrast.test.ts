import { describe, it, expect } from "vitest";
import {
  MIN_CONTRAST,
  parseColor,
  contrastRatio,
  pickReadableTextColor,
  fillFromInlineStyle,
  colorFromInlineStyle,
} from "./mermaid-figure";

/**
 * #531 —— mermaid 节点「浅底浅字」的对比度校正。
 *
 * ## ⚠️ 为什么这组测试是这条修复的主证据
 *
 * legions 的 vitest **没有 DOM 环境**（没装 jsdom / happy-dom），
 * 所以 `fixNodeTextContrast()` 那层遍历测不到 —— 它靠真机/浏览器验。
 *
 * ⇒ 所以**把所有判据都抠成了纯函数**：
 * 颜色解析、亮度、对比度、以及最重要的「到底该不该动」。
 * 只要这四个函数对，那层 20 行的 DOM 遍历就只是在它们之上做搬运。
 *
 * 这也是「绿灯亮着，bug 活着」的解药：以前这块**一条测试都没有**，
 * 改坏了也没人喊；现在判据本身被测死。
 *
 * ## 数值从哪来
 *
 * 下面的每个期望值都是 2026-11-15 用 mermaid 12.3.0 在本机渲染后
 * 从真实 DOM 里量出来的（`fill` / `color` 的 computed 值），不是手算的。
 */

describe("parseColor —— 只认 hex 和 rgb()", () => {
  it("认 #rrggbb / #rgb / rgb() / rgba()", () => {
    expect(parseColor("#dbeafe")).toEqual([219, 234, 254]);
    expect(parseColor("#fee")).toEqual([255, 238, 238]);
    expect(parseColor("rgb(59, 46, 25)")).toEqual([59, 46, 25]);
    expect(parseColor("rgba(230, 230, 236, 1)")).toEqual([230, 230, 236]);
  });

  it("⚠️ 认不出来的一律 null —— 不认识就不改，比瞎改安全", () => {
    expect(parseColor(null)).toBeNull();
    expect(parseColor("")).toBeNull();
    expect(parseColor("none")).toBeNull();
    expect(parseColor("oklch(0.205 0 0)")).toBeNull();
    expect(parseColor("red")).toBeNull();
  });
});

describe("contrastRatio —— WCAG 公式", () => {
  it("边界：同色 1，黑白 21", () => {
    expect(contrastRatio("#ffffff", "#ffffff")).toBeCloseTo(1, 5);
    expect(contrastRatio("#000000", "#ffffff")).toBeCloseTo(21, 1);
    // 对称
    expect(contrastRatio("#dbeafe", "#3b2e19")).toBeCloseTo(
      contrastRatio("#3b2e19", "#dbeafe"),
      5,
    );
  });

  it("⭐ 复现 issue 报的那三个数（实测值，不是估算）", () => {
    // 深色主题：--text-1 = #e6e6ec
    expect(contrastRatio("#dbeafe", "#e6e6ec")).toBeCloseTo(1.02, 2); // 浅蓝底 + 浅字
    expect(contrastRatio("#ffeeee", "#e6e6ec")).toBeCloseTo(1.11, 2); // 浅粉底 + 浅字
    expect(contrastRatio("#3b2e19", "#e6e6ec")).toBeCloseTo(10.62, 1); // 主题默认（好的）
  });

  it("解析不了 ⇒ 0（调用方据此不动）", () => {
    expect(contrastRatio("oklch(1 0 0)", "#ffffff")).toBe(0);
  });
});

describe("pickReadableTextColor —— 该不该动，动成什么", () => {
  it("⭐ A1：深色主题 + 浅蓝底 ⇒ 改成黑字", () => {
    expect(pickReadableTextColor("#dbeafe", "#e6e6ec")).toBe("#000000");
  });

  it("⭐ A3：浅色主题 + 深底浅字 ⇒ 改成白字（双向，不只修深色）", () => {
    // 浅色主题 --text-1 = #16161c，agent 写 fill:#1a1a1a ⇒ 1.04:1
    expect(contrastRatio("#1a1a1a", "#16161c")).toBeCloseTo(1.04, 2);
    expect(pickReadableTextColor("#1a1a1a", "#16161c")).toBe("#ffffff");
  });

  it("⭐⭐ A2：主题默认配色（10.6:1）→ null，一个像素都不动", () => {
    expect(pickReadableTextColor("#3b2e19", "#e6e6ec")).toBeNull();
    // 浅色主题默认
    expect(pickReadableTextColor("#fbf1e0", "#16161c")).toBeNull();
  });

  it("⭐ A5：agent 自己写了合适的 color ⇒ 不改", () => {
    // style A fill:#dbeafe,color:#111111 → 实测 15.48:1
    expect(pickReadableTextColor("#dbeafe", "#111111")).toBeNull();
  });

  it("深底 + 浅字（自己写对了）也不动", () => {
    expect(pickReadableTextColor("#1a1a1a", "#f5f5f5")).toBeNull();
  });

  it("⚠️ 当前色未知（null）⇒ 不动 —— 不知道就不赌", () => {
    expect(pickReadableTextColor("#dbeafe", null)).toBeNull();
    expect(pickReadableTextColor("#3b2e19", null)).toBeNull();
  });

  it("底色解析不了 ⇒ null（不猜）", () => {
    expect(pickReadableTextColor("oklch(0.205 0 0)", "#e6e6ec")).toBeNull();
  });

  it("改完一定达标 —— 这是整个函数存在的理由", () => {
    for (const bg of ["#dbeafe", "#ffeeee", "#1a1a1a", "#f5a524", "#808080", "#333333"]) {
      for (const fg of ["#e6e6ec", "#16161c"]) {
        const out = pickReadableTextColor(bg, fg);
        if (out) expect(contrastRatio(bg, out)).toBeGreaterThanOrEqual(MIN_CONTRAST);
      }
    }
  });
});

describe("内联 style 里抠颜色", () => {
  it("fillFromInlineStyle：吃掉 !important 和空格", () => {
    expect(fillFromInlineStyle("fill:#dbeafe !important")).toBe("#dbeafe");
    expect(fillFromInlineStyle("stroke:#f5a524;fill: rgb(1, 2, 3) !important;")).toBe(
      "rgb(1, 2, 3)",
    );
  });

  it("⚠️ fill:none / url(#渐变) 不算颜色 —— 返回 null（别拿它算对比度）", () => {
    expect(fillFromInlineStyle("fill:none")).toBeNull();
    expect(fillFromInlineStyle("fill:url(#grad)")).toBeNull();
    expect(fillFromInlineStyle("stroke:#fff")).toBeNull();
    expect(fillFromInlineStyle(null)).toBeNull();
  });

  it("⚠️ 不误伤 background-color —— 只认独立的 `fill`", () => {
    expect(fillFromInlineStyle("background-color:#dbeafe")).toBeNull();
  });

  it("colorFromInlineStyle：读节点自己写的字色", () => {
    expect(colorFromInlineStyle("color:#111111 !important")).toBe("#111111");
    expect(colorFromInlineStyle("color: rgb(17, 17, 17) !important; display: table;")).toBe(
      "rgb(17, 17, 17)",
    );
    expect(colorFromInlineStyle("display: table;")).toBeNull();
  });
});
