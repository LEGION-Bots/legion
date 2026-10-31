import type {
  AgentStreamEvent,
  AssistantTurn,
  ChatMessage,
  Iter,
  MessagePart,
  TextPart,
  ThinkingPart,
  ToolPart,
  UserMessage,
} from "$lib/ipc";

/**
 * 聊天状态机 —— **纯函数，零依赖，可直接单测**（AGENTS.md §4 L1 层）。
 *
 * 为什么不用 class / runes：状态转移是纯逻辑，应该能像数学函数一样被验证。
 * runes 是「怎么让 UI 响应」，不该混进「收到事件后状态怎么变」。
 * 上层的 store（chatStore.svelte.ts）只负责把这里的返回值接到 $state 上。
 *
 * ⚠️ 消息类型定义在**契约**里（`$lib/ipc/contract.ts`）——
 * 因为它是前后端共享的形状，契约是单一事实源。这里只 re-export 方便使用。
 */

export type {
  AssistantTurn,
  ChatMessage,
  Iter,
  MessagePart,
  TextPart,
  ThinkingPart,
  ToolPart,
  UserMessage,
} from "$lib/ipc";

export type ChatState = {
  messages: ChatMessage[];
};

export const emptyState: ChatState = { messages: [] };

/** 追加一条用户消息（本地乐观插入，不等后端） */
export function appendUser(state: ChatState, text: string, id: string): ChatState {
  const msg: UserMessage = { kind: "user", id, text };
  return { messages: [...state.messages, msg] };
}

/**
 * 收到一个流式事件后的状态转移。
 *
 * 全程**不可变**（返回新对象）——这样 Svelte 的 `$derived` 能正确重算，
 * 也让测试可以「给旧状态 + 事件，断言新状态」。
 */
