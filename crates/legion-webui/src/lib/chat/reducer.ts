import type {
  AgentStreamEvent,
  ChatMessage,
  MessagePart,
  TextPart,
  ThinkingPart,
  ToolPart,
} from "$lib/ipc";

/**
 * 聊天状态机 —— **纯函数，零依赖，可直接单测**（AGENTS.md §4 L1 层）。
 *
 * 为什么不用 class / runes：状态转移是纯逻辑，应该能像数学函数一样被验证。
 * runes 是「怎么让 UI 响应」，不该混进「收到事件后状态怎么变」。
 * 上层的 store（chatStore.svelte.ts）只负责把这里的返回值接到 $state 上。
 *
 * ⚠️ 消息类型（ChatMessage / MessagePart）定义在**契约**里（$lib/ipc/contract.ts）——
 * 因为它是前后端共享的形状，契约是单一事实源。这里只 re-export 方便使用。
 */

export type { ChatMessage, MessagePart, TextPart, ThinkingPart, ToolPart } from "$lib/ipc";

export type ChatState = {
  messages: ChatMessage[];
};

export const emptyState: ChatState = { messages: [] };

/** 追加一条用户消息（本地乐观插入，不等后端） */
export function appendUser(state: ChatState, text: string, id: string): ChatState {
  return {
    messages: [
      ...state.messages,
      {
        id,
        role: "user",
        parts: [{ kind: "text", text, status: "done" }],
        status: "done",
      },
    ],
  };
}

/**
 * 收到一个流式事件后的状态转移。
 *
 * 全程**不可变**（返回新对象）——这样 Svelte 的 `$derived` 能正确重算，
 * 也让测试可以「给旧状态 + 事件，断言新状态」。
 */
export function applyEvent(state: ChatState, e: AgentStreamEvent): ChatState {
  switch (e.type) {
    case "start":
      return {
        messages: [
          ...state.messages,
          { id: e.messageId, role: "assistant", parts: [], status: "streaming" },
        ],
      };

    case "delta":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        parts: appendDelta(m.parts, "text", e.text),
      }));

    case "thinking_delta":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        parts: appendDelta(m.parts, "thinking", e.text),
      }));

    case "tool_call":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        parts: [
          ...m.parts,
          {
            kind: "tool" as const,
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
        parts: m.parts.map((p) =>
          p.kind === "tool" && p.callId === e.callId
            ? {
                ...p,
                result: e.result,
                // `ok = false` = 执行失败 / 未知工具 / 被用户中断 —— 三种都不是「成功」
                status: e.ok ? ("done" as const) : ("error" as const),
                detail: e.detail || undefined,
                // ⭐ 真耗时，叙事化呈现在 C 阶段会用它（演慢可以，编数不行）
                elapsedMs: e.elapsedMs,
              }
            : p,
        ),
      }));

    case "done":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        // ⚠️ **收口所有还在流的 part**：消息定稿了，里面每一段都得定稿。
        // 漏掉的话 text part 会永远停在 streaming ⇒ 光标一直闪（哪怕消息早结束了）。
        parts: m.parts.map(closePart),
        status: "done" as const,
      }));

    case "error":
      return mapMessage(state, e.messageId, (m) => ({
        ...m,
        parts: m.parts.map(closePart),
        status: "error" as const,
        error: e.detail,
      }));
  }
}

/**
 * 往 `parts` 尾部追加一段增量 —— **part 边界的唯一判据就在这一个函数里**。
 *
 * 规则只有一条：**最后一段是同类型的、且还在流 ⇒ 续写；否则新开一段。**
 *
 * 这条规则自己就表达了交错顺序，不需要任何「检查上一个是不是 tool」的特判：
 *
 * ```
 * delta("先看")       → 最后是空        ⇒ 新开 text part
 * delta("一下")       → 最后是 text/流  ⇒ 续写同一段
 * tool_call(...)      → 追加 tool part
 * delta("确认是真 bug")→ 最后是 tool      ⇒ 新开 text part（自动）
 * ```
 *
 * ⚠️ 判据里 **`last.status === "streaming"` 不能省**：
 * 只判 `kind` 的话，一个已 `done` 的 text part 会被「复活」接着写 ——
 * 消息中途 done 又续上（重连 / 补发）时会串成一段，而它们本该是两段。
 */
function appendDelta(
  parts: MessagePart[],
  kind: "text" | "thinking",
  text: string,
): MessagePart[] {
  const last = parts[parts.length - 1];
  if (last && last.kind === kind && last.status === "streaming") {
    return [...parts.slice(0, -1), { ...last, text: last.text + text }];
  }
  return [...parts, { kind, text, status: "streaming" }];
}

/** 把一段的 status 从 streaming 收到 done（tool part 原样返回） */
function closePart(p: MessagePart): MessagePart {
  return p.kind === "tool" ? p : { ...p, status: "done" as const };
}

/**
 * 一条消息的**纯文本**（按 part 顺序拼接）。
 *
 * ⚠️ 这是**派生值**，不是存字段 —— 存一份 `content` 就是两个事实源。
 * 用途：复制消息、调试面板、搜索；**渲染不要用它**（那会丢掉 tool / thinking）。
 */
export function textOf(message: ChatMessage): string {
  return message.parts
    .filter((p): p is TextPart => p.kind === "text")
    .map((p) => p.text)
    .join("");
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
