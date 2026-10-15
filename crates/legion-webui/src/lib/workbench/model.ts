/**
 * 工作台 / agent 领域模型 —— **纯函数，可 vitest**。
 *
 * 按 AGENTS.md §2.3：业务规则放纯函数，组件只管渲染。
 * （判据：如果一段逻辑只能在浏览器里点着看、写不出单测，它就该被挪出组件。）
 *
 * ⚠️ 例外：`ownerLabel` 会读 `t()`（i18n）—— 它返回的是**文案**。
 * 只有它一个，且不参与状态推导（其余函数仍然纯净）。
 *
 * ## 三条轴
 *
 *   ① agent 有没有工作台  →  state = 'no-wb' | 'has-wb' | 'ownerless'
 *   ② 工作台有没有主理人  →  'ownerless' = 独立式：不挂 agent、没有 ui/message 落点
 *   ③ 右栏收起 / 展开     →  与 ①② **正交**，任何状态都尊重它
 *
 * ## ⚠️ 为什么第 ③ 条必须独立（2026-10-14 踩过）
 *
 * 最初把「收起」塞进 state（`has-wb-collapsed`）→ `no-wb` 不看它 →
 * **收起右栏后切到另一个 agent，右栏又冒出来了**。
 * 教训：正交的维度不要揉进同一个字段，否则它只在部分状态生效。
 *
 * ## ⚠️ 没有"会话"这个东西（2026-10-14）
 *
 * 一个 profile = 一个 agent = 永远同一个会话（见 `lib/managers/types.ts`）。
 * 所以本文件里凡是"切到另一个 X"，说的都是 **agent**，不是 session。
 */

/** 一个工作台（= 一个带 UI 的 MCP App，或一个内建的界面） */
export type Workbench = {
  id: string;
  name: string;
  /** 1-2 字的角标（会话行 / 头部徽章用） */
  badge: string;
  /** 主理人 = 注册给的那个 agent id；`null` = **无主理人** */
  owner: string | null;
  /** 来源条文字（MCP App 标识） */
  src: string;
  /** 内建演示内容（无 `mcp` 时用） */
  demo?: WorkbenchDemo;
  /** 真 MCP App：交给宿主（lib/workbench/host.ts）连接 + 握手 + 喂数据 */
  /**
   * 它作为一个 **MCP App** 的出处（没有 = 内建占位工作台）。
   *
   * ⚠️ 只有 `serverUrl` + `tool` —— View 的 `ui://` 地址是从 `tools/list`
   * **发现**出来的，不在这里手写（曾经有个 `viewUrl`，是夹具期的假替身）。
   */
  mcp?: { serverUrl: string; tool: string };
};

/** 内建演示内容（快通道用；真工作台由 MCP App 自己渲染） */
export type WorkbenchDemo = {
  sub: string;
  stats: { k: string; v: string }[];
  listHead: string;
  rows: { badge: string; tone?: "up" | "down" }[];
  /** 「求帮忙」文案。`null` = 无主理人 → 这个按钮不存在（不是设计选择，是没落点） */
  ask: string | null;
};

/**
 * 一个 agent（= 左侧列表的一行）。
 *
 * ⚠️ **类型定义不在这里** —— 它是前后端共享的形状，住在 `$lib/ipc/contract.ts`
 * （单一事实源）。这里只重导出，免得出现第二份（曾经三份：`Session` /
 * `Agent` / `AgentInstance` 都在说同一个东西）。
 */
import { t } from "$lib/i18n/index.svelte";
import type { Agent } from "$lib/ipc/contract";
export type { Agent };

/** 右栏的内容类型（不含"收起"——那是另一个维度） */
export type ViewState = "has-wb" | "no-wb" | "ownerless";

/** 界面状态（store 持有；纯数据，便于测试） */
export type UiState = {
  activeAgentId: string;
  /** 有工作台时：右栏是否展开（跨会话保持；将来做 per-agent 持久化） */
  wbOpen: boolean;
  /** 没有工作台时：是否展开了「选工作台」面板（默认收起） */
  emptyOpen: boolean;
  /** 无主理人工作台被"独立打开"时的 id（全屏，不挂会话） */
  detachedWbId: string | null;
};

