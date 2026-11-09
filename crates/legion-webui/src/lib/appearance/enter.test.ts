import { describe, expect, it } from "vitest";
import {
  DEFAULT_ENTER_ANIMATION,
  ENTER_ANIMATIONS,
  ENTER_ANIMATION_KEY,
  ENTER_ANIMATION_META,
  enterAnimationClass,
  parseEnterAnimation,
} from "./enter";

// ══════════════════════════════════════════════════════════════
// parseEnterAnimation —— 存储是**外部输入**，必须挡住垃圾值
// ══════════════════════════════════════════════════════════════
describe("parseEnterAnimation", () => {
  it("四个合法值原样返回", () => {
    for (const v of ENTER_ANIMATIONS) {
      expect(parseEnterAnimation(v)).toBe(v);
    }
  });

  it("null / 空串 / undefined 都归默认", () => {
    expect(parseEnterAnimation(null)).toBe(DEFAULT_ENTER_ANIMATION);
    expect(parseEnterAnimation("")).toBe(DEFAULT_ENTER_ANIMATION);
    expect(parseEnterAnimation(undefined)).toBe(DEFAULT_ENTER_ANIMATION);
  });

  /*
   * ⚠️ 这几条是**真的会遇到**的，不是构造的：
   * - 旧版本残留的值（比如以前叫 "fade"）
   * - 用户手改 localStorage
   * - 大小写不一致
   *
   * 判据：**不抛错、不返回 undefined** —— 设置项不该因为一个脏字符串整个挂掉。
   */
  it("垃圾值一律归默认，不抛错", () => {
    expect(parseEnterAnimation("fade")).toBe(DEFAULT_ENTER_ANIMATION);
    expect(parseEnterAnimation("A")).toBe(DEFAULT_ENTER_ANIMATION);
    expect(parseEnterAnimation("a ")).toBe(DEFAULT_ENTER_ANIMATION);
    expect(parseEnterAnimation("null")).toBe(DEFAULT_ENTER_ANIMATION);
    expect(parseEnterAnimation("{}")).toBe(DEFAULT_ENTER_ANIMATION);
  });

  /*
   * ⚠️ **向后兼容**：`"off"` 是带开关那版写进存储的历史值。
   *
   * 老用户升级上来，localStorage 里躺着 `"off"`。它现在不是合法值了，
   * 会走「垃圾值归默认」那条，落到 `a`。
   *
   * 这是**想要的行为** —— 那个值代表的"不要动画"已经不是可选项，
   * 而 `a`（淡入）是最接近"什么都没有"的那个方案。
   *
   * ⚠️ 别为它写特例（比如映射成空 class）—— 那等于把刚砍掉的开关偷偷加回来。
   * 这条测试就是拦住那种"顺手兼容一下"的冲动。
   */
  it('历史值 "off" 归默认（不特殊对待）', () => {
    expect(parseEnterAnimation("off")).toBe(DEFAULT_ENTER_ANIMATION);
    expect(parseEnterAnimation("off")).toBe("a");
  });
});

// ══════════════════════════════════════════════════════════════
// enterAnimationClass
// ══════════════════════════════════════════════════════════════
describe("enterAnimationClass", () => {
  it("四个方案各自给出对应的 class", () => {
    expect(enterAnimationClass("a")).toEqual(["enter-a"]);
    expect(enterAnimationClass("b")).toEqual(["enter-b"]);
    expect(enterAnimationClass("c")).toEqual(["enter-c"]);
    expect(enterAnimationClass("d")).toEqual(["enter-d"]);
  });

  /*
   * ⚠️ **没有 `off` 了**（2026-11-09 煊拍：这个效果不是可以关闭的，
   * 默认就得选一个）。
   *
   * 所以这条断言反过来了 —— 不是"off 返回空数组"，而是
   * **任何合法值都不会返回空数组**（每个方案都真的挂 class）。
   *
   * 同时钉住值域：`off` 已经不在 `ENTER_ANIMATIONS` 里了。
   * 将来如果又有人想加回开关，这两条会红，逼他先想清楚
   * 「关掉会不会把用户选的覆盖掉」那个老问题。
   */
  it("任何合法值都**不会**返回空数组", () => {
    for (const v of ENTER_ANIMATIONS) {
      expect(enterAnimationClass(v).length).toBeGreaterThan(0);
    }
  });

  it("值域里没有 off（效果不可关闭）", () => {
    expect(ENTER_ANIMATIONS as readonly string[]).not.toContain("off");
  });
});

// ══════════════════════════════════════════════════════════════
// 元数据 —— 界面照着它渲染，所以顺序和完整性也算契约
// ══════════════════════════════════════════════════════════════
describe("ENTER_ANIMATION_META", () => {
  it("覆盖四个方案（不含 off —— 它是开关，不是风格）", () => {
    const ids = ENTER_ANIMATION_META.map((m) => m.id);
    expect(ids).toEqual(["a", "b", "c", "d"]);
    expect(ids).not.toContain("off");
  });

  /*
   * ⚠️ 这里**故意不测中文副标题** —— 文案住 i18n（`t().settings.enterAnimA` 等），
   * 这个纯函数模块只管 id + 字母。
   *
   * 第一版我在这里写了 `label: "淡入"`，跟 i18n 里那份成了同一个值的两个事实源，
   * 而且 `check:i18n` 把纯函数模块里的中文报成硬编码 UI 文案（它是对的）。
   */
  it("每条都有字母（稳定标识），且**不带** UI 文案", () => {
    for (const m of ENTER_ANIMATION_META) {
      expect(m.letter).toHaveLength(1);
      // 一个字面量的中文字段都不该有 —— 文案归 i18n
      expect(m).not.toHaveProperty("label");
    }
  });

  it("默认值在元数据里（否则界面上没有一张卡片是选中的）", () => {
    expect(ENTER_ANIMATION_META.map((m) => m.id)).toContain(DEFAULT_ENTER_ANIMATION);
  });
});

// ══════════════════════════════════════════════════════════════
// 存储键 —— 单独一个，不复用主题那个
// ══════════════════════════════════════════════════════════════
describe("存储键", () => {
  it("是 legion.reportEnter（不复用主题的键）", () => {
    expect(ENTER_ANIMATION_KEY).toBe("legion.reportEnter");
    expect(ENTER_ANIMATION_KEY).not.toContain("theme");
  });
});
