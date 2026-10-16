/**
 * 领域模型单测 —— 状态推导是 UI 的"业务规则"，必须能秒级验证。
 *
 * 覆盖 2026-10-16 新模型的两条轴（"会话开了哪些 tab" × "收起/展开"）的所有组合。
 */

import { describe, expect, it } from "vitest";
import {
  deriveView,
  openCandidates,
  orderTabs,
  pinnedBadges,
  type Agent,
  type UiState,
  type Workbench,
} from "./model";

const WBS: Workbench[] = [
  { id: "w-media", name: "自媒体", badge: "自", src: "" },
  { id: "w-web", name: "网页", badge: "网", src: "" },
  { id: "w-stock", name: "股票", badge: "股", src: "" },
];

const AGENTS: Agent[] = [
  { id: "a1", name: "阿呆", avatar: "呆", preview: "", openTabs: ["w-media"], pinnedTabs: [] },
  { id: "a2", name: "er", avatar: "er", preview: "", openTabs: ["w-web"], pinnedTabs: ["w-web"] },
  { id: "a3", name: "小月", avatar: "月", preview: "", openTabs: [], pinnedTabs: [] },
];

const ui = (p: Partial<UiState> = {}): UiState => ({
  activeAgentId: "a1",
  wbOpen: true,
  openTabs: { a1: ["w-media"], a2: ["w-web"], a3: [] },
  pinnedTabs: { a1: [], a2: ["w-web"], a3: [] },
  activeTabByAgent: { a1: null, a2: null, a3: null },
  ...p,
});

describe("deriveView —— 会话持有工作台 tab", () => {
  it("开着一个 tab → 渲染它，不是 blank", () => {
    const v = deriveView(ui(), AGENTS, WBS);
    expect(v.tabs.map((t) => t.id)).toEqual(["w-media"]);
    expect(v.active?.id).toBe("w-media");
    expect(v.blank).toBe(false);
    expect(v.collapsed).toBe(false);
  });

  it("⭐ 会话没开任何工作台 → blank（右侧给欢迎页去开）", () => {
    const v = deriveView(ui({ activeAgentId: "a3" }), AGENTS, WBS);
    expect(v.blank).toBe(true);
    expect(v.tabs).toEqual([]);
    expect(v.active).toBeNull();
  });

  it("复数 tab：开三个就渲染三个（旧模型做不到）", () => {
    const v = deriveView(
      ui({ openTabs: { a1: ["w-media", "w-web", "w-stock"] } }),
      AGENTS,
      WBS,
    );
    expect(v.tabs.map((t) => t.id)).toEqual(["w-media", "w-web", "w-stock"]);
    expect(v.blank).toBe(false);
  });

  it("激活的 tab 被关掉了 → 回落到第一个（不崩）", () => {
    const v = deriveView(
      ui({
        openTabs: { a1: ["w-media", "w-web"] },
        activeTabByAgent: { a1: "w-stock" }, // 已经不开了
      }),
      AGENTS,
      WBS,
    );
    expect(v.active?.id).toBe("w-media");
  });
});

describe("orderTabs —— pin 的排在前面", () => {
  it("pin 的提前，其余保持打开顺序", () => {
    expect(orderTabs(["a", "b", "c"], ["c"])).toEqual(["c", "a", "b"]);
  });

  it("多个 pin：pin 区内部**按打开顺序**（pin 一个不会让其他 tab 跳位置）", () => {
    // 语义选择：pin 区按 `open` 的顺序，不按"pin 的先后"。
    // 理由：用户 pin 一个 tab 时，别的 tab 不该跟着动（稳定性 > 新鲜感）。
    expect(orderTabs(["a", "b", "c"], ["c", "a"])).toEqual(["a", "c", "b"]);
  });

  it("没 pin → 原样", () => {
    expect(orderTabs(["a", "b"], [])).toEqual(["a", "b"]);
  });
});

describe("⭐「收起」与内容正交（踩过的坑，新模型下必须仍然成立）", () => {
  it("有 tab 时收起 → collapsed", () => {
    expect(deriveView(ui({ wbOpen: false }), AGENTS, WBS).collapsed).toBe(true);
  });

  it("⭐ 收起是独立维度：切到另一个（blank 的）会话，仍保持收起", () => {
    // 曾经的 bug：把"收起"塞进 state → 某一态不看它 → 切过去右栏又冒出来了
    const v = deriveView(ui({ activeAgentId: "a3", wbOpen: false }), AGENTS, WBS);
    expect(v.collapsed).toBe(true);
    expect(v.blank).toBe(true); // 收起了，但内容仍然是 blank 态
  });
});

describe("pinnedBadges —— 会话行右侧的招牌", () => {
  it("只看 pin 的（不是所有打开的）", () => {
    expect(pinnedBadges(AGENTS[1], WBS)).toEqual(["网"]);
  });

  it("打开了但没 pin → 空（那一行不显示招牌）", () => {
    expect(pinnedBadges(AGENTS[0], WBS)).toEqual([]);
  });

  it("没开任何工作台 → 空", () => {
    expect(pinnedBadges(AGENTS[2], WBS)).toEqual([]);
  });
});

describe("openCandidates —— 能开的是「还没开着的」", () => {
  it("已开着的不出现在候选里", () => {
    expect(openCandidates(["w-media"], WBS).map((w) => w.id)).toEqual([
      "w-web",
      "w-stock",
    ]);
  });

  it("⭐ 没有「已被占用」这回事了（旧 1:1 约束已废）—— 别的 agent 开着的，我照样能开", () => {
    // er 开着 w-web，但阿呆的候选里它仍然在
    expect(openCandidates(["w-media"], WBS).map((w) => w.id)).toContain("w-web");
  });
});
