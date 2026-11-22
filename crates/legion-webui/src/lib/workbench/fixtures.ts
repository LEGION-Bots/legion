/**
 * 夹具（fixtures）—— 假数据，**不是模拟器**（AGENTS.md §2.1）。
 *
 * 判据：一条命令能到达 + 每次结果一样 = 合格。
 *
 * ## ⚠️ 2026-11-22：`demo` 那批假内容删了（#239 第三步）
 *
 * 原来每个工作台带一段 `demo`（sub / stats / rows），住户组件照着画。
 * 那是**编出来的内容** —— 背后没有真 server，界面看起来「能用」，
 * 实际上谁也跑不起来。
 *
 * 现在工作台只有两种：
 *
 * | 有 `mcp` | 住户真挂 iframe（`runtimes.sync()` → host 那套） |
 * | 没有 | 老实说「还没有对应的 MCP server」 |
 *
 * ⚠️ **别往这里补演示内容**。要让它有东西看，就给它一个真 server。
 *
 * ## ⚠️ 这份目录**不是**「有哪些 app」的最终答案
 *
 * 它的角色是**目录占位**：告诉界面「设计上有这些工作台」。
 * 真正的 app 发现（扫每个 server 的 `tools/list` 找 `ui://`）卡在
 * 「工作台形态」那个决定上（内置 / 本地 / 云端怎么区分、怎么注册）——
 * 2026-11-15 `209b587` 拆掉内置 server 的注册接线时说的就是这条。
 *
 * ## ⚠️ 工作台**没有 owner**
 *
 * 它不"属于"谁，只是**被某个会话打开着**。同一个工作台可以被多个 agent
 * 同时开（各一份实例）。
 */

import type { Agent, Workbench } from "./model";

/** 工作台（= 会话打开的一个"店"） */
export const WORKBENCHES: Workbench[] = [
  {
    id: "wb-media",
    name: "自媒体工作台",
    badge: "自",
    // ⚠️ 没有 `mcp` ⇒ 住户会显示「还没有对应的 MCP server」。
    //    这不是 bug，是现状：`media-workbench` 还不存在。
    src: "media-workbench · 还没有 MCP server（目录占位）",
  },
  {
    id: "wb-web",
    name: "网页设计工作台",
    badge: "网",
    src: "webdesign-workbench · 还没有 MCP server（目录占位）",
  },
  {
    id: "wb-stock",
    name: "股票工作台",
    badge: "股",
    src: "stock-workbench · 还没有 MCP server（目录占位）",
  },
  {
    id: "wb-time",
    name: "时间工作台",
    badge: "时",
    src: "官方 quickstart get-time · 真 MCP App（server :3001，View 从 ui:// 读）",
    mcp: {
      // ⚠️ **这个 server 现在没有被注册**（2026-11-15：demo 注册逻辑已拆）。
      //    ⇒ 开这个工作台 tab 会报「连不上 server」。
      //
      //    留着不删是因为它是**外部 MCP App 的样本**（真 HTTP server +
      //    真 `ui://` 资源）：在 dev 里手动起官方 quickstart 那个 :3001，
      //    再把它注册进来，就是一条完整的端到端验证路径。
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
      // ⚠️⚠️ **这个 server 现在也没有被注册**（2026-11-15：stopwatch 注册逻辑已拆）。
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
    // 开着两个：自媒体 + 网页设计
    openTabs: ["wb-media", "wb-web"],
  },
  {
    id: "er",
    name: "er",
    avatar: "er",
    preview: "那个越界 bug 修完了",
    openTabs: ["wb-web"],
  },
];
// ⚠️ **删掉的第三条「小月」**（2026-10-24）：
//
// 真实 `~/.legion/profiles/` 里**只有 `adai` 和 `er`**，没有第三个。
// 之前这里有 `yue`（小月），界面照着它渲染 → **编出一个不存在的伙伴**。
// 用户会看到它、点它、跟它说话，而磁盘上根本没有这个 agent。
//
// 判据：**列表的每一项都必须能指回一个真实存在的目录。** 指不回的就不该显示。
