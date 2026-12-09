/**
 * `agentLabel` 纯函数单测 —— 格式规则的边界钉死。
 *
 * 这是「改一次全变」的那把尺子：将来谁想动 `Nickname(ID)` 的格式，
 * 必须先动这里的断言，改完所有调用点自动跟上。
 */

import { describe, expect, it } from "vitest";
import { agentLabel } from "./label";

describe("agentLabel —— 统一显示名格式", () => {
  it("有昵称 ⇒ `Nickname(ID)`", () => {
    expect(agentLabel("小拓", "t3")).toBe("小拓(t3)");
    expect(agentLabel("阿呆", "adai")).toBe("阿呆(adai)");
  });

  it("昵称等于 id ⇒ 退化成裸 id（没起昵称，不重复）", () => {
    expect(agentLabel("adai", "adai")).toBe("adai");
    expect(agentLabel("t3", "t3")).toBe("t3");
  });

  it("昵称缺省 / 空 / 全空白 ⇒ 退化成裸 id", () => {
    expect(agentLabel(undefined, "adai")).toBe("adai");
    expect(agentLabel(null, "adai")).toBe("adai");
    expect(agentLabel("", "adai")).toBe("adai");
    expect(agentLabel("   ", "adai")).toBe("adai");
  });

  it("昵称有前后空格但非空 ⇒ 原样拼（不擅自 trim 内容）", () => {
    // trim 只用来判断「是不是全空」，不改写昵称本身 —— 那是用户起的名字
    expect(agentLabel(" 小拓 ", "t3")).toBe(" 小拓 (t3)");
  });

  it("id 恒在括号里，且 nickname 含括号也不影响结构", () => {
    expect(agentLabel("小拓(新)", "t3")).toBe("小拓(新)(t3)");
  });
});
