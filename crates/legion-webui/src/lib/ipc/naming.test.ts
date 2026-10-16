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
