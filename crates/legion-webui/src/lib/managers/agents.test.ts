/**
 * `agents.labelOf(id)` 单测 —— 验证「统一出口」接线正确。
 *
 * 纯函数 `agentLabel` 的格式边界在 `agent/label.test.ts` 单测；
 * 这里只钉接线：manager 把注入的 nickname 喂给纯函数，得到 `Nickname(ID)`。
 */

import { describe, expect, it } from "vitest";
import { createAgentManager } from "./agents";

function managerWith(nicknames: Record<string, string | undefined>) {
  return createAgentManager({
    instances: () => [],
    previewOf: () => "",
    tabsOf: () => [],
    nicknameOf: (id) => nicknames[id],
  });
}

describe("agents.labelOf —— agent 显示名统一出口", () => {
  it("有 nickname ⇒ `Nickname(ID)`", () => {
    const m = managerWith({ t3: "小拓", adai: "阿呆" });
    expect(m.labelOf("t3")).toBe("小拓(t3)");
    expect(m.labelOf("adai")).toBe("阿呆(adai)");
  });

  it("没 nickname / roster 里没有 ⇒ 裸 id（agent 已删 / 没起昵称，都是真实状态）", () => {
    const m = managerWith({ t3: "小拓", plain: undefined });
    expect(m.labelOf("plain")).toBe("plain");
    expect(m.labelOf("ghost")).toBe("ghost"); // 从没出现过
  });

  it("nickname === id ⇒ 裸 id（不重复成 id(id)）", () => {
    const m = managerWith({ adai: "adai" });
    expect(m.labelOf("adai")).toBe("adai");
  });

  it("⚠️ 用的是注入的 nickname，不是 list() 那条被合并丢的 name", () => {
    // 这条防回退：谁要是把 labelOf 改成读 instances().name，就丢了 nickname
    const m = managerWith({ t3: "小拓" });
    expect(m.labelOf("t3")).toBe("小拓(t3)");
    expect(m.labelOf("t3")).not.toBe("t3");
  });
});
