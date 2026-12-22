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
 * 返回数组而不是单个对象，因为一轮里**确实会有多条** user 消息 ——
 * iter 级中途插嘴之后，一个 turn 里会夹着好几条 user（2026-11-01 实测：
 * 一轮 10 个 sleep 的测试里插了 3 次嘴，落盘是 23 条消息里 4 条 user）。
 *
 * ⚠️ 所以这里**不只是「多条 user」**：一个 turn 会被切成**多段 assistant**。
 *    id 必须能区分这些段，否则 `{#each}` 直接 `each_key_duplicate`
 *    （见 `flushAssistant` 里 id 的来历）。
 */
export function turnToChatMessages(turn: StoredTurn): ChatMessage[] {
  const out: ChatMessage[] = [];
  const iters: Iter[] = [];

  /**
   * 当前这段 assistant 的**起始消息下标**（`-1` = 还没开段）。
   *
   * ⭐ 用来生成**唯一且稳定**的 id —— 见下面 `flushAssistant` 的注释。
   */
  let segStart = -1;

  /** 当前 iter 里待填结果的工具调用（按 callId 索引） */
  let pendingTools = new Map<string, ToolPart>();

  const flushAssistant = () => {
    if (iters.length === 0) {
      segStart = -1;
      return;
    }
    out.push({
      kind: "assistant",
      // ## id 的来历（两次真 bug，都撞的是 `each_key_duplicate`）
      //
      // ### ① 2026-10-27：跨运行撞车 ⇒ 加 `hist:` 前缀
      //
      // `turn_id` 在**上游是实例内自增**（不是全局唯一）。重启后从 1 重来，
      // 库里的 `hist` 和实时事件就有机会撞上同一个 id。
      // ⇒ 前缀把「存过的轮次」和「本次运行的轮次」在 id 空间上分开。
      //
      // ### ② 2026-11-01：**一个 turn 里有多段 assistant** ⇒ 加 `#m<下标>`
      //
      // 插嘴上线的当天就炸了（真机报 `each_key_duplicate`：
      // `hist:t1#1793491516069#2` 在 indexes 1 和 3 重复）。
      //
      // 落盘是**一个 turn 一行**，`messages` 里塞着整轮的全部消息。
      // 插嘴会在中途插入 user ⇒ 下面的 `case "user"` 会 `flushAssistant()`
      // 把前面的助手内容封口。于是一个 turn 被切成**多段**：
      //
      // ```text
      // 库里：user / assistant / tool / assistant / user(插嘴) / assistant / …
      // 组装：user │ assistant(段1) │ user(插嘴) │ assistant(段2) │ …
      //        ↑ 只加 hist: 的话，段1 和段2 的 id 都是 `hist:<turn>` ⇒ 撞车
      // ```
      //
      // ⇒ 用**这段在 `turn.messages` 里的起始下标**做后缀。
      //    下标天生唯一、且只由数据决定（同一份数据怎么算都一样），
      //    不依赖遍历状态 ⇒ 稳定。**这是 id 的语义：它标识「从哪条消息开始的这一段」。**
      //
      // ⚠️ 根治方向（另议，不在这一笔）：`turn_id` 本该全局唯一
      //    （`chat_turn.id` 现在是 `{agent}#{run}#{turn}`，同样只在一次运行内唯一）。
      //    那需要动存储或上游。
      id: `hist:${turn.id}#m${segStart}`,
      // ⭐ 带上时间 —— 每日分割线要靠它分组（本地时区）
      ...(turn.startedAt ? { at: turn.startedAt } : {}),
      iters: [...iters],
      // 历史消息不可能是 streaming：turn 已经结束了。
      status: turn.endReason === "failed" ? "error" : "done",
      ...(turn.error !== undefined ? { error: turn.error } : {}),
      // ⚠️ `elapsedMs` 不传：库里就是 `undefined`（没测到），
      //    而 `undefined` 在契约里表示「不显示」。不是 0。
      ...(turn.elapsedMs !== undefined ? { elapsedMs: turn.elapsedMs } : {}),
      // ⭐ v5 的新事实：**直接从 turn 上带过去**，不用「下传到最后一个 iter」的补丁。
      //
      // 判据：`lastFinish` 在存储里本来就是 **turn 级**（`chat_turn.last_finish`），
      // 跟实时流 `done.lastFinish` 落到的层级一致 ⇒ 两条路径天然对齐，
      // 不会重演 `endReason` 那次「实时有、刷新没」（见下方那段说明）。
      ...(turn.lastFinish !== undefined ? { lastFinish: turn.lastFinish } : {}),
      // ⭐ 本轮 token 用量 + 估算费用（#1593）—— 跟 `done.usage` 同一个结构、
      //    同一个层级（turn 级）⇒ 实时跟刷新后长得一样。
      ...(turn.usage !== undefined ? { usage: turn.usage } : {}),
    });
    iters.length = 0;
    segStart = -1;
  };

  for (let i = 0; i < turn.messages.length; i++) {
    const m = turn.messages[i];
    switch (m.role) {
      case "user": {
        // ⭐⭐ **引擎注入的「用户消息」不是人说的话 ⇒ 不生成气泡**（ides-core#18）
        //
        // 最典型的是 `ABORT_NOTICE`（用户按停止后引擎插的告知）。它在协议上
        // 必须是 `role: user`（LLM 只认 user 能接收运行时输入），但渲染成
        // 蓝色气泡就是**冒充用户说话** —— 用户看到自己没打过的一大段字。
        //
        // ⚠️ 为什么不用 `content.startsWith("[IMPORTANT]")` 判断：
        //    上游文案一改就静默失效；而且用户真打一行 `[IMPORTANT]` 开头会被误伤。
        //    这里是**结构判断**（`origin`），不是文本匹配。
        //
        // ⚠️ 也**不 flush** —— 注入消息不构成对话分界。
        //    （它不是用户插入的话，前后本该是同一段叙述。）
        if (m.origin === "injected") break;

        // 用户消息把前面的助手回合「封口」（多条 user = 多段对话）
        flushAssistant();
        const msg: UserMessage = {
          kind: "user",
          // 同 assistant：用**在 turn.messages 里的下标**做 id。
          // 原来是 `${turn.id}#u${out.length}` —— 也能用，但它依赖 `out` 的长度，
          // 是「遍历状态」而不是「数据本身」。统一成下标更直白，也不会因为
          // 将来少 push 一个东西就错位。
          id: `hist:${turn.id}#m${i}`,
          text: m.content,
          // ⭐ 同 turn 的时间（一轮里的消息都是那一刻开始的）
          ...(turn.startedAt ? { at: turn.startedAt } : {}),
        };
        out.push(msg);
        break;
      }

      case "assistant": {
        // ⭐ 一条 assistant = 一个 iter（见模块文档）
        // 这一段的第一条 assistant 消息，记下它的下标当 id 后缀。
        if (segStart < 0) segStart = i;
        const parts: MessagePart[] = [];

        // ① 思维链先出现：它是「在说之前想的」，顺序上在前
        //
        // ⚠️⚠️ 判据用 typeof，不是逐个排除（2026-11-08 真机踩过，代价很大）
        //
        // 原判据 `!== undefined && !== ""` **漏了 null** —— 而真实数据里
        // reasoning 有 **21.4%（174/813）是 null**（不是 undefined、不是 ""）。
        //
        // 后果：造出 `text: null` 的 thinking part，而 ThinkingPart.text 的类型
        // 写的是 string —— **类型骗了所有人**。下游任何 text.split() / .replace()
        // 都抛 TypeError，整棵聊天树渲染挂掉。
        // 表现：页面显示「还没有消息」，但数据其实有 82 轮 —— 极难定位。
        //
        // ⇒ 判据写成「**非空字符串**」，把 undefined / null / "" 一起挡掉；
        //   逐个列举的写法下次再多个 false / 0 又会漏。
        if (typeof m.reasoning === "string" && m.reasoning !== "") {
          parts.push({ kind: "thinking", text: m.reasoning, status: "done" });
        }

        // ② 正文
        if (typeof m.content === "string" && m.content !== "") {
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
