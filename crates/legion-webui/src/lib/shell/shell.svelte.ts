/**
 * 外壳（shell）store —— 只管「功能区导航」这一件事。
 *
 * ⚠️ 范围收窄过：工作台 / 会话那套状态搬去了 `$lib/workbench/store.svelte`。
 * 这里只剩"当前停在哪一栏"（工具 / 聊天 / 智能体 / 开发面板）。
 *
 * 按 AGENTS.md §2.3：这种跨组件共享的**纯视图状态**才放 store。
 */

/**
 * ⭐ **是不是 dev 构建**（构建期常量，不是运行时状态）。
 *
 * | 怎么跑 | `import.meta.env.DEV` | 调试界面 |
 * |---|---|---|
 * | `npm run dev` / `npm run tauri dev` | `true` | 显示 |
 * | `npm run tauri build`（生产） | `false` | **隐藏** |
 *
 * ⚠️ 判据是**构建期**，不是"用户是不是开发者" ——
 * 生产包里连按钮都不该有（不是灰掉，是压根不渲染）。
 *
 * （2026-10-17 煊定：settings 那栏专放**平台工具的设置**；
 *  日常操作入口放调试界面；生产模式下把调试界面整个藏掉。）
 */
export const DEV_MODE: boolean = import.meta.env.DEV;

export function createShellStore() {
  /**
   * 当前停在哪一项**系统功能**（`t().nav` 的 key）。
   *
   * ⚠️ 2026-10-16 改：左栏不再是"图标栏 + 会话列表"，而是
   * **系统功能入口 + agent 会话**两段 —— 会话的选择归 workbench store
   * （`activeAgentId`），这里只管**系统功能**那一列。
   * 默认 `""` = 没停在任何系统功能上（人一进来看到的就是会话）。
   */
  let activeNav = $state<string>("");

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
