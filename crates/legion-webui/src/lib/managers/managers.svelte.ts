/**
 * **平台级 managers**（#354）—— 一个平台一份，**不是每个面板自己 create**。
 *
 * ## 为什么要这个文件
 *
 * 以前 `createManagers(...)` **只在 `ManagersPanel.svelte`（仅开发面板）里调一次**：
 * - manager 是**局部实例** ⇒ 别的模块拿不到
 * - deps 全是**前端夹具**（`AGENTS`）⇒ manager 手里是假数据，真数据在别处
 * - 结果：**每个模块自己找 agent 信息**（todo 从 items 反推、Sidebar 从 store 读、
 *   伙伴 tab 又读一遍）⇒ 这就是「真相源散落」的实质
 *
 * 煊 2026-11-10：
 * > agentmanager 是基建来的。todo 模块要去读他并不是引入依赖……而是必然。
 * > todo 是我们 legion 内置模块，本身就会依赖 legion 的其他 service，是合理的。
 * > **所以得回收权力。**
 *
 * ## 收回来的意思
 *
 * 「权力」= **谁有权回答「有哪些 agent、各是什么样」**。
 * 收回来 = 只有 `managers.agents` 一处装配，别人向它要。
 *
 * ## ⚠️ 形状一个字不改（design 里定好的）
 *
 * `managers/index.ts:52` 原话：
 * > 为什么现在住在前端：数据（fixtures）在前端。
 * > **将来搬去 Rust 时只换实现、不换形状。**
 *
 * ⇒ 本文件只做「把真数据喂进去」。`AgentRow` / `AgentInstance` 原样不动。
 */

import { ipc } from "$lib/ipc";
import { createManagers, type Managers } from "./index";
import { toAgent, appNameOf } from "$lib/workbench/model";
import type { WorkbenchStore } from "$lib/workbench/store.svelte";
import type { WorkbenchDef } from "./types";
import { WORKBENCHES } from "$lib/workbench/fixtures";

/**
 * 装配 managers —— **全 App 只调一次**（在 `App.svelte` 里）。
 *
 * 参数是 `workbench store`：它现在持有**唯一一份**真实 `DiscoveredAgent[]`
 * （`wb.profiles`），也持有每个 agent 开着的 tab。
 *
 * ⚠️ 传 **store 引用**而不是快照 —— manager 每次 `list()` 现读，
 *    agent 列表变化（新建 / 删除）后自动跟上，不需要谁去「通知刷新」。
 *    这正是治好「一个值两个事实源」那个老毛病的关键
 *    （2026-10-25：`PartnersSection` 自己又调了一次 `listAgents`，
 *     结果创建完只刷新自己那份，左栏还是旧的）。
 */
