/**
 * 左栏（sidebar）的**功能区** —— 纯数据，无逻辑。
 *
 * ## ⭐ 2026-10-16 范式修订后的归属（重要）
 *
 * 这些项**全是【平台界面】**，**不是工作台** ——
 * 它们没有会话、是全局的（⇒ 路由不了 ⇒ 落不进工作台模型）。
 * 判据：**能不能按会话路由 = 是不是工作台**。
 *
 * 工作台**不在这里**了 —— 工作台属于会话，入口在**会话内**（工作台栏 / blank 欢迎页）。
 *
 * 图标取 lucide（ISC 许可），这里直接内联 path，不引依赖。
 */

/**
 * ⭐ 导航项**不带文案** —— `id` 本身就是消息表的 key
 * （`t().nav[id]`）。这样「加一个导航项 = 加一条消息」，TS 会强制你补译文。
 */
export type NavId =
  | "todo"
  | "calendar"
  | "memory"
  | "schedule"
  | "messages"
  | "mcp"
  | "skills"
  | "account"
  | "settings"
  | "dev";

export type NavItem = {
  id: NavId;
  /** SVG 内联片段（24×24 viewBox） */
  svg: string;
};

/** 上部：系统功能入口（平台界面） */
export const navMain: NavItem[] = [
  {
    id: "todo",
    svg: `<path d="m3 17 2 2 4-4"/><path d="m3 7 2 2 4-4"/><path d="M13 6h8"/><path d="M13 12h8"/><path d="M13 18h8"/>`,
  },
  {
    id: "calendar",
    svg: `<rect width="18" height="18" x="3" y="4" rx="2"/><path d="M16 2v4"/><path d="M8 2v4"/><path d="M3 10h18"/>`,
  },
  {
    id: "memory",
    svg: `<ellipse cx="12" cy="5" rx="9" ry="3"/><path d="M3 5v14a9 3 0 0 0 18 0V5"/><path d="M3 12a9 3 0 0 0 18 0"/>`,
  },
  {
    id: "schedule",
    svg: `<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3.5 2"/>`,
  },
  {
    id: "mcp",
    svg: `<path d="M12 22v-5"/><path d="M9 8V2"/><path d="M15 8V2"/><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"/>`,
  },
  {
    id: "skills",
    svg: `<path d="M4 19.5v-15A2.5 2.5 0 0 1 6.5 2H20v20H6.5a2.5 2.5 0 0 1 0-5H20"/>`,
  },
];

/**
 * 底部：设置 / 开发面板
 *
 * ⚠️ **「账户」不在这里**（2026-10-18 煊拍）。
 *
 * 判据：**nav item 是目的地（切视图、要有 active 高亮），账户是快捷方式（跳进设置）**。
 * 混在一个数组里马上会撞上「点了账户，高亮算设置还是账户」这个假问题 ——
 * 而账户入口本来也不是个按钮，它是**一块带状态的条目**（头像 + 名字 + 额度）。
 *
 * 位置：设置入口 —— 2026-11-12 起在 `App.svelte` 的 `Sidebar.Footer` 里。
 * （`Sidebar.svelte` 已随转正删除，见 App.svelte 头部「转正时丢掉的东西」。）
 */
export const navBottom: NavItem[] = [
  {
    id: "settings",
    svg: `<path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"/><circle cx="12" cy="12" r="3"/>`,
  },
  {
    id: "dev",
    svg: `<path d="m18 16 4-4-4-4"/><path d="m6 8-4 4 4 4"/><path d="m14.5 4-5 16"/>`,
  },
];

/** 工作台图标（tab / 会话行小图标用；与 fixtures 的选择保持一致） */
export const WB_ICON: Record<string, string> = {
  "wb-media": `<path d="M11 6a13 13 0 0 0 8.4-2.8A1 1 0 0 1 21 4v12a1 1 0 0 1-1.6.8A13 13 0 0 0 11 14H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z"/><path d="M6 14a12 12 0 0 0 2.4 7.2 2 2 0 0 0 3.2-2.4A8 8 0 0 1 10 14"/><path d="M8 6v8"/>`,
  "wb-web": `<rect width="18" height="7" x="3" y="3" rx="1"/><rect width="9" height="7" x="3" y="14" rx="1"/><rect width="5" height="7" x="16" y="14" rx="1"/>`,
  "wb-stock": `<path d="M9 5v4"/><rect width="4" height="6" x="7" y="9" rx="1"/><path d="M9 15v2"/><path d="M17 3v2"/><rect width="4" height="8" x="15" y="5" rx="1"/><path d="M17 13v3"/><path d="M3 3v16a2 2 0 0 0 2 2h16"/>`,
  "wb-time": `<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>`,
  // 秒表：表盘 + 顶部按钮（跟 wb-time 的纯时钟区分开 —— 两个都在列表里时不能长得一样）
  "wb-stopwatch": `<circle cx="12" cy="13" r="8"/><path d="M12 9v4l2.5 2.5"/><path d="M9 2h6"/><path d="M12 2v3"/>`,
};
