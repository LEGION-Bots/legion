/**
 * 工作台 store —— **薄**：只把纯函数（`.ts`）接到 `$state` 上。
 *
 * 按 AGENTS.md §2.3：
 *   - 状态转移逻辑 → `model.ts`（纯函数，vitest 覆盖）
 *   - 本文件        → 只持有 `$state` + 暴露动作，**不含业务规则**
 *   - 组件          → 从本 store 读，只渲染
 *
 * 用 `.svelte.ts` 是因为 runes 在普通 `.ts` 里无效（Svelte 5 硬约束）。
 */

import {
  activeWorkbenchId,
  deriveView,
  ownerLabel,
  pickCandidates,
  sessionBadge,
  type Agent,
  type UiState,
  type Workbench,
} from "./model";
import { t } from "$lib/i18n/index.svelte";
import { AGENTS, WORKBENCHES } from "./fixtures";

export function createWorkbenchStore() {
  // ---- 原始状态（就这 4 个）----
  let activeAgentId = $state<string>(AGENTS[0].id);
  let wbOpen = $state(true); // 有工作台：右栏展开？
  let emptyOpen = $state(false); // 没工作台：展开了"选工作台"面板？
  let detachedWbId = $state<string | null>(null); // 无主理人全屏

  // ---- 推导（全部来自 model.ts，不是在这里算的）----
  const ui = $derived<UiState>({ activeAgentId, wbOpen, emptyOpen, detachedWbId });
  const view = $derived(deriveView(ui, AGENTS, WORKBENCHES));

  const nameOf = (id: string) => AGENTS.find((a) => a.id === id)?.name ?? id;

  // ---- 动作（组件只调这些）----

  /** 切会话（点会话行） */
  function selectAgent(id: string) {
    activeAgentId = id;
    detachedWbId = null; // 离开无主理人全屏
    emptyOpen = false; // 切到"没工作台"的 agent：默认收起，别一直占着
  }

  /**
   * 聊天头的入口按钮：显示 / 隐藏右栏。
   * 语义按当前状态分：有工作台 = 看它；没工作台 = 展开选工作台。
   */
  function togglePane() {
    if (view.state === "ownerless") return; // 全屏态没有"收起"
    if (view.state === "no-wb") emptyOpen = !emptyOpen;
    else wbOpen = !wbOpen;
  }

  /** 右栏 ✕ —— 一律"隐藏右栏"，位置与语义恒定（不随状态漂移） */
  function hidePane() {
    if (view.state === "ownerless") detachedWbId = null;
    else if (view.state === "no-wb") emptyOpen = false;
    else wbOpen = false;
  }

  /**
   * 点左栏工作台图标。
   * - 有主理人 → 切到它的主理人（1:1 ⇒ 选工作台 ≡ 选 agent）
   * - 无主理人 → 独立打开（全屏，不挂会话）
   */
  function selectWorkbench(wb: Workbench) {
    if (wb.owner) {
      const target = AGENTS.find((a) => a.id === wb.owner);
      if (!target) return;
      activeAgentId = target.id;
      detachedWbId = null;
      wbOpen = true;
    } else {
      detachedWbId = wb.id;
    }
  }

  /** 认领 / 挂载（待定项的占位；真实现等定稿） */
  function claimWorkbench(_wbId: string, _agentId: string) {
    return t().workbench.claimPending;
  }

  return {
    // 数据
    get agents(): Agent[] {
      return AGENTS;
    },
    get workbenches(): Workbench[] {
      return WORKBENCHES;
    },
    // 推导
    get view() {
      return view;
    },
    get activeWorkbenchId() {
      return activeWorkbenchId(view);
    },
    get ownerLabel() {
      return ownerLabel(view.workbench, nameOf);
    },
    get candidates() {
      return pickCandidates(WORKBENCHES);
    },
    // 小工具
    nameOf,
    badgeOf: (a: Agent) => sessionBadge(a, WORKBENCHES),
    // 动作
    selectAgent,
    selectWorkbench,
    togglePane,
    hidePane,
    claimWorkbench,
  };
}

export type WorkbenchStore = ReturnType<typeof createWorkbenchStore>;
