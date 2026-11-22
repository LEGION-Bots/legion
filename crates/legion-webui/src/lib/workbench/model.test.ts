/**
 * 领域模型单测 —— 状态推导是 UI 的"业务规则"，必须能秒级验证。
 *
 * ## 2026-11-22 重写（#239 第一版第三节「blank 是 tab 的状态」）
 *
 * 这一版换掉了 tab 的身份：`openTabs: string[]`（tab 身份 == app id）
 * → `tabs: Tab[]`（tab 有自己的泊位 id）。
 *
 * 所以这一份测试要钉住的是**新结构换来的三件事**（旧结构做不到）：
 *
 *   ① 一个**空白 tab** 能被表示，且可以同时存在多个
 *   ② `blank → app` 是**就地变身**（tab id 不变、数量不变）
 *   ③ 关一个 tab **不误伤同一个 app 的另一个 tab**
 *
 * ⚠️ 每一条都写成「用旧实现会红」的形式 —— 见各条的注释。
 */

import { describe, expect, it } from "vitest";
import {
  appOfTab,
  attachmentDelta,
  blankTab,
  closeTabById,
  deriveView,
  openAppInTab,
  openCandidates,
  openCount,
  orderTabs,
  pinnedBadges,
  togglePinOf,
  type Agent,
  type Tab,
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

/** 一个开着 app 的 tab */
const appTab = (id: string, appId: string, pinned = false): Tab =>
  pinned ? { id, target: { kind: "app", appId }, pinned } : { id, target: { kind: "app", appId } };

const ui = (p: Partial<UiState> = {}): UiState => ({
  activeAgentId: "a1",
  wbOpen: true,
  tabs: {
    a1: [appTab("t1", "w-media")],
    a2: [appTab("t2", "w-web", true)],
    a3: [],
  },
  activeTabByAgent: { a1: null, a2: null, a3: null },
  ...p,
});

// ─────────────────────────────────────────────────────────────
// ⭐ 本轮修订的核心：blank 是一个 tab 的状态
// ─────────────────────────────────────────────────────────────

describe("⭐ blank tab —— 「没有 tab」和「有一个空白 tab」是两件事", () => {
  it("blankTab() 造出来的 tab 存在，target 是 blank", () => {
    const t = blankTab("t9");
    expect(t.id).toBe("t9");
    expect(t.target.kind).toBe("blank");
  });

  it("⭐ 会话只开一个空白 tab ⇒ tabs 有一个元素、blank 为 false（不是「栏里没东西」）", () => {
    // 旧模型的表达力：openTabs 为空数组 ⇒ 只能表达「什么都没有」，
    // 于是「点 ＋ 开一个空白 tab」无处落。这条就是那个缺口的钉子。
    const v = deriveView(ui({ tabs: { a1: [blankTab("t1")] } }), AGENTS, WBS);

    expect(v.tabs).toHaveLength(1);
    expect(v.tabs[0].id).toBe("t1");
    // ⚠️ blank 现在表示「栏里一个 tab 都没有」，所以这里是 false
    expect(v.blank).toBe(false);
    // 但里面确实没装 app ⇒ activeApp 为 null（渲染方据此画启动台）
    expect(v.active?.target.kind).toBe("blank");
    expect(v.activeApp).toBeNull();
  });

  it("⭐ 可以有多个空白 tab 并存（各自独立）", () => {
    const v = deriveView(
      ui({ tabs: { a1: [blankTab("t1"), blankTab("t2")] }, activeTabByAgent: { a1: "t2" } }),
      AGENTS,
      WBS,
    );
    expect(v.tabs.map((t) => t.id)).toEqual(["t1", "t2"]);
    expect(v.active?.id).toBe("t2");
  });

  it("一个 tab 都没有 ⇒ blank（这一栏里没东西）", () => {
    const v = deriveView(ui({ activeAgentId: "a3" }), AGENTS, WBS);
    expect(v.blank).toBe(true);
    expect(v.tabs).toEqual([]);
    expect(v.active).toBeNull();
    expect(v.activeApp).toBeNull();
  });
});

describe("⭐ openAppInTab —— 就地变身，不新建 tab", () => {
  it("blank → app：同一个 tab id，数量不变", () => {
    const before = [blankTab("t1")];
    const after = openAppInTab(before, "t1", "w-media");

    expect(after).toHaveLength(1);
    expect(after[0].id).toBe("t1"); // ⭐ id 活过这次变化
    expect(after[0].target).toEqual({ kind: "app", appId: "w-media" });
  });

  it("⭐ 改了之后原数组不被改（不可变更新）", () => {
    const before = [blankTab("t1")];
    openAppInTab(before, "t1", "w-media");
    expect(before[0].target.kind).toBe("blank");
  });

  it("只改指定的那个 tab，别的 tab 不动", () => {
    const before = [blankTab("t1"), appTab("t2", "w-web")];
    const after = openAppInTab(before, "t1", "w-media");
    expect(after[1]).toEqual(before[1]);
  });

  it("target 不存在的 tab id ⇒ 原样返回（不崩、不新建）", () => {
    const before = [blankTab("t1")];
    expect(openAppInTab(before, "nope", "w-media")).toEqual(before);
  });
});

describe("⭐ closeTabById —— 关一个，不误伤同一个 app 的另一个", () => {
  it("同一个 app 开了两个 tab，关掉一个 → 另一个还在", () => {
    // ⚠️ 这条用旧实现（filter(t => t !== appId)）必红：
    //    旧结构里 tab 身份就是 app id，两个「同一个 app 的 tab」根本表示不出来，
    //    而一旦能表示，按 app id 过滤就会一次关掉两个。
    const tabs = [appTab("t1", "w-media"), appTab("t2", "w-media")];
    const after = closeTabById(tabs, "t1");

    expect(after).toHaveLength(1);
    expect(after[0].id).toBe("t2");
    expect(after[0].target).toEqual({ kind: "app", appId: "w-media" });
  });

  it("关掉最后一个 ⇒ 空数组（调用方据此收起栏）", () => {
    expect(closeTabById([blankTab("t1")], "t1")).toEqual([]);
  });

  it("pin 跟着消失（pin 就在那个 tab 上）", () => {
    const after = closeTabById([appTab("t1", "w-media", true)], "t1");
    expect(after).toEqual([]);
  });

  it("关不存在的 id ⇒ 原样返回", () => {
    const tabs = [blankTab("t1")];
    expect(closeTabById(tabs, "nope")).toEqual(tabs);
  });
});

describe("⭐ attachmentDelta —— MCP 连接按 app 引用计数（判据③）", () => {
  it("0 → 1 个 tab ⇒ attach", () => {
    expect(attachmentDelta([], [appTab("t1", "w-media")], "w-media")).toBe("attach");
  });

  it("⭐ 1 → 2 个 tab ⇒ null（同一个 server 不挂两遍）", () => {
    expect(
      attachmentDelta(
        [appTab("t1", "w-media")],
        [appTab("t1", "w-media"), appTab("t2", "w-media")],
        "w-media",
      ),
    ).toBeNull();
  });

  it("⭐ 2 → 1 个 tab ⇒ null（关一个不能把另一个的界面断掉）", () => {
    expect(
      attachmentDelta(
        [appTab("t1", "w-media"), appTab("t2", "w-media")],
        [appTab("t2", "w-media")],
        "w-media",
      ),
    ).toBeNull();
  });

  it("1 → 0 个 tab ⇒ detach", () => {
    expect(attachmentDelta([appTab("t1", "w-media")], [], "w-media")).toBe("detach");
  });

  it("2 → 0 个 tab ⇒ detach", () => {
    expect(
      attachmentDelta([appTab("t1", "w-media"), appTab("t2", "w-media")], [], "w-media"),
    ).toBe("detach");
  });

  it("blank tab 不参与计数（打开/关掉空白 tab 不发 IPC）", () => {
    expect(attachmentDelta([], [blankTab("t1")], "w-media")).toBeNull();
    expect(attachmentDelta([blankTab("t1")], [], "w-media")).toBeNull();
  });

  it("换的是**别的** app ⇒ 与这个 app 无关，null", () => {
    expect(attachmentDelta([appTab("t1", "w-web")], [appTab("t1", "w-web")], "w-media")).toBeNull();
  });
});

describe("openCount", () => {
  it("数的是 app tab，blank 不算", () => {
    expect(openCount([appTab("t1", "w-media"), blankTab("t2"), appTab("t3", "w-media")], "w-media")).toBe(2);
    expect(openCount([blankTab("t1")], "w-media")).toBe(0);
  });
});

// ─────────────────────────────────────────────────────────────
// pin / 顺序
// ─────────────────────────────────────────────────────────────

describe("orderTabs —— pin 的排在前面", () => {
  it("pin 的提前，其余保持打开顺序", () => {
    const tabs = [appTab("t1", "a"), appTab("t2", "b"), appTab("t3", "c", true)];
    expect(orderTabs(tabs).map((t) => t.id)).toEqual(["t3", "t1", "t2"]);
  });

  it("多个 pin：pin 区内部**按打开顺序**（pin 一个不会让其他 tab 跳位置）", () => {
    // 语义选择：pin 区按 `tabs` 的顺序，不按"pin 的先后"。
    // 理由：用户 pin 一个 tab 时，别的 tab 不该跟着动（稳定性 > 新鲜感）。
    const tabs = [appTab("t1", "a", true), appTab("t2", "b"), appTab("t3", "c", true)];
    expect(orderTabs(tabs).map((t) => t.id)).toEqual(["t1", "t3", "t2"]);
  });

  it("没 pin → 原样", () => {
    const tabs = [appTab("t1", "a"), appTab("t2", "b")];
    expect(orderTabs(tabs).map((t) => t.id)).toEqual(["t1", "t2"]);
  });

  it("blank tab 也能被 pin（它就是一个 tab）", () => {
    const tabs = [appTab("t1", "a"), blankTab("t2")];
    const pinned = togglePinOf(tabs, "t2");
    expect(orderTabs(pinned).map((t) => t.id)).toEqual(["t2", "t1"]);
  });
});

describe("togglePinOf —— 按泊位 id", () => {
  it("pin 再取消，回到原状", () => {
    const tabs = [appTab("t1", "a")];
    const once = togglePinOf(tabs, "t1");
    expect(once[0].pinned).toBe(true);
    expect(togglePinOf(once, "t1")[0].pinned).toBe(false);
  });

  it("不存在的 id ⇒ 原样", () => {
    const tabs = [appTab("t1", "a")];
    expect(togglePinOf(tabs, "nope")).toEqual(tabs);
  });
});

// ─────────────────────────────────────────────────────────────
// 解析 / 推导
// ─────────────────────────────────────────────────────────────

describe("appOfTab —— 从 tab 解析出 app", () => {
  it("装着 app 的 tab → 解出 Workbench", () => {
    expect(appOfTab(appTab("t1", "w-web"), WBS)?.name).toBe("网页");
  });

  it("blank tab → null", () => {
    expect(appOfTab(blankTab("t1"), WBS)).toBeNull();
  });

  it("⚠️ 目录里没有这个 app → null（不编一个出来：可能已被卸载）", () => {
    expect(appOfTab(appTab("t1", "w-gone"), WBS)).toBeNull();
  });
});

describe("deriveView —— 会话持有 tab", () => {
  it("开着一个 app tab → 正常渲染，不是 blank", () => {
    const v = deriveView(ui(), AGENTS, WBS);
    expect(v.tabs.map((t) => t.id)).toEqual(["t1"]);
    expect(v.active?.id).toBe("t1");
    expect(v.activeApp?.id).toBe("w-media");
    expect(v.blank).toBe(false);
    expect(v.collapsed).toBe(false);
  });

  it("复数 tab：开三个就渲染三个", () => {
    const v = deriveView(
      ui({
        tabs: {
          a1: [appTab("t1", "w-media"), appTab("t2", "w-web"), appTab("t3", "w-stock")],
        },
      }),
      AGENTS,
      WBS,
    );
    expect(v.tabs.map((t) => t.target.kind === "app" && t.target.appId)).toEqual([
      "w-media",
      "w-web",
      "w-stock",
    ]);
  });

  it("激活的 tab 被关掉了 → 回落到第一个（不崩）", () => {
    const v = deriveView(
      ui({
        tabs: { a1: [appTab("t1", "w-media"), appTab("t2", "w-web")] },
        activeTabByAgent: { a1: "tGone" },
      }),
      AGENTS,
      WBS,
    );
    expect(v.active?.id).toBe("t1");
  });

  it("pin 的 tab 排在前面（顺序由 orderTabs 归一，组件不自己排）", () => {
    const v = deriveView(
      ui({
        tabs: { a1: [appTab("t1", "w-media"), appTab("t2", "w-web", true)] },
        activeTabByAgent: { a1: "t1" },
      }),
      AGENTS,
      WBS,
    );
    expect(v.tabs.map((t) => t.id)).toEqual(["t2", "t1"]);
    // active 按 id 认，不因排序改变 —— active 仍是 t1
    expect(v.active?.id).toBe("t1");
  });

  it("⚠️ 没有 agent（profiles 目录为空）⇒ 空视图，不崩", () => {
    const v = deriveView(ui(), [], WBS);
    expect(v.agent).toBeNull();
    expect(v.tabs).toEqual([]);
    expect(v.active).toBeNull();
    expect(v.activeApp).toBeNull();
    expect(v.blank).toBe(true);
  });
});

describe("⭐「收起」与内容正交（踩过的坑，新模型下必须仍然成立）", () => {
  it("有 tab 时收起 → collapsed", () => {
    expect(deriveView(ui({ wbOpen: false }), AGENTS, WBS).collapsed).toBe(true);
  });

  it("⭐ 收起是独立维度：切到另一个（空栏的）会话，仍保持收起", () => {
    // 曾经的 bug：把"收起"塞进 state → 某一态不看它 → 切过去右栏又冒出来了
    const v = deriveView(ui({ activeAgentId: "a3", wbOpen: false }), AGENTS, WBS);
    expect(v.collapsed).toBe(true);
    expect(v.blank).toBe(true); // 收起了，但栏里确实没有 tab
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

describe("openCandidates —— 能开的是「还没开着的 app」", () => {
  it("已开着的不出现在候选里", () => {
    expect(openCandidates([appTab("t1", "w-media")], WBS).map((w) => w.id)).toEqual([
      "w-web",
      "w-stock",
    ]);
  });

  it("⭐ blank tab 不占任何 app —— 开着一个空白 tab 时，所有 app 都还在候选里", () => {
    // 旧结构下这条没有意义（blank 不存在）。现在的判据：
    // 启动台要列「全部可打开的」，而空白 tab 是个空泊位，不该让谁消失。
    expect(openCandidates([blankTab("t1")], WBS).map((w) => w.id)).toEqual([
      "w-media",
      "w-web",
      "w-stock",
    ]);
  });

  it("⭐ 没有「已被占用」这回事了（旧 1:1 约束已废）—— 别的 agent 开着的，我照样能开", () => {
    expect(openCandidates([appTab("t1", "w-media")], WBS).map((w) => w.id)).toContain("w-web");
  });
});
