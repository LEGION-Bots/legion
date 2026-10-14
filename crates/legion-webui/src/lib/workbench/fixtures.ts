/**
 * 夹具（fixtures）—— 假数据，**不是模拟器**（AGENTS.md §2.1）。
 *
 * 判据：一条命令能到达 + 每次结果一样 = 合格。
 * 这里给的是**确定性的一组实体**，覆盖三种状态：
 *
 *   agent 有工作台   → 阿呆（自媒体）、er（网页设计）
 *   agent 没工作台   → 小月（她的股票工作台改成了"无主理人"后脱离了它）
 *   工作台无主理人   → 股票（仪表盘）、时间（真 MCP App）
 */

import type { Agent, Workbench } from "./model";

/** 工作台（= agent 的"工位"。有的在卖货，有的在盯盘） */
export const WORKBENCHES: Workbench[] = [
  {
    id: "wb-media",
    name: "自媒体工作台",
    badge: "自",
    owner: "adai",
    src: "media-workbench · v0.3 · 外部 MCP App（iframe 渲染）",
    demo: {
      sub: "由 host 在 iframe 中渲染 · 与对话无关，独立运行",
      stats: [
        { k: "本周发布", v: "3" },
        { k: "待剪辑", v: "2" },
        { k: "素材库", v: "41" },
      ],
      listHead: "最近内容",
      rows: [{ badge: "已发布" }, { badge: "草稿" }, { badge: "待审" }],
      ask: "让阿呆帮我把这条剪了",
    },
  },
  {
    id: "wb-web",
    name: "网页设计工作台",
    badge: "网",
    owner: "er",
    src: "webdesign-workbench · v0.2 · 外部 MCP App（iframe 渲染）",
    demo: {
      sub: "由 host 在 iframe 中渲染 · 与对话无关，独立运行",
      stats: [
        { k: "进行中", v: "2" },
        { k: "待评审", v: "1" },
        { k: "组件库", v: "128" },
      ],
      listHead: "设计稿",
      rows: [{ badge: "评审中" }, { badge: "已交付" }, { badge: "草稿" }],
      ask: "让 er 把这个页面按新规范重排",
    },
  },
  {
    id: "wb-stock",
    name: "股票工作台",
    badge: "股",
    owner: null, // ⭐ 无主理人：不挂会话、没有对话出口
    src: "stock-workbench · v0.1 · 本地 MCP App（iframe 渲染）· 无主理人",
    demo: {
      sub: "纯界面：自己看、自己点 · 不参与对话",
      stats: [
        { k: "自选", v: "12" },
        { k: "今日预警", v: "2" },
        { k: "持仓", v: "5" },
      ],
      listHead: "自选列表",
      rows: [
        { badge: "+2.1%", tone: "up" },
        { badge: "-0.8%", tone: "down" },
        { badge: "+4.6%", tone: "up" },
      ],
      ask: null, // ← 无主理人 ⇒ ui/message 没落点 ⇒ 这个按钮不存在
    },
  },
  {
    id: "wb-time",
    name: "时间工作台",
    badge: "时",
    owner: null,
    src: "官方 quickstart get-time · 真 MCP App（server :3001，View 从 ui:// 读）",
    // ⭐ 真 MCP App：走宿主链路（连 server → 握手 → 喂数据），不是内建演示
    mcp: {
      // ⭐ 这个地址上真的跑着官方 quickstart（get-time）—— 端到端能连
      serverUrl: "http://localhost:3001/mcp",
      tool: "get-time",
    },
  },
];

/** 会话（每个 agent 一行） */
export const AGENTS: Agent[] = [
  {
    id: "adai",
    name: "阿呆",
    avatar: "呆",
    preview: "收工，晚安",
    online: true,
    workbenchId: "wb-media",
  },
  {
    id: "er",
    name: "er",
    avatar: "er",
    preview: "上次说的那个方案…",
    workbenchId: "wb-web",
  },
  {
    id: "yue",
    name: "小月",
    avatar: "月",
    preview: "母版又改了一版",
    workbenchId: null, // ⭐ 没有工作台的 agent
  },
];
