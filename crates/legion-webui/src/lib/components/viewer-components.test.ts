/**
 * ⭐ **viewer 组件的渲染断言**（#918 第 3 步接的几档）。
 *
 * ## 为什么用 `svelte/server` 的 `render`
 *
 * 走的是**真的组件编译产物**，`body` 就是浏览器里会拿到的 HTML ——
 * 测「表里有这一项」证明不了「画出来是对的」（`b0bbb7f` 那次数据层全绿、
 * 界面上一个 tab 都没有）。
 *
 * ## ⚠️ 这里**测不到**的东西（别假装覆盖了）
 *
 * - **点击**：SSR 没有 DOM 事件。「点『用系统程序打开』真调了 `openWithDefault`」
 *   只有真机（或有 DOM 的测试环境）能验 —— 这里钉的是「按钮**该出现时**出现、
 *   不该出现时**不出现**」，出现之后的接线靠真机。
 * - **`ImageView` 的 `<img>`**：它靠 `$effect` 造 `blob:` URL，而 **SSR 不跑
 *   `$effect`** ⇒ 这里写断言只会得到一条永远绿的假绿。那一档的判据是真机截图
 *   （PR 里贴），不是这个文件。
 * - **iframe 里真渲染**：`srcdoc` 的**内容**是能断言的（下面第三条），
 *   但 Chromium 拿它渲出来什么样、选区桥能不能来回，只有真浏览器能验。
 */
import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import { t } from "$lib/i18n/index.svelte";
import { BRIDGE_MARKER } from "$lib/document/html";
import { TEXT_RENDER_LIMIT } from "$lib/document/text-view";
import HtmlReportView from "./HtmlReportView.svelte";
import PlainTextView from "./PlainTextView.svelte";
import UnsupportedView from "./UnsupportedView.svelte";

describe("UnsupportedView —— 「看不了」页 + 出口按钮", () => {
  const path = "/Users/x/合同.docx";

  it("右栏（docked）⇒ 两个出口按钮都在", () => {
    const out = render(UnsupportedView, { props: { docked: true, path } }).body;
    expect(out).toContain('data-testid="unsupported-open-with-system"');
    expect(out).toContain('data-testid="unsupported-reveal"');
  });

  it("⭐ 外部窗口（docked = false）⇒ **一个按钮都不给**", () => {
    /**
     * 那条路走的是 `http-adapter`，`openWithDefault` / `revealInFolder`
     * **根本没有 HTTP 端点**（调了就是 throw）。给人一个「点了报错」的按钮，
     * 比不给他 —— 他会以为 legion 坏了。
     *
     * ⚠️ 负向验证：把组件的 `{#if docked && path}` 改成 `{#if path}`，这条必红。
     */
    const out = render(UnsupportedView, { props: { docked: false, path } }).body;
    expect(out).not.toContain('data-testid="unsupported-open-with-system"');
    expect(out).not.toContain('data-testid="unsupported-reveal"');
  });

  it("两种宿主都**说真话**（文案 + 文件名），不是白屏", () => {
    for (const docked of [true, false]) {
      const out = render(UnsupportedView, { props: { docked, path } }).body;
      expect(out).toContain(t().viewer.unsupported);
      // 文件名要露出来 —— 用户得知道看不了的是哪一份
      expect(out).toContain("合同.docx");
    }
  });

  it("没给路径时不画文件名（不显示一个空标题）", () => {
    const out = render(UnsupportedView, { props: { docked: true, path: "" } }).body;
    expect(out).not.toContain("<p class=\"name\"");
    // 空路径也不给按钮（点了没目标）
    expect(out).not.toContain('data-testid="unsupported-open-with-system"');
  });
});

describe("PlainTextView —— `<pre>` + 截断要说出来", () => {
  it("小文件：原文进 `<pre>`，不出现截断提示", () => {
    const out = render(PlainTextView, { props: { text: "第一行\n第二行" } }).body;
    expect(out).toContain('data-testid="plain-text-view"');
    expect(out).toContain("第一行");
    expect(out).not.toContain('data-testid="plain-text-truncated"');
  });

  it("⭐ 超上限：出现截断提示（静默截断会让用户以为文件就这么点）", () => {
    const big = "x".repeat(TEXT_RENDER_LIMIT + 10);
    const out = render(PlainTextView, { props: { text: big } }).body;
    expect(out).toContain('data-testid="plain-text-truncated"');
  });

  it("⭐ 正好等于上限：**不**提示（边界是 `>`）", () => {
    const exact = "x".repeat(TEXT_RENDER_LIMIT);
    const out = render(PlainTextView, { props: { text: exact } }).body;
    expect(out).not.toContain('data-testid="plain-text-truncated"');
  });
});

describe("HtmlReportView —— 沙箱 iframe + 选区桥", () => {
  it("iframe 的 `srcdoc` 里带着桥脚本（不然划词永远上不来）", () => {
    const out = render(HtmlReportView, {
      props: { html: "<h1>报告</h1>", title: "报告.html" },
    }).body;
    expect(out).toContain("<iframe");
    expect(out).toContain(BRIDGE_MARKER);
  });

  it("⭐ 红哨兵：iframe 的 sandbox **不许**含 allow-same-origin", () => {
    /**
     * 跟 `html.test.ts` 那条同一判据，但这里断言的是**真渲染出来的属性** ——
     * 常量对、组件没把常量用上也白搭（把 `sandbox={DOC_IFRAME_SANDBOX}` 写死成
     * 一个更宽的字符串，那条常量测试照样绿）。
     */
    const out = render(HtmlReportView, { props: { html: "<p>x</p>", title: "" } }).body;
    const m = out.match(/sandbox="([^"]*)"/);
    expect(m, "没渲染出 sandbox 属性").not.toBeNull();
    expect(m![1]).not.toContain("allow-same-origin");
    expect(m![1]).toContain("allow-scripts");
  });

  it("`title` 落到 iframe 的 `title` 上（无障碍/调试都靠它）", () => {
    const out = render(HtmlReportView, {
      props: { html: "<p>x</p>", title: "月报.html" },
    }).body;
    expect(out).toContain('title="月报.html"');
  });
});
