/**
 * **Managers —— 管家工作台的工具面**（D8 骨架，先占位）。
 *
 * ## 心智模型（煊）
 *
 * > **管家的工位 = 操作系统的"运维后台"。**
 * > legion 有哪些需要人类维护的功能，都可以装进这里给管家代劳。
 *
 * ## 两条纪律（D8）
 *
 * 1. **粒度是 manager，不是"一个大 API"** —— 每类资源一个 manager，边界跟资源对齐。
 *    ⇒ 将来「管家能管哪些」= **给哪些 manager、给到哪几个方法**
 *    （这正是"暴露多少在它之外定义"的落点）。
 * 2. **清单等真做平台功能时才定** —— 现在只有下限：这三条。
 *
 * ## 现状：骨架（只有"查"）
 *
 * | manager | 现在有的 | 分配档（❌ 留人类） |
 * |---|---|---|
 * | App manager | `getVersion()` | —— |
 * | Agent manager | `list()` | create / 改门牌 / 挂工作台 |
 * | Workbench manager | `list()` / `runtime()` | mount / unmount / claim |
 *
 * ⚠️ **这些是"运维档"** —— 敞给管家是安全的（只读 / 改配置）。
 *    一旦要加"分配档"，那条线必须回到人类手里（D8 自授防线）。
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
export * from "./types";

import { createAppManager, type AppManager } from "./app";
import { createAgentManager, type AgentManager } from "./agents";
import { createWorkbenchManager, type WorkbenchManager } from "./workbenches";

export type Managers = {
  app: AppManager;
  agents: AgentManager;
  workbenches: WorkbenchManager;
};

export function createManagers(deps: {
  app: Parameters<typeof createAppManager>[0];
  agents: Parameters<typeof createAgentManager>[0];
  workbenches: Parameters<typeof createWorkbenchManager>[0];
}): Managers {
  return {
    app: createAppManager(deps.app),
    agents: createAgentManager(deps.agents),
    workbenches: createWorkbenchManager(deps.workbenches),
  };
}
