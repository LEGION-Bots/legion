/**
 * **Agent manager** —— 管智能体。
 *
 * ## 能力分档（D8：管理拆两半）
 *
 * | 档 | 例 | 谁能用 |
 * |---|---|---|
 * | **运维** | **列出有哪些 agent / 主理人是谁**、看状态、启停、改配置、查记录 | ✅ 管家 |
 * | **分配** | **创建 agent / 改门牌 / 挂工作台** | ❌ 人类（`design.md:869` 已定） |
 *
 * ⚠️ 现在**只实现运维档的第一个能力：`list()`**（煊：「至少要能查」）。
 *
 * ## 为什么 list() 返回的是 `AgentRow` 而不是裸 agent
 *
 * 会话列表一行要三样东西：实例信息 + 最近会话的 preview + 它绑的工作台。
 * 这三样**分别属于三层**（AgentInstance / Session / WorkbenchDef）——
 * manager 负责把它们**组装**成界面要的形状，而不是让界面去三处拼。
 * （判据：模型不拼展示文案，但**组装**是 manager 的活。）
 */

import type { AgentInstance, AgentRow } from "./types";

export type AgentManager = {
  /** 列出所有 agent（含最后一条消息预览 + 主理的工作台） */
  list: () => Promise<AgentRow[]>;

  // ⬜ 运维档 · 待做（等真后端）：get / start / stop / updateConfig / logs
  // ❌ 分配档 · **不做**：create / setPermissions / mountWorkbench（留人类）
};

export function createAgentManager(deps: {
  instances: () => AgentInstance[];
  /**
   * 某个 agent 那一段对话的最后一条消息预览。
   *
   * ⚠️ 注意签名：**只有 agentId，没有 sessionId** ——
   * 因为一个 agent = 永远同一个会话（见 types.ts）。
   */
  previewOf: (agentId: string) => string;
  /** 某个 agent 主理的工作台 id（1:1，D12 §4） */
  workbenchOf: (agentId: string) => string | null;
}): AgentManager {
  return {
    list: async () =>
      deps.instances().map((instance) => ({
        instance,
        preview: deps.previewOf(instance.id),
        workbenchId: deps.workbenchOf(instance.id),
      })),
  };
}