export function applyEvent(state: ChatState, e: AgentStreamEvent): ChatState {
  switch (e.type) {
    case "turnStart":
      return {
        messages: [
          ...state.messages,
          {
            kind: "assistant",
            id: e.turnId,
            iters: [],
            status: "streaming",
          },
        ],
      };

    case "iterStart":
      return mapTurn(state, e.turnId, (t) => ({
        ...t,
        // ⚠️ 用**上游给的 iter 编号**，不是 `iters.length + 1`。
        //    自己数会在「某个 iter 没产生任何 part 被跳过」时错位，
        //    而编号一旦和 upsteam 对不上，排查时就分不清是哪一轮。
        iters: [...t.iters, { index: e.iter, parts: [] }],
      }));

    case "delta":
      return mapIter(state, e.turnId, e.iter, (it) => ({
        ...it,
        parts: appendDelta(it.parts, "text", e.text),
      }));

    case "thinkingDelta":
      return mapIter(state, e.turnId, e.iter, (it) => ({
        ...it,
        parts: appendDelta(it.parts, "thinking", e.text),
      }));

    case "toolCall":
      return mapIter(state, e.turnId, e.iter, (it) => ({
        ...it,
        parts: [
          ...it.parts,
          {
            kind: "tool" as const,
            callId: e.callId,
            name: e.name,
            args: e.args,
            status: "running" as const,
          },
        ],
      }));

    case "toolResult":
      return mapTurn(state, e.turnId, (t) => ({
        ...t,
        // ⚠️ **按 callId 精确定位，不能按 name** —— 同名工具会并发。
        // 曾经写成 `map(t => t.name === e.name && t.status === "running")`：
        // 两个 read_file 并发时，前一个的结果会写进**所有**同名项（污染全部），
        // 后一个结果到达时全都已 done ⇒ 不匹配 ⇒ 直接丢弃。
        //
        // 也不按 `e.iter` 定位：工具可能跨 iter 返回吗？不会，但**按 callId 找是
        // 唯一不依赖「事件顺序」的定位方式**，而事件到达顺序上游不保证
        // （并发工具的 ToolStart 明确说「到达顺序不保证」）。
        iters: t.iters.map((it) => ({
          ...it,
          parts: it.parts.map((p) =>
            p.kind === "tool" && p.callId === e.callId
              ? {
                  ...p,
                  result: e.result,
                  // `ok = false` = 执行失败 / 未知工具 / 被用户中断 —— 三种都不是「成功」
                  status: e.ok ? ("done" as const) : ("error" as const),
                  detail: e.detail || undefined,
                  // ⭐ 真耗时，叙事化呈现要用（演慢可以，编数不行）
                  elapsedMs: e.elapsedMs,
                }
              : p,
          ),
        })),
      }));

    case "iterDone":
      // ⚠️ 这里**不做任何删减**，只记 ending reason。
      //    `hasMessage === false` 的含义是「上游没产出一条 assistant 消息」，
      //    但这次迭代里**可能已经有 thinking part 了** —— 那是内容，不能丢。
      //    「整个 iter 空 ⇒ 不渲染圆点」是**渲染层**的决定（结构上保留真实事件）。
      //    （上游对本字段的注释也明确：`has_message=true` 但正文为空时不能删，
      //      那是「只有思维链」，删了用户什么都看不见。）
      return mapIter(state, e.turnId, e.iter, (it) => ({
        ...it,
        // 正常结束 = `endReason` 不出现（不显示任何提示）
        endReason: e.endReason,
      }));

    case "done":
      return mapTurn(state, e.turnId, (t) => ({
        ...t,
        // ⚠️ **收口所有还在流的 part**：这一轮定稿了，里面每一段都得定稿。
        // 漏掉的话 text part 会永远停在 streaming ⇒ 光标一直闪（哪怕早结束了）。
        iters: t.iters.map((it) => ({ ...it, parts: it.parts.map(closePart) })),
        status: "done" as const,
        // 掐表的一方给的耗时。缺席（历史消息）= 不显示，不做兜底。
        elapsedMs: e.elapsedMs,
      }));

    case "error":
      return mapTurn(state, e.turnId, (t) => ({
        ...t,
        iters: t.iters.map((it) => ({ ...it, parts: it.parts.map(closePart) })),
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
  if (message.kind === "user") return message.text;
  return message.iters.flatMap((it) => it.parts).filter(isText).map((p) => p.text).join("");
}

function isText(p: MessagePart): p is TextPart {
  return p.kind === "text";
}

/** 这条消息里是否存在这种 kind 的 part（渲染层决定 thinking 默认展开/折叠用） */
export function hasPart(message: ChatMessage, kind: MessagePart["kind"]): boolean {
  if (message.kind === "user") return false;
  return message.iters.some((it) => it.parts.some((p) => p.kind === kind));
}

/**
 * ⭐ **thinking（思维链）块该不该默认展开**（2026-10-31 修）。
 *
 * ## 三档判据
 *
 * | 场景 | `hasText` | `isAborted` | 展开? |
 * |---|---|---|---|
 * | 有正文 | true | 任意 | ❌ 折叠（默认形态） |
 * | 流式中 / 只有思维链没正文 | false | false | ✅ 展开 |
 * | ⚠️ **被 abort** | false | **true** | ❌ 折叠 |
 *
 * ⚠️ **`isAborted` 是消息级的，不是 iter 级的**（2026-10-31 第二次真机反馈）。
 * abort 是 turn 级事实，但只落在最后一个 iter 上 —— 逐 iter 判会让
 * 前几个思维链照旧摊着，看起来像"修了一半"。见调用方 `ChatMessage.svelte`
 * 的 `isAborted` $derived。
 *
 * ## 为什么每一档是这样
 *
 * - **有正文就折叠**：思维链是过程，正文才是结果。摊开会把聊天冲掉。
 * - **没正文要展开**：模型只给了 reasoning 没给正文时，折叠起来就是
 *   一个**空白气泡**（用户什么都看不见，以为坏了）。
 * - ⚠️ **abort 要折叠**：用户点「停止」= **他不想再看这轮了**。
 *   还给他摊开一大块推理过程，反直觉。
 *   （原来是「没正文就展开」，于是被 abort 的 turn 一直摊着 —— 真机反馈出来的。）
 *
 * ## 为什么是**消息级**的 `hasText`，不是逐 iter
 *
 * 一个 turn 可能有多个 iter。逐 iter 判「这一轮算不算空」会让
 * 同一条消息里的思维链**折叠状态参差不齐**，看起来很奇怪。
 * ⇒ 整条消息有任正文 ⇒ 全折叠。这是有意的。
 */
export function shouldExpandThinking(hasText: boolean, isAborted: boolean): boolean {
  if (hasText) return false;
  // ⚠️ 用户主动打断 ⇒ 折叠。判据不是"有没有内容"，是"用户还想不想看"。
  if (isAborted) return false;
  return true;
}

/**
 * 消息里所有 part 的扁平视图（**渲染不要用它**）。
 * 用途：调试面板回显、测试断言「整条消息的 part 顺序」。
 */
export function allParts(message: ChatMessage): MessagePart[] {
  return message.kind === "user" ? [] : message.iters.flatMap((it) => it.parts);
}

/**
 * 有没有 turn 正在生成（决定 STOP 按钮出不出现）。
 *
 * # ⚠️ 必须找**最后一条 assistant**，不能用 `messages[last]`
 *
 * 因为**用户可以在生成中插嘴**：`send()` 是乐观追加（点发送立刻画气泡），
 * 所以插嘴之后数组长这样：
 *
 * ```text
 * [..., {kind:"assistant", status:"streaming"}, {kind:"user"}]
 *                                             ↑ last 是 user
 * ```
 *
 * 只看 `messages[last]` 会得出「没在生成」⇒ **STOP 按钮在 agent 还在干活时消失**，
 * 而用户这时候恰恰最需要它。
 *
 * 这个 bug 会表现得像「偶尔点不到 STOP」，最难查 —— 所以钉一条测试。
 *
 * # 为什么不问 `agentIsBusy`
 *
 * 那是「内核忙不忙」的**另一个事实源**。前端已经有 `AssistantTurn.status`
 * （事件驱动、跟渲染同一个源），再引一个就会出现「按钮说在跑、气泡说完了」。
 * **一个值两个事实源就是错。**
 */
export function isStreaming(messages: ChatMessage[]): boolean {
  // 从后往前找第一条 assistant —— 用户消息可能追加在它后面（插嘴）
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m.kind === "assistant") return m.status === "streaming";
  }
  // 一条 assistant 都没有 = 还没开始生成
  return false;
}

function mapTurn(
  state: ChatState,
  id: string,
  fn: (t: AssistantTurn) => AssistantTurn,
): ChatState {
  return {
    messages: state.messages.map((m) =>
      m.kind === "assistant" && m.id === id ? fn(m) : m,
    ),
  };
}

function mapIter(
  state: ChatState,
  turnId: string,
  iter: number,
  fn: (it: Iter) => Iter,
): ChatState {
  return mapTurn(state, turnId, (t) => ({
    ...t,
    iters: t.iters.map((it) => (it.index === iter ? fn(it) : it)),
  }));
}
