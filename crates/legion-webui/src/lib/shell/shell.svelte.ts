/**
 * 外壳（shell）store —— 只管「功能区导航」这一件事。
 *
 * ⚠️ 范围收窄过：工作台 / 会话那套状态搬去了 `$lib/workbench/store.svelte`。
 * 这里只剩"当前停在哪一栏"（工具 / 聊天 / 智能体 / 开发面板）。
 *
 * 按 AGENTS.md §2.3：这种跨组件共享的**纯视图状态**才放 store。
 */

export function createShellStore() {
  /** 当前激活的左侧图标（默认停在"聊天"） */
  let activeNav = $state<string>("chat");

  return {
    get activeNav() {
      return activeNav;
    },
    get isDev() {
      return activeNav === "dev";
    },
    selectNav: (id: string) => (activeNav = id),
  };
}

export type ShellStore = ReturnType<typeof createShellStore>;
