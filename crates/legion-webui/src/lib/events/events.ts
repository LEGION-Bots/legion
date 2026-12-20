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
  /**
   * 「你的消息」卡片「前往」——跳到发信 agent 的聊天。
   *
   * 从卡片自下而上抛（MessagesPanel 拿不到 App 的 shell），App 侧接住做
   * 「选中 agent + 回聊天」，跟点侧栏伙伴走同一条路。
   */
  | { type: "messages/goto-agent"; agentId: string }
  /**
   * ⭐ **打开一个工作台 tab** —— = `mcp manager` 里 `enable` 一个 server。
   *
   * 语义（2026-10-16 定）：**打开即注册** —— 它的工具注册给这个会话的 agent；
   * 同时走**缺省授权表**（用户可改、可持久化，下次打开沿用）。
   */
  | { type: "workbench/open"; workbenchId: string }
  /**
   * ⭐ **关掉一个工作台 tab** —— = `disable`（**软收回**）。
   *
   * 当前不注册（工具收回），但**历史留着**。
   */
  | { type: "workbench/close"; workbenchId: string }
  /** 切到某个已打开的 tab */
  | { type: "workbench/activate"; workbenchId: string }
  /** 聊天头 `[|]`：收起 / 展开工作台栏（**不**卸载 tab） */
  | { type: "workbench/toggle" }
  /** 发一条消息进对话。source 区分「用户打的」和「工作台代说的」 */
  | { type: "chat/send"; text: string; source: "user" | "workbench" }
  /**
   * 用户按 STOP —— **请求**打断当前这一轮。
   *
   * ⚠️ 这个事件只表示「用户想停」，**不代表已经停了**。
   * 真正的收尾由 `done` 事件（`endReason: "aborted"`）驱动 ——
   * 别在 emit 之后自己把界面置成「已停止」（那期间还可能有增量涌出来）。
   *
   * 判据：**状态由事件驱动，不由本地动作驱动。**
   */
  | { type: "chat/stop" }

  // ============ ⭐ 自下而上：来自 View 的信号（**没有目标**）============
  //
  // 这两条是"必须走事件"的典型：View 只能往上抛（params 里没有目标字段，D12 §6），
  // 落到谁手里由**订阅者**决定。没落点时不静默丢弃，走统一策略。
  /**
   * `ui/message` —— 工作台代用户说话（痕迹，会触发回应）。
   *
   * ⚠️ **带 `agentId`**（2026-10-16）：工作台属于会话 ⇒ **落点 = 那个会话**。
   *
   * 注意协议层**没有**"发给谁"这个字段（`ui/message` 的 params 只有 `role` + `content`）——
   * 是 **host** 补的：它知道这个 View 是**哪个会话的实例**（D12 §6）。
   * 所以"落点判定"根本不是"猜"，是结构上就唯一。
   */
  | { type: "workbench/say"; agentId: string; workbenchId: string; text: string }
  /**
   * `ui/update-model-context` —— 工作台报状态（快照，覆盖，不触发）。
   *
   * 同样带 `agentId`：快照是**会话级**的（每个会话一份），不是全局一份。
   */
  | { type: "workbench/context"; agentId: string; workbenchId: string; text: string; seq: number };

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
    case "messages/goto-agent":
      return { agent: e.agentId };
    case "workbench/open":
    case "workbench/close":
    case "workbench/activate":
      return { wb: e.workbenchId };
    case "workbench/toggle":
      return {};
    case "chat/send":
      return { from: e.source, text: e.text.slice(0, 40) };
    // ⚠️ 没有 payload 也要有一行 —— `switch` 是**穷尽检查**，
    //    漏一个 case 编译期就红（这是它的价值：加事件时强制你处理日志）。
    case "chat/stop":
      return {};
    case "workbench/say":
      return { wb: e.workbenchId, text: e.text.slice(0, 40) };
    case "workbench/context":
      return { wb: e.workbenchId, text: e.text.slice(0, 40) };
  }
}
