import { describe, expect, it } from "vitest";
import {
  hasCustomUi,
  TOOL_UI,
  TOOL_GROUP_ORDER,
  toolComponentFor,
  toolGroupFor,
} from "./registry";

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

/**
 * 分组的**契约**（2026-11-12，#410 第 3 节）。
 *
 * ⚠️ 这些测试保护的是「加平台工具不会把界面搞坏」：
 * - 没登记的工具 **不会消失**（落「其他」组）
 * - 每个工具**恰好**属于一个组（不能既 present 又 self）
 * - 9 个 todo 靠**前缀**分，不是逐个登记（否则加第 10 个 todo 就漏）
 */
describe("平台工具分组", () => {
  /** 当前 PlatformToolset 里的 18 个（跟 core 对齐，加工具时这里会红 —— 那是提醒） */
  const REAL_TOOLS = [
    "legion_show",
    "legion_vision",
    // #855：平台工具里第一个「调一次就花钱」的 —— 单开一组
    "legion-websearch",
    "legion_account",
    "legion_audit",
    "legion_audit_detail",
    "legion_audit_dump",
    "legion_chat_dump",
    "legion_todo_list",
    "legion_todo_my",
    "legion_todo_status",
    "legion_todo_groups",
    "legion_todo_add",
    "legion_todo_update",
    "legion_todo_note",
    "legion_todo_claim",
    "legion_todo_delete",
  ];

  it("没登记的工具落「其他」组 —— 不会消失", () => {
    // ⭐ 这是最重要的一条：加一个 legion_foo，界面会自动多一行（在「其他」里），
    //    而不是静默不见。
    expect(toolGroupFor("legion_some_brand_new_tool")).toBe("other");
    expect(toolGroupFor("")).toBe("other");
    expect(toolGroupFor("完全不像工具名")).toBe("other");
  });

  it("todo 家族靠前缀分 —— 加第 10 个 todo 不用改分组表", () => {
    expect(toolGroupFor("legion_todo_list")).toBe("todo");
    expect(toolGroupFor("legion_todo_my")).toBe("todo");
    // ⭐ 这条是前缀规则的**存在理由**：一个还不存在的 todo 动作
    expect(toolGroupFor("legion_todo_brand_new_action")).toBe("todo");
  });

  it("显式登记的几个各就各位", () => {
    expect(toolGroupFor("legion_show")).toBe("present");
    expect(toolGroupFor("legion_vision")).toBe("present");
    // ⚠️ 联网搜索单开一组（不在 present / self / 其他）—— 因为它会花用户的积分
    expect(toolGroupFor("legion-websearch")).toBe("web");
    expect(toolGroupFor("legion_account")).toBe("self");
    expect(toolGroupFor("legion_audit")).toBe("self");
    // ⚠️ audit_detail 必须以**显式登记**为准，不能被别的规则抢走
    expect(toolGroupFor("legion_audit_detail")).toBe("self");
    // ⚠️ 调档也是「查自己」—— 名字里带 dump 很容易被误归到「其他」
    expect(toolGroupFor("legion_audit_dump")).toBe("self");
    // ⚠️ 聊天记录调档同一个道理（issue #755）
    expect(toolGroupFor("legion_chat_dump")).toBe("self");
  });

  it("18 个真实工具**没有一个**掉进「其他」", () => {
    // 掉进去说明分组表漏了 —— 界面还是能用（其他组会渲染），但分组就白做了
    const ungrouped = REAL_TOOLS.filter((n) => toolGroupFor(n) === "other");
    expect(ungrouped, `这些工具没归类：${ungrouped.join(", ")}`).toEqual([]);
  });

  it("每个工具恰好属于一个组（枚举）", () => {
    const valid = new Set(["present", "web", "self", "todo", "other"]);
    for (const n of REAL_TOOLS) {
      const g = toolGroupFor(n);
      expect(valid.has(g), `${n} 的组 "${g}" 不在 ToolGroup 枚举里`).toBe(true);
    }
  });

  it("组的展示顺序固定 —— 「其他」永远在最后", () => {
    expect(TOOL_GROUP_ORDER).toEqual(["present", "web", "self", "todo", "other"]);
    expect(TOOL_GROUP_ORDER[TOOL_GROUP_ORDER.length - 1]).toBe("other");
  });
});
