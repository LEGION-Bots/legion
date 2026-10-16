/**
 * 夹具（fixtures）—— 假数据，**不是模拟器**（AGENTS.md §2.1）。
 *
 * 判据：一条命令能到达 + 每次结果一样 = 合格。
 * 这里给的是**确定性的一组实体**，覆盖新模型（2026-10-16）的三种状态：
 *
 *   开着一个 tab 的会话   → er（网页设计）
 *   开着复数 tab 的会话   → 阿呆（自媒体 + 网页，其中自媒体 **pin** 了）
 *   什么都没开的会话      → 小月（右侧是 **blank 欢迎页**，像浏览器新标签页）
 *
 * ⚠️ 工作台**没有 owner 了**（范式修订）—— 它不"属于"谁，
 * 只是**被某个会话打开着**。同一个工作台可以被多个 agent 同时开（各一份实例）。
 */

import type { Agent, Workbench } from "./model";

/** 工作台（= 会话打开的一个"店"） */
export const WORKBENCHES: Workbench[] = [
  {
    id: "wb-media",
    name: "自媒体工作台",
    badge: "自",
    src: "media-workbench · v0.3 · 外部 MCP App（iframe 渲染）",
    demo: {
      sub: "由 host 在 iframe 中渲染 · 与对话无关，独立运行",
      stats: [
        { k: "本周发布", v: "3" },
        { k: "待剪辑", v: "2" },
        { k: "素材库", v: "41" },
      ],
      listHead: "最近内容",
      rows: [
        { text: "《legion 立项动机》长文", badge: "已发布" },
        { text: "v6 设计稿解说视频", badge: "草稿" },
        { text: "Proma 拆解 · 浏览器那条线", badge: "待审" },
      ],
      ask: "让阿呆帮我把这条剪了",
    },
  },
  {
    id: "wb-web",
    name: "网页设计工作台",
    badge: "网",
    src: "webdesign-workbench · v0.2 · 外部 MCP App（iframe 渲染）",
    demo: {
      sub: "由 host 在 iframe 中渲染 · 与对话无关，独立运行",
      stats: [
        { k: "进行中", v: "2" },
        { k: "待评审", v: "1" },
        { k: "组件库", v: "128" },
      ],
      listHead: "设计稿",
      rows: [
        { text: "legion 新左栏 v6", badge: "评审中" },
        { text: "官网首页改版", badge: "已交付" },
        { text: "移动端适配", badge: "草稿" },
      ],
      ask: "让 er 把这个页面按新规范重排",
    },
  },
  {
    id: "wb-stock",
    name: "股票工作台",
    badge: "股",
    src: "stock-workbench · v0.1 · 本地 MCP App（iframe 渲染）",
    demo: {
      sub: "由 host 在 iframe 中渲染 · 与对话无关，独立运行",
      stats: [
        { k: "自选", v: "12" },
        { k: "今日预警", v: "2" },
        { k: "持仓", v: "5" },
      ],
      listHead: "自选列表",
      rows: [
        { text: "宁德时代", badge: "+2.1%", tone: "up" },
        { text: "贵州茅台", badge: "-0.8%", tone: "down" },
        { text: "比亚迪", badge: "+4.6%", tone: "up" },
      ],
      ask: "让阿呆看看今天这几只",
    },
  },
  {
    id: "wb-time",
    name: "时间工作台",
    badge: "时",
    src: "官方 quickstart get-time · 真 MCP App（server :3001，View 从 ui:// 读）",
    // ⭐ 真 MCP App：走宿主链路（连 server → 握手 → 喂数据），不是内建演示
    mcp: {
      // ⭐ 连的是 **Rust 注册表里的一个 id**（不再是 url）——
      //    配置由 `demo-servers.ts` 在启动时灌给 Rust。
      serverId: "demo",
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
    preview: "v6 稿我出好了，你看看",
    online: true,
    // 开着两个：自媒体（pin 了，排最前）+ 网页设计
    openTabs: ["wb-media", "wb-web"],
    pinnedTabs: ["wb-media"],
  },
  {
    id: "er",
    name: "er",
    avatar: "er",
    preview: "那个越界 bug 修完了",
    openTabs: ["wb-web"],
    pinnedTabs: ["wb-web"],
  },
  {
    id: "yue",
    name: "小月",
    avatar: "月",
    preview: "母版又改了一版",
    // ⭐ 什么都没开 → 右侧是 blank 欢迎页
    openTabs: [],
    pinnedTabs: [],
  },
];