function buildManagers(wb: WorkbenchStore): Managers {
  return createManagers({
    app: {
      version: () => ipc.call("getVersion", {}),
      runtime: "webui",
    },

    agents: {
      /**
       * ⭐ 真源：`wb.profiles`（= 扫 `~/.legion/profiles/` 的结果）。
       *
       * ⚠️ **不要在这里再发一次 `listAgents`** —— 会立刻长回两个事实源。
       */
      instances: () =>
        wb.profiles.map((p) => {
          const a = toAgent(p);
          return {
            id: a.id,
            profileId: a.id, // ⭐ 1:1 ⇒ 同一个 id，不引入第二套
            name: a.name,
            avatar: a.avatar,
            // ⚠️ 没有数据源 ⇒ 不设（`toAgent` 也不编「在线」）
            online: a.online,
          };
        }),

      /**
       * 最后一条消息预览。
       *
       * ## ⚠️ 现在是「诚实的空」，不是「没接」
       *
       * 数据源**不存在**：
       * - `chat store` 只持有**当前 agent** 的 messages（其他 agent 要切过去才 load）
       * - 库里有没有、拉多少，都是切过去那一刻的事
       *
       * ⇒ 硬凑只能编（或者付一次「拉所有 agent 最近一轮」的 IPC，成本远大于一个预览）。
       *    `toAgent` 的注释早就定过调子：**没有数据源就空着，不编**。
       *
       * 真做完是 #29（聊天记录落库 + 摘要）的事，那时这里换成一次批量查询。
       */
      previewOf: () => "",

      /** 任意 agent 开着的工作台 —— `wb` 现在开的口子 */
      tabsOf: (agentId) => wb.tabsOfAgent(agentId),
      /**
       * ⭐ 从真源取 nickname，供 `agents.labelOf(id)` 渲 `Nickname(ID)`。
       *
       * 直接读 `wb.profiles`（含 nickname 的原始 DiscoveredAgent）——
       * **不走 `instances()` 那条**，它在 `toAgent` 里把 nickname 丢了。
       * 这里是响应式 getter（`wb.profiles` 是 `$state`），所以改名/新建后
       * `labelOf` 立刻跟上，不用谁去通知刷新。
       */
      nicknameOf: (agentId) => wb.profiles.find((p) => p.id === agentId)?.nickname,
    },

    workbenches: {
      /**
       * 工作台定义。
       *
       * ⚠️ 这里**仍是 fixtures** —— 真实定义要从 `tools/list` 发现
       *    （`WorkbenchDef` 的注释写明「天然标识 = serverUrl + tool」）。
       *    那是另一条线（MCP 发现），不塞进本 issue。
       */
      defs: () =>
        WORKBENCHES.map((w) => {
          /*
           * ⚠️ 内建 app（`mount.kind === "builtin"`）**没有 server**：
           * 它的 `serverId` / `tool` / `resourceUri` 三格都填 `builtin:<id>`，
           * 那是**占位技术值**（不是给人看的文案）—— 判据是「别编一个看起来
           * 像真 server 的名字」，`builtin:` 前缀一眼能看出「它不是 server」。
           */
          const mcp = w.mount?.kind === "mcp" ? w.mount : null;
          return {
            id: w.id,
            serverId: mcp ? mcp.serverId : `builtin:${w.id}`,
            tool: mcp ? mcp.tool : `builtin:${w.id}`,
            // i18n-exempt: `resourceUri` 的**占位技术值**（不是给人看的文案），
            //   真实现是从 `tools/list` 拿到的 `ui://` 地址。
            resourceUri: mcp ? "ui://（从 tools/list 发现）" : `builtin:${w.id}`,
            title: appNameOf(w),
            openedBy: wb.profiles
              .map((p) => p.id)
              .filter((id) => wb.tabsOfAgent(id).includes(w.id)),
          };
        }) as WorkbenchDef[],
      runtimeOf: () => null, // ⬜ TODO: 接到 sessions 的运行态
    },

    tools: {
      // ⭐ 从平台读（Rust 的 `PlatformToolset::legion_default()`）——
      //    前端不硬编码：加一条平台工具，这里自动多一条，界面一行不改
      list: () => ipc.call("listPlatformTools", {}).then((r) => r.tools),
    },
  });
}

// ══════════════════════════════════════════════════════════
//  模块级单例（沿用 `getWorkbenchRuntimes()` 那套模式）
// ══════════════════════════════════════════════════════════

let _managers: Managers | null = null;

/**
 * 初始化平台 managers —— **`App.svelte` 里调一次**，别处不要调。
 *
 * ⚠️ 为什么是「显式 init + get」而不是「lazy 单例」：
 * managers 依赖 `workbench store`（它持有唯一一份真 profiles），
 * 而 store 由 App 创建。lazy 的话 `getManagers()` 得自己去造 store，
 * 就会长出**第二个 store 实例** —— 那正是本 issue 要治的病。
 */
export function initManagers(wb: WorkbenchStore): Managers {
  _managers ??= buildManagers(wb);
  return _managers;
}

/**
 * 取平台 managers（**任何内置模块都可以调**）。
 *
 * 煊 2026-11-10 的定性：
 * > todo 是我们 legion 内置模块，本身就会依赖 legion 的其他 service，是合理的。
 *
 * ⚠️ 必须在 `initManagers()` 之后。所有调用方都在 App 的子树里，
 *    而 App 先 init 再渲染子组件 ⇒ 实际不会踩到。踩到就是装配顺序错了，
 *    **直接报错而不是返回一个空壳**（空壳会让「有哪些 agent」静默变成空列表，
 *    比崩更难查）。
 */
export function getManagers(): Managers {
  if (!_managers) {
    // i18n-exempt-start: 开发者诊断（throw → console），**不显示给用户**。
    //   跟 `host.ts` / `http-adapter.ts` 那些 Error 同性质 —— 排障时读的是
    //   这句中文，翻译它反而会让日志和代码对不上。
    throw new Error(
      "[managers] 还没初始化 —— 应该在 App.svelte 里先调 initManagers(wb)",
    );
    // i18n-exempt-end
  }
  return _managers;
}
