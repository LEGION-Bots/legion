/**
 * **Workbench manager** —— 管理工作台。
 *
 * ## 能力分档（D8：分配不是工具）
 *
 * | 档 | 例 | 谁能用 |
 * |---|---|---|
 * | **运维** | **列出有哪些工作台 / 现在被谁开着**、看运行状态 | ✅ 进平台工具集 |
 * | **分配** | **装 / 卸工作台** | ❌ **压根不是工具**（平台 UI 动作）⇒ agent 结构上够不到 |
 *
 * ⚠️ 现在**只实现运维档的第一个能力：`list()`**（煊：「至少要能查」）。
 *
 * ## ⭐ 这里的定义**来自发现，不是手写**
 *
 * 真实世界里 `WorkbenchDef` 是 `listTools()` 的结果里挑出带 `_meta.ui.resourceUri`
 * 的那些（`host.ts` 的 `conn.uiTools` 就是它）。
 * 现在夹具期的 `"wb-media"` 这种手写 id 是**假替身**，会随真实现消失。
 *
 * ## ⚠️ 运行态是 **(会话, 工作台)** 的
 *
 * 2026-10-16 定案：同一个工作台被多个 agent 打开 ⇒ **各一份实例**。
 * 所以运维查询也要带上会话（`runtimeOf(agentId, workbenchId)`）。
 */

import type { WorkbenchDef } from "./types";

export type WorkbenchManager = {
  /** 列出所有已发现的工作台（定义 + 现在被谁开着） */
  list: () => Promise<WorkbenchDef[]>;

  /** 某个会话里，某个工作台现在跑成什么样（运行态） */
  runtime: (agentId: string, workbenchId: string) => WorkbenchRuntimeView | null;

  // ⬜ 运维档 · 待做：日志 / 重连
  // ❌ 分配档 · **不做**：mount / unmount / install（留人类）
};

type WorkbenchRuntimeView = {
  status: "idle" | "connecting" | "ready" | "error";
  message?: string;
  /** 已上报过多少次状态（证明"覆盖"：计数在涨、快照只有一条） */
  contextSeq: number;
  /** 当前快照（只有一条） */
  context: string | null;
};

export function createWorkbenchManager(deps: {
  defs: () => WorkbenchDef[];
  runtimeOf: (agentId: string, workbenchId: string) => WorkbenchRuntimeView | null;
}): WorkbenchManager {
  return {
    list: async () => deps.defs(),
    runtime: deps.runtimeOf,
  };
}
