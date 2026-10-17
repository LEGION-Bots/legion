import { describe, expect, it } from "vitest";
import { hasDebug, TOOL_UI, uiFor } from "./registry";

/**
 * 注册表的**契约**测试。
 *
 * ⚠️ 这些测试保护的是"加工具的人不会踩"的几条：
 * - 没登记 ≠ 界面消失（掉通用卡）
 * - 登记了但也可能没有 debug（提示"还没接"）
 * - 组件形状统一（都带 tool + onDone）
 */
describe("tool 界面注册表", () => {
  it("没登记的工具不会消失 —— 返回空对象，走通用卡", () => {
    const ui = uiFor("legion_some_new_tool");
    expect(ui).toEqual({});
    // ⭐ 关键：不是 undefined。调用方不用写 `?.`，少一类空指针。
    expect(ui.card).toBeUndefined();
    expect(ui.debug).toBeUndefined();
  });

  it("登记过的工具拿得到 debug", () => {
    expect(hasDebug("legion_theme")).toBe(true);
    expect(hasDebug("legion_show")).toBe(true);
    expect(uiFor("legion_show").debug).toBeDefined();
  });

  it("没登记的工具 hasDebug = false（界面显示「还没有调试入口」）", () => {
    expect(hasDebug("legion_some_new_tool")).toBe(false);
  });

  it("两个已有工具都**没有专属 card** —— 通用卡够用", () => {
    // ⚠️ 这条是**设计证据**，不是巧合：
    //    如果哪天有人给它们加了 card，这条会红 —— 那时该问一句
    //    "真的需要专属卡，还是通用卡该改？"
    expect(uiFor("legion_theme").card).toBeUndefined();
    expect(uiFor("legion_show").card).toBeUndefined();
  });

  it("注册表里每条登记都至少做了一件事（空登记 = 白写）", () => {
    for (const [name, ui] of Object.entries(TOOL_UI)) {
      expect(
        ui.card || ui.debug,
        `${name} 登记了但既没 card 也没 debug —— 删掉这行，或补一个`,
      ).toBeTruthy();
    }
  });
});
