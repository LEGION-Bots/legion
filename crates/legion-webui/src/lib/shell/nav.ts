/**
 * 左侧图标栏（rail）的图标定义 —— 纯数据，无逻辑。
 *
 * 图标取 lucide（ISC 许可），这里直接内联 path，不引依赖。
 * 分三组：功能区 / 工作台 / 底部（设置）。
 */

export type NavItem = {
  id: string;
  label: string;
  /** SVG 内联片段（24×24 viewBox） */
  svg: string;
  /**
   * 工作台的页面地址（仅工作台项有）。
   * 毛胚期：只有一个 demo 页，其余先共用它。
   * 将来这里应该是 **MCP Apps 的 `ui://` 资源**（见 docs/design.md D11）。
   */
  url?: string;
  /**
   * 真 MCP App（预研）：有它就说明这是一个"MCP 工作台"，
   * 由宿主（lib/workbench/）负责连接 + 握手 + 喂数据。
   */
  mcp?: {
    /** MCP server 的 Streamable HTTP 端点 */
    serverUrl: string;
    /** 用来拉起的工具名（带 `_meta.ui.resourceUri`） */
    tool: string;
  };
};

/** 顶部功能区 */
export const navMain: NavItem[] = [
  {
    id: "tools",
    label: "工具",
    svg: `<path d="M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.106-3.105c.32-.322.863-.22.983.218a6 6 0 0 1-8.259 7.057l-7.91 7.91a1 1 0 0 1-2.999-3l7.91-7.91a6 6 0 0 1 7.057-8.259c.438.12.54.662.219.984z"/>`,
  },
  {
    id: "chat",
    label: "聊天",
    svg: `<path d="M22 17a2 2 0 0 1-2 2H6.828a2 2 0 0 0-1.414.586l-2.202 2.202A.71.71 0 0 1 2 21.286V5a2 2 0 0 1 2-2h16a2 2 0 0 1 2 2z"/>`,
  },
  {
    id: "agents",
    label: "智能体",
    svg: `<path d="M12 8V4H8"/><rect width="16" height="12" x="4" y="8" rx="2"/><path d="M2 14h2"/><path d="M20 14h2"/><path d="M15 13v2"/><path d="M9 13v2"/>`,
  },
];

/**
 * 工作台列表。
 *
 * ⚠️ 将来这里应该由 **MCP Apps 的 ui:// 资源**动态填充（见 docs/design.md D11），
 * 现在先写死当毛胚。
 */
const DEMO_PAGE = "/workbench-demo.html";

/**
 * ⭐ 预研：一个**真的 MCP App**（用来把 host 链路点亮）。
 *
 * - server：官方 quickstart 的 `get-time`（跑在 :3001）
 * - View：构建产物单文件 HTML，从**独立源** :8089 提供（跨源才有隔离，见 D11 #16）
 *
 * ⚠️ MVP 里 View 来自这个现成 URL；**正路是** `readUiResource()` 从 server
 * 读 `ui://` 资源拿 HTML（那样才不用手工铺文件）——留给下一步。
 */
export const MCP_APP_DEMO = {
  serverUrl: "http://localhost:3001/mcp",
  tool: "get-time",
  viewUrl: "http://localhost:8089/app.html",
};

export const navWorkbenches: NavItem[] = [
  {
    id: "wb-time",
    label: "时间工作台（真 MCP App）",
    url: MCP_APP_DEMO.viewUrl,
    mcp: { serverUrl: MCP_APP_DEMO.serverUrl, tool: MCP_APP_DEMO.tool },
    svg: `<circle cx="12" cy="12" r="10"/><polyline points="12 6 12 12 16 14"/>`,
  },
  {
    id: "wb-media",
    label: "自媒体工作台",
    url: DEMO_PAGE,
    svg: `<path d="M11 6a13 13 0 0 0 8.4-2.8A1 1 0 0 1 21 4v12a1 1 0 0 1-1.6.8A13 13 0 0 0 11 14H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2z"/><path d="M6 14a12 12 0 0 0 2.4 7.2 2 2 0 0 0 3.2-2.4A8 8 0 0 1 10 14"/><path d="M8 6v8"/>`,
  },
  {
    id: "wb-web",
    label: "网页设计工作台",
    url: DEMO_PAGE,
    svg: `<rect width="18" height="7" x="3" y="3" rx="1"/><rect width="9" height="7" x="3" y="14" rx="1"/><rect width="5" height="7" x="16" y="14" rx="1"/>`,
  },
  {
    id: "wb-stock",
    label: "股票工作台",
    url: DEMO_PAGE,
    svg: `<path d="M9 5v4"/><rect width="4" height="6" x="7" y="9" rx="1"/><path d="M9 15v2"/><path d="M17 3v2"/><rect width="4" height="8" x="15" y="5" rx="1"/><path d="M17 13v3"/><path d="M3 3v16a2 2 0 0 0 2 2h16"/>`,
  },
  {
    id: "wb-shop",
    label: "电商工作台",
    url: DEMO_PAGE,
    svg: `<path d="M16 10a4 4 0 0 1-8 0"/><path d="M3.103 6.034h17.794"/><path d="M3.4 5.467a2 2 0 0 0-.4 1.2V20a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2V6.667a2 2 0 0 0-.4-1.2l-2-2.667A2 2 0 0 0 17 2H7a2 2 0 0 0-1.6.8z"/>`,
  },
];

/** 底部（设置） */
export const navBottom: NavItem[] = [
  {
    id: "settings",
    label: "设置",
    svg: `<path d="M9.671 4.136a2.34 2.34 0 0 1 4.659 0 2.34 2.34 0 0 0 3.319 1.915 2.34 2.34 0 0 1 2.33 4.033 2.34 2.34 0 0 0 0 3.831 2.34 2.34 0 0 1-2.33 4.033 2.34 2.34 0 0 0-3.319 1.915 2.34 2.34 0 0 1-4.659 0 2.34 2.34 0 0 0-3.32-1.915 2.34 2.34 0 0 1-2.33-4.033 2.34 2.34 0 0 0 0-3.831A2.34 2.34 0 0 1 6.35 6.051a2.34 2.34 0 0 0 3.319-1.915"/><circle cx="12" cy="12" r="3"/>`,
  },
  {
    id: "dev",
    label: "开发面板",
    svg: `<path d="m18 16 4-4-4-4"/><path d="m6 8-4 4 4 4"/><path d="m14.5 4-5 16"/>`,
  },
];

/** 按 id 找 label（工作台 tab 标题用） */
export function labelOf(id: string): string {
  const all = [...navMain, ...navWorkbenches, ...navBottom];
  return all.find((i) => i.id === id)?.label ?? id;
}
