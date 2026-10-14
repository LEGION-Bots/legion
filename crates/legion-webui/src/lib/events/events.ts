/**
 * 领域事件 —— **全应用只有一个出口**（D13）。
 *
 * ## 判据（D13 主判据）
 *
 * ```
 * 自上而下（我知道我要找谁）  → 直接调用
 * 自下而上（我不知道谁在听）  → 信号 / 事件
 * ```
 *
 * ## 命名：`域/动作`
 *
 * - `agent/*` / `workbench/*` / `chat/*` —— 域前缀，一眼看出是哪个域的事
 * - **不要**在这里写"谁来处理"——那是订阅者的事（这正是解耦点）
 */

export type DomainEvent =
  // ============ 人发起的（自上而下：人知道他要什么）============
  | { type: "agent/select"; agentId: string }
  | { type: "workbench/open"; workbenchId: string }
  | { type: "workbench/toggle" }
  | { type: "workbench/hide" }
  /** 认领：给无主理人工作台指定主理人（§3，用户自己指定） */
  | { type: "workbench/claim"; workbenchId: string; agentId: string }
  /** 发一条消息进对话。source 区分「用户打的」和「工作台代说的」 */
  | { type: "chat/send"; text: string; source: "user" | "workbench" }

  // ============ ⭐ 自下而上：来自 View 的信号（**没有目标**）============
  //
  // 这两条是"必须走事件"的典型：View 只能往上抛（params 里没有目标字段，D12 §6），
  // 落到谁手里由**订阅者**决定。没落点时不静默丢弃，走统一策略。
  /** `ui/message` —— 工作台代用户说话（痕迹，会触发回应） */
  | { type: "workbench/say"; workbenchId: string; text: string }
  /** `ui/update-model-context` —— 工作台报状态（快照，覆盖，不触发） */
  | { type: "workbench/context"; workbenchId: string; text: string };

export type DomainEventType = DomainEvent["type"];

/** 具名事件（订阅时用这个类型，能拿到正确的 payload 形状） */
export type EventOf<T extends DomainEventType> = Extract<DomainEvent, { type: T }>;

/**
 * 展开成一个对象（便于 log / 调试）—— **纯函数，可单测**。
 * 只挑真正有信息量的字段，别把整个 payload 倒出来。
 */
export function describe(e: DomainEvent): Record<string, unknown> {
  switch (e.type) {
    case "agent/select":
      return { agent: e.agentId };
    case "workbench/open":
      return { wb: e.workbenchId };
    case "workbench/toggle":
    case "workbench/hide":
      return {};
    case "workbench/claim":
      return { wb: e.workbenchId, to: e.agentId };
    case "chat/send":
      return { from: e.source, text: e.text.slice(0, 40) };
    case "workbench/say":
      return { wb: e.workbenchId, text: e.text.slice(0, 40) };
    case "workbench/context":
      return { wb: e.workbenchId, text: e.text.slice(0, 40) };
  }
}
