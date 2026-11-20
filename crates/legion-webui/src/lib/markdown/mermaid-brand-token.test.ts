import { describe, expect, it } from "vitest";
import { MERMAID_BRAND_TOKEN } from "./mermaid-figure";
import FIGURE_SRC from "./mermaid-figure.ts?raw";
import BUTTON_SRC from "../components/ui/button/button.svelte?raw";

/**
 * #733 回归：mermaid 图的品牌色读错了 token。
 *
 * ## 事故
 *
 * 2026-11-20 的 #733 把品牌橙从 `--accent` 搬到 `--primary`（对齐 shadcn 词表）。
 * `mermaid-figure.ts` 里那句 `readVar(host, "--accent")` 没被改到 ——
 * 于是节点描边、连线、16% 填充全部从暖橙变成**悬停灰**。
 *
 * 用户一眼看出「mermaid 的样式被动了」，而当时一切都还是绿的。
 *
 * ## 为什么这块能一路躲过所有守卫（这是本文件存在的全部理由）
 *
 * | 环节 | 为什么看不见 |
 * |---|---|
 * | 迁移脚本 | 它改的是 `var(--accent)` **CSS 字面量**；这里是**字符串参数** |
 * | ⑤ 未定义变量 | 只认 `var(--x)` 形式；且 `--accent` 一直有定义（只是语义变了） |
 * | vitest | 没装 DOM ⇒ `themeVarsFor()` 整个函数调不到 |
 * | 真机 | 它**不报错**，只是安静地换了个颜色 |
 *
 * ⇒ 闸门全绿、测试全绿、CI 全绿，事故照样上线。
 *
 * ## 所以这里的判据长什么样
 *
 * 不做「钉死 `--primary` 这个字符串」（那只是同义反复，改的人把测试一起改掉就没了），
 * 而是钉**语义**：mermaid 的品牌色必须和**主按钮的品牌色**同源。
 *
 * 价值在于：哪天品牌色又搬家（比如真的引进 `--brand`），
 * 要么两边一起改（对），要么这条红（提醒你还有第二个消费方）。
 * 「一个事实只有一个来源」在这里被翻译成了一条能红的断言。
 *
 * ⚠️ 用 `?raw` 而不是 `node:fs`：tsconfig 只 include `src`、没装 `@types/node`，
 *    `import "node:fs"` 直接 TS2307（先例见 `mermaid-repair-wiring.test.ts`）。
 */

describe("mermaid 品牌色 token（#733 回归）", () => {
  /**
   * ⚠️ 这条不是凑数。`?raw` 因配错拿到空串时，`toMatch` 全红（好事），
   * 但 `not.toMatch` 会**全绿**（坏事）—— 等于负向判据是假的。
   * 先证明「源码真的读进来了」，后面几条才作数。
   */
  it("源码真的读到了（防 `?raw` 空串让负向断言假绿）", () => {
    expect(FIGURE_SRC.length).toBeGreaterThan(50_000);
    expect(FIGURE_SRC).toContain("function themeVarsFor");
    expect(BUTTON_SRC.length).toBeGreaterThan(500);
    expect(BUTTON_SRC).toContain("bg-primary");
  });

  it("⭐ 和主按钮同源 —— 品牌色的语义就是「主按钮的底色」", () => {
    /**
     * `button.svelte` 的 `default` variant 用 `bg-primary`。
     * 主按钮是这块产品里「品牌色」的定义点 —— mermaid 必须跟它一个来源。
     *
     * ⚠️ 如果哪天这条红了：**先看是不是品牌色又搬家了**，再看 mermaid 该不该跟。
     *    不要为了让测试变绿而改期望值。
     */
    const usesPrimary = /bg-primary(?![\w-])/.test(BUTTON_SRC);
    expect(
      usesPrimary,
      "主按钮不再用 bg-primary 了？那品牌色的定义点变了，mermaid 需要跟着重新对表",
    ).toBe(true);
    expect(MERMAID_BRAND_TOKEN).toBe("--primary");
  });

  it("源码里没有「读 --accent 当品牌色」的写法", () => {
    // 只查字符串参数形式 —— 这个文件里不该出现任何形式读 --accent
    expect(FIGURE_SRC).not.toMatch(/readVar\(\s*\w+\s*,\s*"--accent"/);
    expect(FIGURE_SRC).not.toMatch(/getPropertyValue\(\s*["'`]--accent["'`]\s*\)/);
  });

  it("⭐ 品牌色只从一个地方来 —— 不允许旁路手写字面量", () => {
    /**
     * 事故的另一半是「同一个事实两个来源」：token 改了，读的人没改。
     * 这里断言 `themeVarsFor()` 里读品牌色的那一处用的是常量，不是字符串。
     *
     * 这是「结构式 > 判断式」：不靠人记得，靠形状上只有一条路。
     */
    const readBrand = /readVar\(\s*host\s*,\s*([^,]+),/g;
    const names = [...FIGURE_SRC.matchAll(readBrand)].map((m) => m[1].trim());
    // 4 处：--card / --text-1 / --text-3 / 品牌色
    expect(names.length).toBe(4);
    expect(names).toContain("MERMAID_BRAND_TOKEN");
    expect(names).not.toContain('"--primary"');
  });

  it("常量本身是 CSS 变量名，不是颜色值", () => {
    // 防一类低级错：哪天有人把常量改成 "#f5a524" 让测试变绿，
    // 那就变成硬编码色值 —— 主题切换立刻失效
    expect(MERMAID_BRAND_TOKEN.startsWith("--")).toBe(true);
    expect(MERMAID_BRAND_TOKEN).not.toMatch(/^#|rgb|oklch|hsl/);
  });
});
