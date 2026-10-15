/**
 * 左侧图标栏（rail）的**功能区分组** —— 纯数据，无逻辑。
 *
 * ⚠️ 工作台图标**不在这里**了：它们由 `$lib/workbench/fixtures` 提供
 * （因为工作台要带"主理人"信息，跟 agent 是同一套领域模型）。
 *
 * 图标取 lucide（ISC 许可），这里直接内联 path，不引依赖。
 */

/**
 * ⭐ 导航项**不带文案** —— `id` 本身就是消息表的 key
 * （`t().nav[id]`）。这样「加一个导航项 = 加一条消息」，TS 会强制你补译文。
 */
export type NavId = "tools" | "chat" | "agents" | "settings" | "dev";

export type NavItem = {
  id: NavId;
  /** SVG 内联片段（24×24 viewBox） */
  svg: string;
};

/** 顶部功能区 */
export const navMain: NavItem[] = [
  {
    id: "tools",
    svg: `<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z"/>`,
  },
  {
    id: "chat",
    svg: `<path d="M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"/>`,
  },
  {
    id: "agents",
    svg: `<path d="M12 8V4H8"/><rect width="16" height="12" x="4" y="8" rx="2"/><path d="M2 14h2"/><path d="M20 14h2"/><path d="M15 13v2"/><path d="M9 13v2"/>`,
  },
];

/** 底部（设置 / 开发面板） */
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

/** 工作台图标（Rail 用；与 fixtures 的选择保持一致） */
export const WB_ICON: Record<string, string> = {
  "wb-media": `<path d="M11 6a13 13 0 0 0 8.4-2.8A1 1 0 0 1 21 4v12a1 1 0 0 1-1.6.8A13 13 0 0 0 11 14H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z"/><path d="M6 14a12 12 0 0 0 2.4 7.2 2 2 0 0 0 3.2-2.4A8 8 0 0 1 10 14"/><path d="M8 6v8"/>`,
  "wb-web": `<rect width="18" height="7" x="3" y="3" rx="1"/><rect width="9" height="7" x="3" y="14" rx="1"/><rect width="5" height="7" x="16" y="14" rx="1"/>`,
  "wb-stock": `<path d="M9 5v4"/><rect width="4" height="6" x="7" y="9" rx="1"/><path d="M9 15v2"/><path d="M17 3v2"/><rect width="4" height="8" x="15" y="5" rx="1"/><path d="M17 13v3"/><path d="M3 3v16a2 2 0 0 0 2 2h16"/>`,
  "wb-time": `<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>`,
};
