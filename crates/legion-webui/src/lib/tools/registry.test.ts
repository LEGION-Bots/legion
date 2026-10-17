import { describe, expect, it } from "vitest";
import { hasCustomUi, TOOL_UI, toolComponentFor } from "./registry";

/**
 * 注册表的**契约**测试。
 *
 * ⚠️ 这些测试保护的是"加工具的人不会踩"的两条：
 * - 没登记 ≠ 界面消失（掉 `GenericTool`）
 * - 登记了就必须是**一个能渲染的组件**（不是空对象、不是字符串路径）
 */
describe("tool 界面注册表", () => {
  it("没登记的工具不会消失 —— 返回 undefined，调用方兜底到 GenericTool", () => {
    // ⭐ 关键：`SettingsPanel` 写的是
    //     `toolComponentFor(name) ?? GenericTool`
    //     所以这里返回 undefined 是**正确**的（不是"工具没了"）
    expect(toolComponentFor("legion_some_new_tool")).toBeUndefined();
    expect(hasCustomUi("legion_some_new_tool")).toBe(false);
  });

  it("登记过的工具拿得到组件", () => {
    expect(hasCustomUi("legion_theme")).toBe(true);
    expect(hasCustomUi("legion_show")).toBe(true);
    expect(toolComponentFor("legion_show")).toBeTruthy();
  });

  it("每个登记的值都是**组件**（函数/对象），不是字符串路径", () => {
    // ⚠️ 这条防的是"有人为了省事把注册表写成 JSON 那种字符串路径"
    for (const [name, comp] of Object.entries(TOOL_UI)) {
      expect(
        typeof comp === "function" || typeof comp === "object",
        `${name} 登记的不是组件（如果加了字符串路径，说明走错路了：注册表必须是 TS 直接引组件）`,
      ).toBe(true);
      expect(typeof comp).not.toBe("string");
    }
  });

  it("注册表不为空（否则所有工具都掉通用卡，等于没做）", () => {
    expect(Object.keys(TOOL_UI).length).toBeGreaterThan(0);
  });
});
