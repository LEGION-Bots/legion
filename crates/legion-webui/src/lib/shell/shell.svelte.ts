import { navWorkbenches, type NavItem } from "./nav";

/**
 * 外壳（shell）的视图状态 —— 薄 store，只放「跨组件共享的界面状态」。
 *
 * 按 AGENTS.md §2.3：
 *   - 这里只放**纯视图状态**（哪个图标被选中、哪个 tab 是当前）
 *   - 业务状态（会话数据、消息）不放这，走 ipc / 各自 store
 *
 * 用 .svelte.ts 是因为 runes 在普通 .ts 里无效（Svelte 5 硬约束）。
 */

export type WorkbenchTab = {
  id: string;
  title: string;
  /** 工作台页面地址。将来是 MCP Apps 的 ui:// 资源（见 design.md D11） */
  url: string;
  /** 真 MCP App 时带上 server 信息，交给宿主（lib/workbench）处理 */
  mcp?: { serverUrl: string; tool: string };
};

export function createShellStore() {
  /** 当前激活的左侧图标（默认停在第一个工作台） */
  let activeNav = $state<string>(navWorkbenches[0].id);

  /** 当前选中的会话 */
  let activeSessionId = $state<string | null>(null);

  /** 默认打开的工作台 tab（毛胚：先给一个） */
  const DEFAULT_TAB: WorkbenchTab = {
    id: "wb-media",
    title: "自媒体工作台",
    url: "/workbench-demo.html",
  };

  let tabs = $state<WorkbenchTab[]>([DEFAULT_TAB]);
  let activeTabId = $state<string | null>(DEFAULT_TAB.id);

  const activeTab = $derived(tabs.find((t) => t.id === activeTabId) ?? null);

  /** 点左侧图标：切换功能区；若是工作台图标，则同时确保它有个 tab */
  function selectNav(item: NavItem) {
    activeNav = item.id;
    if (item.id.startsWith("wb-")) openWorkbench(item);
  }

  /** 打开（或切到）一个工作台 */
  function openWorkbench(item: NavItem) {
    if (!tabs.some((t) => t.id === item.id)) {
      tabs = [
        ...tabs,
        { id: item.id, title: item.label, url: item.url ?? "", mcp: item.mcp },
      ];
    }
    activeTabId = item.id;
  }

  function closeTab(id: string) {
    const next = tabs.filter((t) => t.id !== id);
    tabs = next;
    if (activeTabId === id) activeTabId = next[0]?.id ?? null;
  }

  function selectSession(id: string) {
    activeSessionId = id;
  }

  return {
    get activeNav() {
      return activeNav;
    },
    get activeSessionId() {
      return activeSessionId;
    },
    get tabs() {
      return tabs;
    },
    get activeTabId() {
      return activeTabId;
    },
    get activeTab() {
      return activeTab;
    },
    selectNav,
    openWorkbench,
    closeTab,
    selectSession,
    setActiveTab: (id: string) => (activeTabId = id),
  };
}

export type ShellStore = ReturnType<typeof createShellStore>;
