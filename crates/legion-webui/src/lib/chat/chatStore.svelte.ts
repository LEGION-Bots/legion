import { ipc, type AgentStreamEvent, type UnlistenFn } from "$lib/ipc";
import {
  applyEvent,
  appendUser,
  emptyState,
  type ChatMessage,
  type ChatState,
} from "./reducer";

/**
 * 聊天 store —— 业务状态的**唯一入口**。
 *
 * 职责只有一件事：把 reducer（纯逻辑）接到 runes（$state）上，
 * 并订阅后端事件流。**不含任何业务规则**——规则都在 reducer 里。
 *
 * 放 `.svelte.ts` 是因为 runes 在普通 .ts 里无效（Svelte 5 硬约束）。
 */
export function createChatStore() {
  let state = $state<ChatState>(emptyState);
  let unlisten: UnlistenFn | null = null;

  async function connect() {
    if (unlisten) return;
    unlisten = await ipc.listen("agent:stream", (e) => {
      state = applyEvent(state, e);
    });
  }

  function disconnect() {
    unlisten?.();
    unlisten = null;
  }

  function send(text: string) {
    state = appendUser(state, text, `u-${Date.now()}`);
    // 真后端会以事件流回应；mock 下事件由播放器显式推（见 StateWall）
    void ipc.call("sendMessage", { text });
  }

  /** 从事件流直接吃一个事件（mock 回放 / 测试用） */
  function feed(e: AgentStreamEvent) {
    state = applyEvent(state, e);
  }

  function reset() {
    state = emptyState;
  }

  /** 用历史消息整体替换（切会话时用） */
  function load(messages: ChatMessage[]) {
    state = { messages };
  }

  return {
    get messages() {
      return state.messages;
    },
    connect,
    disconnect,
    send,
    feed,
    reset,
    load,
  };
}
