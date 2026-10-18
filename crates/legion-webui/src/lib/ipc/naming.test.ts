import { describe, expect, it } from "vitest";
import { toSnake, toSnakeArgs } from "./naming";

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

describe("参数名翻译（camelCase → snake_case）", () => {
  it("⭐ 顶层 key 要转 —— 慢通道实测：Tauri 不转参数名", () => {
    // 漏了这步 ⇒ Rust 的 `list_id: String` 收不到值 ⇒ 命令直接报错
    expect(toSnakeArgs({ listId: "l1", includeDone: true })).toEqual({
      list_id: "l1",
      include_done: true,
    });
  });

  it("单词名参数原样（`view` / `name` / `id`）", () => {
    expect(toSnakeArgs({ view: "all" })).toEqual({ view: "all" });
    expect(toSnakeArgs({ name: "x", id: "y" })).toEqual({ name: "x", id: "y" });
  });

  it("⚠️ **只转顶层，不递归** —— 嵌套对象归 Rust 的 serde rename_all 管", () => {
    // 递归转会把 input.listId 变成 input.list_id，
    // 而 serde 期望的正是 listId ⇒ 反而弄坏
    const args = { input: { content: "x", listId: "l1", dueAt: "2026-10-20" } };
    expect(toSnakeArgs(args)).toEqual({
      input: { content: "x", listId: "l1", dueAt: "2026-10-20" },
    });
  });

  it("值可以是非对象（数组 / 字符串 / null）", () => {
    expect(toSnakeArgs({ someIds: ["a", "b"], noteText: null })).toEqual({
      some_ids: ["a", "b"],
      note_text: null,
    });
  });

  it("空 / 缺省 ⇒ 空对象（不是 undefined）", () => {
    expect(toSnakeArgs({})).toEqual({});
    expect(toSnakeArgs(undefined)).toEqual({});
    expect(toSnakeArgs(null)).toEqual({});
  });

  it("幂等：已经 snake_case 的原样通过", () => {
    expect(toSnakeArgs({ list_id: "l1", include_done: false })).toEqual({
      list_id: "l1",
      include_done: false,
    });
  });
});
