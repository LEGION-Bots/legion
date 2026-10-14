/**
 * IPC 契约（单一事实源）
 *
 * 两半：
 *   - Commands：请求-响应（前端 → 后端，前端发起）
 *   - Events  ：事件流（后端 → 前端，后端主动推）← 流式的重头
 */

// ---------- 请求-响应 ----------

// ---------- 领域类型（前后端共享的形状）----------

/** 一次工具调用 */
export type ToolCall = {
  name: string;
  args: string;
  result?: string;
  status: "running" | "done";
};

/** 一条聊天消息 */
export type ChatMessage = {
  id: string;
  role: "user" | "assistant";
  content: string;
  status: "streaming" | "done" | "error";
  toolCalls: ToolCall[];
  error?: string;
};

/** 一个 agent 会话（左侧列表的一项） */
export interface Session {
  id: string;
  /** 显示名 */
  name: string;
  /** 头像文字（1-2 字） */
  avatar: string;
  /** 最后一条消息预览 */
  preview: string;
  /** 是否在线 */
  online?: boolean;
}

export interface Commands {
  /** 骨架探针：验证 IPC 链路 */
  greet: {
    args: { name: string };
    result: string;
  };
  /**
   * 应用版本号 —— **App manager 的基础能力**（管家工作台工具面第一项）。
   *
   * 现在住在哪：管理"legion 应用本身"的那个 manager（`lib/managers/app.ts`）。
   */
  getVersion: {
    args: Record<string, never>;
    result: string;
  };
  /** 发一条用户消息；后端随后以 agent:stream 事件流回应（Rust 待实现） */
  sendMessage: {
    args: { text: string };
    result: { messageId: string };
  };
  /** 会话列表（每个 agent 一个会话） */
  listSessions: {
    args: Record<string, never>;
    result: Session[];
  };
  /** 某个会话的历史消息 */
  getMessages: {
    args: { sessionId: string };
    result: ChatMessage[];
  };
}

// ---------- 事件流 ----------

/**
 * 一轮对话的流式事件。
 * 用 discriminated union 而不是「一个大对象带可选字段」——
 * 这样 TS 能在 switch 里精确收窄，漏处理一种 case 编译期就报错。
 */
export type AgentStreamEvent =
  | { type: "start"; messageId: string }
  | { type: "delta"; messageId: string; text: string }
  | { type: "tool_call"; messageId: string; name: string; args: string }
  | { type: "tool_result"; messageId: string; name: string; result: string }
  | { type: "done"; messageId: string }
  | { type: "error"; messageId: string; detail: string };

export interface Events {
  "agent:stream": AgentStreamEvent;
}
