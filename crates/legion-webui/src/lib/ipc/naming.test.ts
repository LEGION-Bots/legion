import { describe, expect, it } from "vitest";
import { toSnake } from "./naming";

describe("命令名翻译（camelCase → snake_case）", () => {
  it("⭐ 单词名不变（`greet` —— 就是它躲过了这个坑）", () => {
    expect(toSnake("greet")).toBe("greet");
  });

  it("camelCase → snake_case（契约里现在这几条）", () => {
    expect(toSnake("getVersion")).toBe("get_version");
    expect(toSnake("listAgents")).toBe("list_agents");
    expect(toSnake("listPlatformTools")).toBe("list_platform_tools");
    expect(toSnake("sendMessage")).toBe("send_message");
    expect(toSnake("getMessages")).toBe("get_messages");
  });

  it("连续大写（缩写）逐个大写字母前加下划线", () => {
    // ⚠️ 不是"智能"的（不会把 `HTTPServer` 认成一个词）——
    // 但我们的命令名都是普通 camelCase，够用。
    // 真要用缩写就别起这种名（Rust 侧也会是 `h_t_t_p_server`，本来就怪）。
    expect(toSnake("getURL")).toBe("get_u_r_l");
  });

  it("已经是 snake_case 的**原样返回**（幂等）", () => {
    expect(toSnake("list_agents")).toBe("list_agents");
  });

  it("幂等：转两次跟转一次一样", () => {
    for (const n of ["greet", "listAgents", "listPlatformTools"]) {
      expect(toSnake(toSnake(n))).toBe(toSnake(n));
    }
  });

  it("空串不炸", () => {
    expect(toSnake("")).toBe("");
  });
});

describe("参数名 —— ⚠️ **不转**（2026-10-19 定案，推翻了旧结论）", () => {
  /**
   * ## 旧结论错在哪
   *
   * 曾经以为「Tauri 2 不转参数名，前端必须手动转成 snake_case」。
   * 实测证明是反的：
   *
   * > `#[tauri::command]` 生成的 wrapper 带 `rename_all = "camelCase"`，
   * > 前端传 camelCase 才对。要 snake_case 得显式
   * > `#[tauri::command(rename_all = "snake_case")]`。
   *
   * ## 为什么错了一年才被发现
   *
   * 项目里几乎所有参数都是**单词**（`id` / `name` / `view` / `query` / `input`），
   * 单词的 camelCase 和 snake_case 一模一样 ⇒ 转不转都对。
   *
   * 直到 `moveTodoList(id, groupId)` —— **第一个双词参数**。
   *
   * ## 为什么它错得毫无声息（最坑）
   *
   * Rust 是 `group_id: Option<String>`。key 对不上 ⇒ Tauri 当没传 ⇒ `None`。
   * 而 `None` 在我们的语义里是**合法的**（"移到未分组"）⇒
   * **不报错、返回 ok:true、写错数据**。
   *
   * ## 这个文件为什么没有"真正的"测试
   *
   * 因为在验证的是**一个被删掉的函数**（`toSnakeArgs`）。
   * 最有力的保证是**它不存在**：谁再 import 它，TS 编译期就报错。
   *
   * ⇒ 下面这几条只是把"雷区在哪"写下来，防止下一个人凭直觉又加回转换。
   */

  it("单词参数的 camelCase 与 snake_case 相同 —— 这就是坑藏了一年的原因", () => {
    for (const k of ["id", "name", "view", "query", "input", "content"]) {
      expect(toSnake(k)).toBe(k);
    }
  });

  it("⭐ 双词参数是唯一的雷区：改了名 Tauri 就静默收不到", () => {
    // groupId / listId / includeDone 这类，**必须原样传 camelCase**
    expect(toSnake("groupId")).toBe("group_id"); // ← 转了就是这个 bug
    expect(toSnake("groupId")).not.toBe("groupId");
  });
});
