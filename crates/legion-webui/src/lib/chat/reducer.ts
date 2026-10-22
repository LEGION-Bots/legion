import type { AgentStreamEvent, ChatMessage } from "$lib/ipc";

/**
 * 聊天状态机 —— **纯函数，零依赖，可直接单测**（AGENTS.md §4 L1 层）。
 *
 * 为什么不用 class / runes：状态转移是纯逻辑，应该能像数学函数一样被验证。
 * runes 是「怎么让 UI 响应」，不该混进「收到事件后状态怎么变」。
 * 上层的 store（chatStore.svelte.ts）只负责把这里的返回值接到 $state 上。
 *
 * ⚠️ 消息类型（ChatMessage / ToolCall）定义在**契约**里（$lib/ipc/contract.ts）——
 * 因为它是前后端共享的形状，契约是单一事实源。这里只 re-export 方便使用。
 */

export type { ChatMessage, ToolCall } from "$lib/ipc";

export type ChatState = {
  messages: ChatMessage[];
};

export const emptyState: ChatState = { messages: [] };

/** 追加一条用户消息（本地乐观插入，不等后端） */
export function appendUser(state: ChatState, text: string, id: string): ChatState {
  return {
    messages: [
      ...state.messages,
      { id, role: "user", content: text, status: "done", toolCalls: [] },
    ],
  };
}

/**
 * 收到一个流式事件后的状态转移。
 *
 * 全程**不可变**（返回新对象）——这样 Svelte 的 $derived 能正确重算，
 * 也让测试可以「给旧状态 + 事件，断言新状态」。
 */
export function applyEvent(state: ChatState, e: AgentStreamEvent): ChatState {
  switch (e.type) {
    case "start":
      return {
        messages: [
          ...state.messages,
          {
            id: e.messageId,
            role: "assistant",
            content: "",
            status: "streaming",
            toolCalls: [],
          },
        ],
      };

    case "delta":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        content: m.content + e.text, // ← 流式吐字：逐帧追加
      }));

    case "tool_call":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        toolCalls: [
          ...m.toolCalls,
          {
            callId: e.callId,
            name: e.name,
            args: e.args,
            status: "running" as const,
          },
        ],
      }));

    case "tool_result":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        // ⚠️ **按 callId 精确定位，不能按 name** —— 同名工具会并发。
        // 曾经写成 `map(t => t.name === e.name && t.status === "running")`：
        // 两个 read_file 并发时，前一个的结果会写进**所有**同名项（污染全部），
        // 后一个结果到达时全都已 done ⇒ 不匹配 ⇒ 直接丢弃。
        toolCalls: m.toolCalls.map((t) =>
          t.callId === e.callId
            ? { ...t, result: e.result, status: "done" as const }
            : t,
        ),
      }));

    case "done":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        status: "done" as const,
      }));

    case "error":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        status: "error" as const,
        error: e.detail,
      }));
  }
}

function mapMessage(
  state: ChatState,
  id: string,
  fn: (m: ChatMessage) => ChatMessage,
): ChatState {
  return {
    messages: state.messages.map((m) => (m.id === id ? fn(m) : m)),
  };
}
