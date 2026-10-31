/**
 * **历史消息组装** —— 把库里的事实（扁平消息序列）变成渲染要的形状。
 *
 * 纯函数，不碰 DOM、不碰 ipc ⇒ vitest 能直接测（L1）。
 *
 * ## 两边形状差在哪
 *
 * ```text
 * 库里（事实）                              渲染（`ChatMessage[]`）
 * ─────────────────────────────────────────────────────────────
 * user      "帮我改个 bug"      →   UserMessage { kind:"user", text }
 * assistant "我看看" + tool_calls →  ┐
 * tool      "fn main() {}"        →  ├→ AssistantTurn { iters:[Iter{parts}] }
 * assistant "改好了"             →  ┘
 * ```
 *
 * ## ⭐ 关键规则：第 N 条 assistant 消息 = 第 N 个 iter
 *
 * 这不是猜的 —— `ides-core` 的既有测试钉死了这个对应关系：
 *
 * ```text
 * 2 个 iter → roles = [System, User, Assistant, Tool, Assistant]
 * ```
 *
 * 一个 iter = 一次 LLM 调用 = **一条 assistant 消息**。
 * 所以库里**不需要存 iter 号**（存了就是两份真相），顺序里就有。
 *
 * ## ⚠️ 工具结果怎么归位
 *
 * `role = "tool"` 的消息**自己不是 iter**，它是**前一条 assistant**
 * 那次工具调用的结果。按 `toolCallId` 配对（不能用 name —— 同名工具会并发）。
 *
 * ## ⚠️ 已知缺口：被中断/失败的 iter 会消失
 *
 * 那类 iter 没有产出 assistant 消息（上游 `has_message = false`），
 * 所以组装时看不见。`turn.endReason` 还在，但「是第几个 iter 断的」拿不到。
 *
 * 这不是这里丢的 —— `TurnCtx` 里本来就没有 iter 概念。
 */

import type {
  AssistantTurn,
  ChatMessage,
  Iter,
  MessagePart,
  StoredMessage,
  StoredTurn,
  ToolPart,
  UserMessage,
} from "$lib/ipc";

/**
 * 把一轮的扁平消息组装成「用户消息 + 助手回合」。
 *
 * 返回数组而不是单个对象，因为一轮里理论上有**多条** user 消息
 * （现在不会，但 iter 级中途插嘴后会 —— 那时这里不用改）。
 */
