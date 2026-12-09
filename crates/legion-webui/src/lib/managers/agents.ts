/**
 * **Agent manager** —— 管智能体。
 *
 * ## 能力分档（D8：分配不是工具）
 *
 * | 档 | 例 | 谁能用 |
 * |---|---|---|
 * | **运维** | **列出有哪些 agent / 它开着哪些工作台**、看状态、启停、改配置、查记录 | ✅ 进平台工具集（不按 agent 分档） |
 * | **分配** | ~~创建 agent / 改门牌 / 装工作台~~ → ⚠️ **2026-12-07：agent 创建/改/删成了工具** | ⚠️ **范围变了**：拿到 `legion_agent_*` 的 agent 能做（装配层给不给）—— 见 `docs/design.md` 的分配边界与 `legion-ides/src/agent_tool.rs` |
 *
 * ⚠️ 现在**只实现运维档的第一个能力：`list()`**（煊：「至少要能查」）。
 *
 * ## 为什么 list() 返回的是 `AgentRow` 而不是裸 agent
 *
 * 会话列表一行要三样东西：实例信息 + 最近会话的 preview + 它开着/pin 的工作台。
 * 这三样**分别属于三层**（AgentInstance / 聊天记录 / 工作台运行态）——
 * manager 负责把它们**组装**成界面要的形状，而不是让界面去三处拼。
 * （判据：模型不拼展示文案，但**组装**是 manager 的活。）
 */

import type { AgentInstance, AgentRow } from "./types";
import { agentLabel } from "$lib/agent/label";

export type AgentManager = {
  /** 列出所有 agent（含最后一条消息预览 + 它开着/pin 的工作台） */
  list: () => Promise<AgentRow[]>;

  /**
   * ⭐ **agent id → 统一显示名 `Nickname(ID)`**（煊 2026-12-09 定）——
   * 所有要显示 agent 名字的模块都走这一个出口，改格式只改 {@link agentLabel}。
   *
   * - nickname 从真源 `wb.profiles` 取，**不经过 `list()` 那条被合并的 `name`**
   *   （`toAgent` 把 nickname 丢了，只留 `name = nickname || id`，分不出「没起」和「起得一样」）。
   * - roster 里没有 / 没 nickname / 还没加载完 ⇒ 退化成裸 id（真实状态，不是 bug）。
   */
  labelOf: (id: string) => string;

  // ⬜ 运维档 · 待做（等真后端）：get / start / stop / updateConfig / logs
  // ❌ 分配档 · **不做**：setPermissions / installWorkbench
  //    ⚠️ 2026-10-16：它们**压根不是工具**（是平台 UI 的动作）
  // ⚠️ 2026-12-07 更正：create **已经成了工具**（`legion_agent_create`）——
  //    但**不是** manager 的活：它走 host 的工具面，不经过这个前端 manager。
  //    这个 manager 仍然只读（界面展示用）。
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
  /**
   * 某个 agent **打开着**的工作台（2026-10-16 起是复数）。
   *
   * ~~原先叫 `workbenchOf`（返回单个 id，1:1 绑定）~~ —— 那个模型已废。
   */
  tabsOf: (agentId: string) => string[];
  /**
   * ⭐ 从真源取 nickname —— 只有 id 时也能拿。
   * 缺省 / 找不到 ⇒ `undefined`，`labelOf` 会退化成裸 id。
   */
  nicknameOf: (agentId: string) => string | undefined;
}): AgentManager {
  return {
    list: async () =>
      deps.instances().map((instance) => {
        return {
          instance,
          preview: deps.previewOf(instance.id),
          openTabs: deps.tabsOf(instance.id),
        };
      }),
    labelOf: (id) => agentLabel(deps.nicknameOf(id), id),
  };
}
