/**
 * IPC 契约（单一事实源）
 *
 * 两半：
 *   - Commands：请求-响应（前端 → 后端，前端发起）
 *   - Events  ：事件流（后端 → 前端，后端主动推）← 流式的重头
 */

// ---------- 请求-响应 ----------

export interface Commands {
  /** 骨架探针：验证 IPC 链路 */
  greet: {
    args: { name: string };
    result: string;
  };
  /** 发一条用户消息；后端随后以 agent:stream 事件流回应（Rust 待实现） */
  sendMessage: {
    args: { text: string };
    result: { messageId: string };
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
