/**
 * 工作台 store —— **薄**：只把纯函数（`.ts`）接到 `$state` 上。
 *
 * 按 AGENTS.md §2.3：
 *   - 状态转移逻辑 → `model.ts`（纯函数，vitest 覆盖）
 *   - 本文件        → 只持有 `$state` + 暴露动作，**不含业务规则**
 *   - 组件          → 从本 store 读，只渲染
 *
 * 用 `.svelte.ts` 是因为 runes 在普通 `.ts` 里无效（Svelte 5 硬约束）。
 *
 * ## ⭐ 心智模型（2026-10-16 煊）
 *
 * **这一套动作就是 `mcp manager` 的 `enable` 开关**：
 *   `openTab`  = 打开工作台 = 注册给这个会话
 *   `closeTab` = 关掉      = `disable`（**软收回**，历史留着）
 *
 * ⚠️ **每个 agent 各一套 tab**（`Record<agentId, ...>`）——
 * 因为工作台实例属于会话，切会话要看到各自的那套。
 */

import {
  deriveView,
  openCandidates,
  pinnedBadges,
  type Agent,
  type UiState,
  type Workbench,
} from "./model";
import { AGENTS, WORKBENCHES } from "./fixtures";

export function createWorkbenchStore() {
  // ---- 原始状态（就这 5 个）----
  let activeAgentId = $state<string>(AGENTS[0].id);
  let wbOpen = $state(true); // 右栏展开？

  // ⚠️ 用**不可变更新**（每次都换新对象）—— 避开「$effect 里读写同一个 $state」那个坑
  let openTabs = $state<Record<string, string[]>>(
    Object.fromEntries(AGENTS.map((a) => [a.id, [...a.openTabs]])),
  );
  let pinnedTabs = $state<Record<string, string[]>>(
    Object.fromEntries(AGENTS.map((a) => [a.id, [...a.pinnedTabs]])),
  );
  let activeTabByAgent = $state<Record<string, string | null>>(
    Object.fromEntries(AGENTS.map((a) => [a.id, a.openTabs[0] ?? null])),
  );

  // ---- 推导（全部来自 model.ts，不是在这里算的）----
  const ui = $derived<UiState>({
    activeAgentId,
    wbOpen,
    openTabs,
    pinnedTabs,
    activeTabByAgent,
  });
  const view = $derived(deriveView(ui, AGENTS, WORKBENCHES));

  const nameOf = (id: string) => AGENTS.find((a) => a.id === id)?.name ?? id;

  // ---- 动作（组件只调这些）----

  /** 切会话（点左栏会话行） */
  function selectAgent(id: string) {
    activeAgentId = id;
  }

  /** 聊天头的 `[|]`：收起 / 展开工作台栏 */
  function togglePane() {
    wbOpen = !wbOpen;
  }

  /** 关掉工作台栏（收起，不是卸载 tab） */
  function hidePane() {
    wbOpen = false;
  }

  /**
   * ⭐ **打开一个工作台** —— = `mcp manager` 里 `enable` 一个 server。
   *
   * 语义（2026-10-16 定）：**打开即注册**，走**缺省授权表**（用户可改、
   * 可单独持久化「A agent × B 工作台 tool」的授权，下次打开沿用）。
   */
  function openTab(wbId: string) {
    const cur = openTabs[activeAgentId] ?? [];
    if (!cur.includes(wbId)) {
      openTabs = { ...openTabs, [activeAgentId]: [...cur, wbId] };
    }
    activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: wbId };
    wbOpen = true; // 打开工作台=用户想看它，别让它藏在收起态后面
  }

  /**
   * ⭐ **关掉一个工作台** —— = `disable`（**软收回**）。
   *
   * 当前不注册（工具收回），但**历史留着** ——
   * 硬卸载会让 agent 回头看自己的历史时对不上账。
   */
  function closeTab(wbId: string) {
    const cur = openTabs[activeAgentId] ?? [];
    const next = cur.filter((id) => id !== wbId);
    openTabs = { ...openTabs, [activeAgentId]: next };
    // pin 跟着消失（pin 是 openTabs 的子集，不能 pin 一个没开的）
    pinnedTabs = {
      ...pinnedTabs,
      [activeAgentId]: (pinnedTabs[activeAgentId] ?? []).filter((id) => id !== wbId),
    };
    // 关掉的是当前激活的 → 回落（推导里还会兜一次底，这里让状态本身干净）
    if (activeTabByAgent[activeAgentId] === wbId) {
      activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: next[0] ?? null };
    }
  }

  /** 点 tab：切到它 */
  function activateTab(wbId: string) {
    activeTabByAgent = { ...activeTabByAgent, [activeAgentId]: wbId };
  }

  /**
   * pin / 取消 pin。
   *
   * **纯前端属性**：只做两件事 —— **隐藏关闭按钮 + 置顶 tab**（防误关）。
   * 不产生任何后端语义（不是绑定、不是授权）。
   *
   * ⚠️ 定案：**pin 先复数**（以后要改成单个，就是改一个 `pin-limit` 值的事）。
   */
  function togglePin(wbId: string) {
    const cur = pinnedTabs[activeAgentId] ?? [];
    const next = cur.includes(wbId) ? cur.filter((id) => id !== wbId) : [...cur, wbId];
    pinnedTabs = { ...pinnedTabs, [activeAgentId]: next };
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
    /** 「打开一个工作台」的候选（= 还没开着的） */
    get candidates(): Workbench[] {
      return openCandidates(openTabs[activeAgentId] ?? [], WORKBENCHES);
    },
    // 小工具
    nameOf,
    /** 会话行右侧的招牌（只看 pin 的） */
    badgesOf: (a: Agent) => pinnedBadges(a, WORKBENCHES),
    /** 当前 tab 是否 pin 了（组件据此决定"有没有 ✕"） */
    isPinned: (wbId: string) => (pinnedTabs[activeAgentId] ?? []).includes(wbId),
    // 动作
    selectAgent,
    togglePane,
    hidePane,
    openTab,
    closeTab,
    activateTab,
    togglePin,
  };
}

export type WorkbenchStore = ReturnType<typeof createWorkbenchStore>;