/** 推导结果：组件要渲染的一切 */
export type View = {
  state: ViewState;
  /** 右栏是否收起（收起 = 不渲染，聊天区撑满） */
  collapsed: boolean;
  agent: Agent;
  /** 右栏当前显示的工作台（`no-wb` 时为 null，显示选工作台面板） */
  workbench: Workbench | null;
};

const byId = <T extends { id: string }>(xs: T[], id: string | null) =>
  id === null ? null : (xs.find((x) => x.id === id) ?? null);

/**
 * ⭐ 核心：把「界面状态 + 数据」推导成「要渲染什么」。
 *
 * 三态互斥，优先级：detached（无主理人全屏）> no-wb > has-wb。
 * 「收起」独立计算 —— 切会话时它跟着走，不因状态不同而失效。
 */
export function deriveView(
  ui: UiState,
  agents: Agent[],
  workbenches: Workbench[],
): View {
  const agent = byId(agents, ui.activeAgentId) ?? agents[0];

  // ① 无主理人工作台被独立打开 → 全屏，不挂会话、聊天区让位
  const detached = byId(workbenches, ui.detachedWbId);
  if (detached && detached.owner === null) {
    return { state: "ownerless", collapsed: false, agent, workbench: detached };
  }

  // ② 这个 agent 没有工作台 → 默认收起，点入口才展开「选工作台」
  if (!agent.workbenchId) {
    return { state: "no-wb", collapsed: !ui.emptyOpen, agent, workbench: null };
  }

  // ③ 这个 agent 有工作台 → 随会话走，1:1
  return {
    state: "has-wb",
    collapsed: !ui.wbOpen,
    agent,
    workbench: byId(workbenches, agent.workbenchId),
  };
}

/**
 * 左栏哪个工作台图标该高亮。
 *
 * 无主理人全屏时高亮它自己；否则 = 当前 agent 绑的那个（1:1 ⇒ 选工作台 ≡ 选 agent）。
 */
export function activeWorkbenchId(view: View): string | null {
  return view.state === "ownerless"
    ? (view.workbench?.id ?? null)
    : view.agent.workbenchId;
}

/**
 * 「选工作台」候选 —— 只有**无主理人**的工作台挂得上。
 *
 * 1:1 约束的直接后果：已被占用的不能选（一个 agent 只能主理一个工作台）。
 *
 * ⚠️ 不要在这里拼「挂给谁」的文案 —— 那是**组件**的事。
 * 之前把 agent 名字查表函数传进来，结果拿工作台 id 去查 agent →
 * 界面上出现了「挂给 wb-stock」这种 id（bug）。
 */
export function pickCandidates(workbenches: Workbench[]): Pick[] {
  return workbenches
    .filter((w) => w.owner === null)
    .map((w) => ({ id: w.id, name: w.name, badge: w.badge }));
}

export type Pick = { id: string; name: string; badge: string };

/**
 * 主理人文案（头部 chip 用）。
 *
 * ⚠️ 严格说这返回的是**文案**、属 View 层的东西 —— 但它读的是领域数据
 * （`wb.owner`），放这里比让每个调用方自己拼更不容易写岔。
 * i18n 只是把「这里本来就有一句自然语言」这件事暴露了出来。
 */
export function ownerLabel(wb: Workbench | null, nameOf: (id: string) => string): string {
  if (!wb) return "";
  return wb.owner
    ? t().workbench.claimedBy(nameOf(wb.owner))
    : t().workbench.unclaimed;
}

/** 会话行角标：有工作台显示它的 badge；没有显示 null（渲染成虚线空框） */
export function sessionBadge(a: Agent, workbenches: Workbench[]): string | null {
  return byId(workbenches, a.workbenchId)?.badge ?? null;
}