export function turnToChatMessages(turn: StoredTurn): ChatMessage[] {
  const out: ChatMessage[] = [];
  const iters: Iter[] = [];

  /** 当前 iter 里待填结果的工具调用（按 callId 索引） */
  let pendingTools = new Map<string, ToolPart>();

  const flushAssistant = () => {
    if (iters.length === 0) return;
    out.push({
      kind: "assistant",
      // ⚠️ 一个 turn 只产生**一个** `AssistantTurn`（里面装 N 个 iter）。
      //
      // ## ⚠️⚠️ 为什么要加 `hist:` 前缀（2026-10-27 修，真 bug）
      //
      // `turn_id` 在**上游是实例内自增**（不是全局唯一）——见
      // `host.rs::turn_key` 的注释：「上游的 turn_id 是实例内自增」。
      //
      // 后果：
      // ```text
      // 上次运行：库里存了 t1#1 … t1#8
      // 重启后   ：turn_id 又从 1 开始 ⇒ 实时事件带来 t1#1
      // ⇒ 数组里两个 id = "t1#1"
      // ⇒ ChatView 的 `{#each messages as m (m.id)}` 直接抛
      //    each_key_duplicate，**整个聊天区渲染崩溃，消息全看不见**
      // ```
      //
      // ⇒ 历史侧加前缀，把「存过的轮次」和「本次运行的轮次」在 id 空间上分开。
      //    这是**语义区分**，不是给 key 打补丁：它们确实是两种东西。
      //
      // ⚠️ 根治方案（待定，见 issue）：`turn_id` 本该全局唯一
      //    （legion 自己的 `chat_turn.id` 现在是 `{agent}#{turn_id}`，同样
      //    只在一次运行内唯一 —— 审计表 `(agent_id, turn_id, call_id)` 主键
      //    也有跨运行撞车的风险）。那需要动存储或上游，不在这一笔里做。
      id: `hist:${turn.id}`,
      // ⭐ 带上时间 —— 每日分割线要靠它分组（本地时区）
      ...(turn.startedAt ? { at: turn.startedAt } : {}),
      iters: [...iters],
      // 历史消息不可能是 streaming：turn 已经结束了。
      status: turn.endReason === "failed" ? "error" : "done",
      ...(turn.error !== undefined ? { error: turn.error } : {}),
      // ⚠️ `elapsedMs` 不传：库里就是 `undefined`（没测到），
      //    而 `undefined` 在契约里表示「不显示」。不是 0。
      ...(turn.elapsedMs !== undefined ? { elapsedMs: turn.elapsedMs } : {}),
    });
    iters.length = 0;
  };

  for (const m of turn.messages) {
    switch (m.role) {
      case "user": {
        // 用户消息把前面的助手回合「封口」（多条 user = 多段对话）
        flushAssistant();
        const msg: UserMessage = {
          kind: "user",
          id: `${turn.id}#u${out.length}`,
          text: m.content,
          // ⭐ 同 turn 的时间（一轮里的消息都是那一刻开始的）
          ...(turn.startedAt ? { at: turn.startedAt } : {}),
        };
        out.push(msg);
        break;
      }

      case "assistant": {
        // ⭐ 一条 assistant = 一个 iter（见模块文档）
        const parts: MessagePart[] = [];

        // ① 思维链先出现：它是「在说之前想的」，顺序上在前
        if (m.reasoning !== undefined && m.reasoning !== "") {
          parts.push({ kind: "thinking", text: m.reasoning, status: "done" });
        }

        // ② 正文
        if (m.content !== "") {
          parts.push({ kind: "text", text: m.content, status: "done" });
        }

        // ③ 工具调用（结果还没到，先 running）
        pendingTools = new Map();
        for (const c of m.toolCalls) {
          const tp: ToolPart = {
            kind: "tool",
            callId: c.id,
            name: c.name,
            args: c.arguments,
            status: "running",
          };
          parts.push(tp);
          pendingTools.set(c.id, tp);
        }

        iters.push({
          index: iters.length + 1, // 从 1 开始，跟上游 IterStart.iter 一致
          parts,
        });
        break;
      }

      case "tool": {
        // 工具结果 —— 填进对应那一项（**不是**新开 iter）
        const id = m.toolCallId;
        if (id === undefined) break; // 数据坏了，跳过而不是编一个位置
        const tp = pendingTools.get(id);
        if (tp === undefined) break; // 找不到对应的调用（数据不一致），跳过
        tp.result = m.content;
        tp.status = "done";
        pendingTools.delete(id);
        break;
      }

      case "system":
        // system prompt 不给用户看
        break;
    }
  }

  flushAssistant();

  // ⚠️⚠️ **turn 级的 `endReason` 要落到「最后一条 assistant 消息的最后一个 iter」上**
  // （2026-10-31 修，真机反馈）。
  //
  // ## 为什么必须补这一步
  //
  // 两条路径的**层级不一致**：
  //
  // | 路径 | `endReason` 在哪 |
  // |---|---|
  // | **实时流** | `iterDone` 事件 ⇒ **iter 级**（`reducer.ts` 的 `case "iterDone"`） |
  // | **存储** | `chat_turn.end_reason` ⇒ **turn 级**，从来没传给 iter |
  //
  // ⇒ 从库里加载的轮次，`it.endReason` 永远 `undefined`。
  // 于是任何「按 iter 的 endReason 判断」的逻辑（比如 thinking 块该不该展开）
  // **在历史消息上永远不生效** —— 而用户看到的绝大多数轮次都是历史消息。
  //
  // ⭐ **可复用判据**：同一份事实从两条路径进来时，要检查**层级是否一致**。
  // 「实时能看见、刷新就没了」几乎都是这个原因。
  //
  // ## 为什么落到「最后一个」是诚实的
  //
  // 存储里确实不知道「是第几个 iter 断的」（见模块文档的已知缺口）。
  // 但中断的语义是「**停在这里**」—— 后面不可能再有 iter 跑过。
  // ⇒ 最后一个 iter 就是中断发生的位置。这比「不填」更接近事实。
  if (turn.endReason !== undefined) {
    for (let i = out.length - 1; i >= 0; i -= 1) {
      const m = out[i];
      if (m.kind !== "assistant" || m.iters.length === 0) continue;
      const lastIdx = m.iters.length - 1;
      m.iters = [
        ...m.iters.slice(0, lastIdx),
        { ...m.iters[lastIdx], endReason: turn.endReason },
      ];
      break;
    }
  }

  return out;
}

/**
 * 把多轮摘要/详情拼成时间线要的扁平数组。
 *
 * ⚠️ 输入顺序 = **时间正序**（老的在前）。调用方负责倒过来 ——
 * 因为库里 `list_turns` 是「新的在前」（方便翻页），而渲染是老的在上。
 */
export function turnsToChatMessages(turns: StoredTurn[]): ChatMessage[] {
  return turns.flatMap(turnToChatMessages);
}
