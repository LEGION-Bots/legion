/**
 * ⭐⭐ **语言设置卡 —— 渲染断言**（#859）。
 *
 * ## 为什么要有这一层（store 的 26 条还不够）
 *
 * store 测试证明的是「三态逻辑对」。它们证明不了**界面上有没有那三项**、
 * 顺序对不对、文案取的是不是解析结果。`b0bbb7f` 那次就是这么漏的：
 * 数据层全绿，界面上一个 tab 都不显示。
 *
 * ⇒ 判据：**测了零件不等于测了接线。** 这里走真的组件编译产物，
 *    `body` 就是浏览器里会拿到的那个 HTML。
 *
 * ## 这里**测不到**的东西（别假装覆盖了）
 *
 * - **点击**：SSR 没有 DOM 事件。「点 English 之后整个界面换成英文」靠
 *   `applyLocaleChoice("en")` 后重新渲染来逼近 —— 那验证的是 `t()` 这条
 *   响应式链路，不是 ToggleGroup 的 `onValueChange` 接线。
 * - **刷新后仍是英文**：快通道的 mock adapter 是**内存态，刷新即失效**
 *   （`mock-adapter.ts:91` 明写了），所以这条在浏览器里**物理上验不了**，
 *   只能在真机 Tauri 里验。
 */

import { afterEach, describe, expect, it } from "vitest";
import { render } from "svelte/server";
import { applyLocaleChoice, LOCALE_SYSTEM } from "$lib/i18n/index.svelte";
import AppearanceSection from "./AppearanceSection.svelte";

/** 渲染一次，拿到 HTML 字符串（跟浏览器里那坨同源） */
function html(): string {
  return render(AppearanceSection).body;
}

afterEach(() => {
  // ⚠️ i18n 的当前语言是**模块级** state，用例之间会串
  applyLocaleChoice(LOCALE_SYSTEM, "zh-CN");
});

describe("语言卡渲染", () => {
  it("三项都在：跟随系统 / 中文 / English", () => {
    const h = html();
    expect(h).toContain('data-locale="system"');
    expect(h).toContain('data-locale="zh"');
    expect(h).toContain('data-locale="en"');
  });

  it("顺序是 跟随系统 → 中文 → English（跟 LOCALE_CHOICES 一致）", () => {
    const h = html();
    const order = ['data-locale="system"', 'data-locale="zh"', 'data-locale="en"'].map(
      (s) => h.indexOf(s),
    );
    expect(order.every((i) => i >= 0)).toBe(true);
    expect(order).toEqual([...order].sort((a, b) => a - b));
  });

  it("语言名**不翻译** —— 两份文案表里同值，所以中英文界面都能找到对方", () => {
    // 中文界面：English 那一项写的还是 "English"
    expect(html()).toContain(">English<");
    // 英文界面：中文那一项写的还是 "中文"
    applyLocaleChoice("en", "en-US");
    expect(html()).toContain(">中文<");
  });

  it("「跟随系统」显示**解析结果**，不是系统标签", () => {
    // 系统语言是我们不支持的 fr ⇒ 兜底中文，界面要显示「当前：中文」
    applyLocaleChoice(LOCALE_SYSTEM, "fr-FR");
    expect(html()).toContain("当前：中文");
  });

  it("「跟随系统」的解析结果会跟着系统语言变", () => {
    applyLocaleChoice(LOCALE_SYSTEM, "en-US");
    // 英文系统 + 跟随系统 ⇒ 界面整体是英文，结果也报 English
    expect(html()).toContain("Now: English");
  });

  /**
   * ⚠️⚠️ **这一条是真机截图抓出来的 bug 的回填闸门**。
   *
   * 上面两条都在 `choice === system` 下写的 —— 那个前提下
   * 「当前生效语言」和「如果选跟随系统会是什么」**恰好重合**，所以
   * 用错函数也照样绿。真机上选了 English 才暴露：“Follow system” 那行
   * 写成了 `Now: English`，而系统其实是中文。
   *
   * 判据：**测一个「假设」时，必须让假设和现状不同** —— 否则测不出区别。
   */
  it("显式选了英文时，「跟随系统」仍报系统的真实结果（不是当前生效语言）", () => {
    applyLocaleChoice("en", "zh-CN");
    const h = html();
    // 界面是英文，所以取 en 表的模板 ⇒ "Now: 中文"（语言名不翻译）
    expect(h).toContain("Now: 中文");
    expect(h).not.toContain("Now: English");
  });

  it("同一个 bug 的中文侧：显式选了中文、系统是英文，「跟随系统」报 English", () => {
    applyLocaleChoice("zh", "en-US");
    expect(html()).toContain("当前：English");
  });
});

describe("切语言真的换掉整个界面的文案（t() 那条链路）", () => {
  it("中文界面里卡片标题是「语言」", () => {
    applyLocaleChoice("zh", "zh-CN");
    expect(html()).toContain("语言");
  });

  it("切到英文后同一张卡标题变 Language", () => {
    applyLocaleChoice("en", "zh-CN");
    const h = html();
    expect(h).toContain("Language");
    expect(h).not.toContain("界面文案");
  });
});
