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
      // ⚠️ **这个 server 现在不再被注册了**（2026-11-15：demo 注册逻辑已拆）。
      //    ⇒ 开这个工作台 tab 会报「连不上 server」。
      //    留着不删是因为它是**工作台形态的样本**，不是生产接线；
      //    目前没有开工作台 tab 的入口（`openTabs` 默认空），碰不到。
      serverId: "demo",
      tool: "get-time",
    },
  },
  {
    id: "wb-stopwatch",
    name: "秒表",
    badge: "秒",
    // ⚠️ 内置：跑在 legion 自己进程里（`transport.kind === "inprocess"`），
    //    不需要 npx、不需要网络、不起子进程。
    src: "内置 MCP App · 进程内 server（第一个自研工作台）",
    mcp: {
      // ⚠️ 这两处必须跟 `builtin/stopwatch.rs` **逐字一致**：
      //    - serverId 对不上 ⇒ 宿主连不到 server
      //    - tool 对不上   ⇒ 找不到工具，工作台打不开
      //
      // ⚠️⚠️ **这个 server 现在也不再被注册了**（2026-11-15：stopwatch 注册逻辑已拆）。
      //    它和 `wb-time` 一起等「工作台形态」那轮重新接线 ——
      //    到时候先定：内置 / 本地 / 云端 三种 MCP App 怎么区分、怎么管。
      serverId: "stopwatch",
      // ⚠️⚠️ **挂载时喂数据必须用「读」工具，不能用「写」工具**（2026-11-02 踩过）
      //
      // 这个 `tool` 会在**每次挂载工作台时自动调一次**（`runtimes.svelte.ts`
      // 的 `feedTool`），用来给 View 喂初始数据。
      //
      // 我原来写的是 `stopwatch_start` ⇒ **每挂载一次就凭空多一个秒表**：
      // 打开工作台多一个、切 agent 又多一个、切回来再多一个……
      // 用户看到的是「我什么都没点，怎么越来越多表」。
      //
      // 判据：**挂载 = 打开看一眼**，它不该产生副作用。
      // 所以这里必须是幂等的**读**操作（list / read / get），不能是写。
      tool: "stopwatch_list",
    },
  },
];

/**
 * ⚠️⚠️ **这个常量已经不用了**（2026-10-24）。
 *
 * 伙伴列表现在是**真扫 `~/.legion/profiles/`** 得来的（`store.loadAgents()`）。
 * 这里留着是因为**还有测试在引用**它当样本数据 —— 但**界面绝不读它**。
 *
 * ## 为什么必须停用（煊的原话：「要正式的诚实按照真实的扫到的 profile 显示」）
 *
 * 原来这里写死三个假 agent，界面照着渲染。而**真实 profiles 目录里只有两个**
 * （`adai` / `er`）—— 也就是说界面在**编一个不存在的伙伴「小月」**：
 * 用户会看到它、点它、跟它说话，而它根本不存在。
 *
 * 这比"列表是空的"糟得多：**空列表至少是真的。**
 *
 * ⚠️ 现在只有 `mock-adapter` 的 `listAgents` 还在用它（快通道要有数据才看得见 UI），
 * 那个用法是**合法**的 —— mock 的职责就是"让快通道能跑"。
 * 但**真实现绝不许读它**：判据是「这个值是从磁盘扫出来的，还是编的」。
 */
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
];
// ⚠️ **删掉的第三条「小月」**（2026-10-24）：
//
// 真实 `~/.legion/profiles/` 里**只有 `adai` 和 `er`**，没有第三个。
// 之前这里有 `yue`（小月），界面照着它渲染 → **编出一个不存在的伙伴**。
// 用户会看到它、点它、跟它说话，而磁盘上根本没有这个 agent。
//
// 判据：**列表的每一项都必须能指回一个真实存在的目录。** 指不回的就不该显示。
