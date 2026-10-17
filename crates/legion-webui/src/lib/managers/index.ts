/**
 * **Managers —— 平台管理界面的工具面**（D8 骨架，先占位）。
 *
 * ## 心智模型（煊）
 *
 * > **管理界面 = 操作系统的"运维后台"。**
 * > legion 有哪些需要人类维护的功能，都可以装进这里。
 *
 * ⚠️ **2026-10-16**：这叫「平台管理界面的工具面」，**不再是「管家工作台」**
 * —— 管家那个角色取消了（settings 也不是工作台，它是**平台界面**）。
 *
 * ## 两条纪律（D8）
 *
 * 1. **粒度是 manager，不是"一个大 API"** —— 每类资源一个 manager，边界跟资源对齐。
 *    ⇒ 将来「能管哪些」= **给哪些 manager、给到哪几个方法**
 *    （这正是"暴露多少在它之外定义"的落点）。
 * 2. **清单等真做平台功能时才定** —— 现在只有下限：这三条。
 *
 * ## 现状：骨架（只有"查"）
 *
 * | manager | 现在有的 | 分配档（❌ 压根不是工具） |
 * |---|---|---|
 * | App manager | `getVersion()` | —— |
 * | Agent manager | `list()` | create / 改门牌 / 装工作台 |
 * | Workbench manager | `list()` / `runtime()` | mount / unmount |
 * | **Tool manager** | `list()` / `show()` / `current()` | 改授权表 / 装 MCP |
 *
 * ⚠️ **Tool manager 是 2026-10-17 加的**（煊：`provider` 改名 `tools`）。
 * 改名只动了「给人看的词」—— **`provider 结构` 这个机制名不改**（那是"怎么注入"，
 * 跟"工具"不是一个层次；混成一词会让两个概念撞车）。
 *
 * ⚠️ **分档判据（2026-10-16 改）**：
 *   - **运维档**（只读 / 改配置）⇒ 进**平台工具集**，**不按 agent 分档**（全体默认继承）
 *   - **分配档** ⇒ **压根不是工具**（是平台 UI 动作）⇒ agent 结构上够不到
 *   - ⚠️ 另有**准入线：不跨房间**（跨房间的属于某个房间，不进平台工具集）
 *
 * ## 为什么现在住在前端
 *
 * 数据（fixtures）在前端。将来搬去 Rust 时**只换实现、不换形状**
 * （AGENTS.md §2 的老手法：`IpcAdapter` 一个接口两个实现）。
 */

export type { AppInfo, AppManager } from "./app";
export { createAppManager } from "./app";
export type { AgentManager } from "./agents";
export { createAgentManager } from "./agents";
export type { WorkbenchManager } from "./workbenches";
export { createWorkbenchManager } from "./workbenches";
export type { ToolManager } from "./tools";
export { createToolManager } from "./tools";
export * from "./types";

import { createAppManager, type AppManager } from "./app";
import { createAgentManager, type AgentManager } from "./agents";
import { createWorkbenchManager, type WorkbenchManager } from "./workbenches";
import { createToolManager, type ToolManager } from "./tools";

export type Managers = {
  app: AppManager;
  agents: AgentManager;
  workbenches: WorkbenchManager;
  /** 平台工具（原 "provider 那一面"）—— 清单 + 执行运维档操作 */
  tools: ToolManager;
};

export function createManagers(deps: {
  app: Parameters<typeof createAppManager>[0];
  agents: Parameters<typeof createAgentManager>[0];
  workbenches: Parameters<typeof createWorkbenchManager>[0];
  tools: Parameters<typeof createToolManager>[0];
}): Managers {
  return {
    app: createAppManager(deps.app),
    agents: createAgentManager(deps.agents),
    workbenches: createWorkbenchManager(deps.workbenches),
    tools: createToolManager(deps.tools),
  };
}
