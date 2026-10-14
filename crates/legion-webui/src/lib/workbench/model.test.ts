/**
 * 领域模型单测 —— 状态推导是 UI 的"业务规则"，必须能秒级验证。
 *
 * 覆盖三条轴的所有组合（AGENTS.md §2.2 的精神：状态是离散且有限的，就该数得出来）。
 */

import { describe, expect, it } from "vitest";
import {
  activeWorkbenchId,
  deriveView,
  pickCandidates,
  sessionBadge,
  type Agent,
  type UiState,
  type Workbench,
} from "./model";

const WBS: Workbench[] = [
  { id: "w-media", name: "自媒体", badge: "自", owner: "a1", src: "" },
  { id: "w-web", name: "网页", badge: "网", owner: "a2", src: "" },
  { id: "w-stock", name: "股票", badge: "股", owner: null, src: "" },
];

const AGENTS: Agent[] = [
  { id: "a1", name: "阿呆", avatar: "呆", preview: "", workbenchId: "w-media" },
  { id: "a2", name: "er", avatar: "er", preview: "", workbenchId: "w-web" },
  { id: "a3", name: "小月", avatar: "月", preview: "", workbenchId: null },
];

const ui = (p: Partial<UiState> = {}): UiState => ({
  activeAgentId: "a1",
  wbOpen: true,
  emptyOpen: false,
  detachedWbId: null,
  ...p,
});

describe("deriveView —— 三态推导", () => {
  it("agent 有工作台 → has-wb，右栏就是它（1:1）", () => {
    const v = deriveView(ui(), AGENTS, WBS);
    expect(v.state).toBe("has-wb");
    expect(v.workbench?.id).toBe("w-media");
    expect(v.collapsed).toBe(false);
  });

  it("agent 没工作台 → no-wb，默认收起（不占位）", () => {
    const v = deriveView(ui({ activeAgentId: "a3" }), AGENTS, WBS);
    expect(v.state).toBe("no-wb");
    expect(v.workbench).toBeNull();
    expect(v.collapsed).toBe(true); // ⭐ 默认不占半屏
  });

  it("agent 没工作台 + 点了入口 → 展开选工作台面板", () => {
    const v = deriveView(ui({ activeAgentId: "a3", emptyOpen: true }), AGENTS, WBS);
    expect(v.state).toBe("no-wb");
    expect(v.collapsed).toBe(false);
  });

  it("无主理人工作台被独立打开 → ownerless，独立于会话状态", () => {
    // 哪怕当前会话（a1）自己有工作台，点开无主理人的仍是"独立式"
    const v = deriveView(ui({ detachedWbId: "w-stock" }), AGENTS, WBS);
    expect(v.state).toBe("ownerless");
    expect(v.workbench?.id).toBe("w-stock");
    expect(v.collapsed).toBe(false);
  });

  it("detached 指向一个**有主理人**的工作台 → 不成立，回落正常推导", () => {
    // 防御：有主理人的工作台不该走"独立式"（它随会话走）
    const v = deriveView(ui({ detachedWbId: "w-media" }), AGENTS, WBS);
    expect(v.state).toBe("has-wb");
  });
});

describe("「收起」与内容类型正交（踩过的坑）", () => {
  it("has-wb 收起 → collapsed", () => {
    expect(deriveView(ui({ wbOpen: false }), AGENTS, WBS).collapsed).toBe(true);
  });

  it("⭐ 收起是独立维度：切到另一个 no-wb 会话，仍保持收起", () => {
    // 曾经的 bug：把"收起"塞进 state → no-wb 不看它 → 切过去右栏又冒出来了
    const v = deriveView(ui({ activeAgentId: "a3", emptyOpen: false }), AGENTS, WBS);
    expect(v.collapsed).toBe(true);
  });

  it("ownerless 不受 wbOpen 影响（它是全屏独立态）", () => {
    const v = deriveView(
      ui({ wbOpen: false, detachedWbId: "w-stock" }),
      AGENTS,
      WBS,
    );
    expect(v.collapsed).toBe(false);
  });
});

describe("activeWorkbenchId —— 左栏高亮", () => {
  it("常规：= 当前 agent 绑的那个（1:1 ⇒ 选工作台 ≡ 选 agent）", () => {
    expect(activeWorkbenchId(deriveView(ui(), AGENTS, WBS))).toBe("w-media");
  });
  it("无主理人全屏：高亮它自己", () => {
    const v = deriveView(ui({ detachedWbId: "w-stock" }), AGENTS, WBS);
    expect(activeWorkbenchId(v)).toBe("w-stock");
  });
  it("agent 没工作台：不高亮任何工作台", () => {
    const v = deriveView(ui({ activeAgentId: "a3" }), AGENTS, WBS);
    expect(activeWorkbenchId(v)).toBeNull();
  });
});

describe("pickCandidates —— 候选只有无主理人的", () => {
  it("已被占用的工作台不出现在候选里（1:1 约束）", () => {
    const c = pickCandidates(WBS);
    expect(c.map((x) => x.id)).toEqual(["w-stock"]);
  });

  it("⭐ 模型不拼展示文案（踩过：界面显示「挂给 w-stock」这种 id）", () => {
    // 候选的形状只有 id / name / badge —— 没有 sub 之类的文案字段。
    // 文案是组件的事（它才知道当前 agent 叫什么）。
    const c = pickCandidates(WBS);
    expect(Object.keys(c[0]).sort()).toEqual(["badge", "id", "name"]);
    expect(c[0].name).toBe("股票");
  });
});

describe("sessionBadge —— 会话行角标", () => {
  it("有工作台 → 它的 badge", () => {
    expect(sessionBadge(AGENTS[0], WBS)).toBe("自");
  });
  it("没工作台 → null（渲染成虚线空框）", () => {
    expect(sessionBadge(AGENTS[2], WBS)).toBeNull();
  });
});
