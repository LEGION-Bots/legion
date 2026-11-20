export const SIDEBAR_COOKIE_NAME = "sidebar_state";
export const SIDEBAR_COOKIE_MAX_AGE = 60 * 60 * 24 * 7;
export const SIDEBAR_WIDTH = "16rem";
export const SIDEBAR_WIDTH_MOBILE = "18rem";
export const SIDEBAR_WIDTH_ICON = "3rem";

/*
 * ⚠️ `SIDEBAR_KEYBOARD_SHORTCUT`（原值 `"b"`）**已删**（issue #741）。
 *
 * 它原来配着 `sidebar-provider.svelte` 里的 `<svelte:window onkeydown>` 一起用：
 * 硬编码 `e.key === "b" && (metaKey || ctrlKey)` —— 跨平台能按，但：
 *
 *   · 它跟快捷键命令表是**两条独立的路径**，改绑什么都不影响它
 *   · 设置界面把 `panel.toggleSidebar` 显示成「未绑定」，用户以为没这功能
 *
 * 现在 `Ctrl+B` 走 `registry.ts` 的 `panel.toggleSidebar`（`defaultCombo: "Mod+b"`），
 * 执行体在 `HotkeyHost.svelte`。
 *
 * ⚠️ **将来同步 shadcn 上游时别把这个常量原封不动搬回来** ——
 * shadcn 的侧栏是独立组件，我们的要跟全局命令表统一。
 */
