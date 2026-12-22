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
  // ⚠️ **不写 `at`** —— 这一刻引擎还没开跑，不知道这一轮算哪一天。
  //    等 `turnStart` 到了由 `backfillUserAt()` 补（见下）。
  const msg: UserMessage = { kind: "user", id, text };
  return { messages: [...state.messages, msg] };
}

/**
 * 给尾部**还没定日**的 user 消息补上 `at`。
 *
 * ## 为什么需要回填
 *
 * user 气泡是乐观插入的（点了发送立刻画），那一刻这一轮还不存在 ——
 * 引擎什么时候开跑是后端队列说了算。所以 `appendUser` 写不出 `at`。
 *
 * ## 为什么用 `turnStart` 的时刻，**不是发送时刻**
 *
 * 两者之间隔着后端队列（土狼时间还会合并连发）。`23:59:58` 发、
 * `00:00:03` 才跑是常态 —— 用发送时刻的话，同一轮会被每日分割线
 * 从中间切成两半。用 `turnStart` 则跟 `history.ts` **完全同形**
 * （那边也是 `turn.startedAt`），刷新前后不会变样。
 *
 * ## 只补尾部连续的那几条
 *
 * 连发的几条输入会被合并成**同一轮** ⇒ 它们是同一个时间。
 * 碰到 assistant 就停：再往前不是这一轮的用户输入了。
 */
function backfillUserAt(messages: ChatMessage[], at: string): ChatMessage[] {
  const out = [...messages];
  for (let i = out.length - 1; i >= 0; i--) {
    const m = out[i];
    if (!m || m.kind !== "user") break;
    if (!m.at) out[i] = { ...m, at };
  }
  return out;
}

/**
 * 收到一个流式事件后的状态转移。
 *
 * 全程**不可变**（返回新对象）——这样 Svelte 的 `$derived` 能正确重算，
 * 也让测试可以「给旧状态 + 事件，断言新状态」。
 */
export function applyEvent(state: ChatState, e: AgentStreamEvent): ChatState {
  switch (e.type) {
    case "turnStart": {
      // ⭐ 这一轮算哪一天，在这里落定（2026-11-20）。
      //
      // 两件事一起做：**给尾部 user 回填** + **给新 assistant 带上** ——
      // 两者必须是同一个值（`contract.ts` 的 `AssistantTurn.at` 注释钉着这条）。
      const at = e.at;
      const msgs = at ? backfillUserAt(state.messages, at) : state.messages;
      return {
        messages: [
          ...msgs,
          {
            kind: "assistant",
            id: e.turnId,
            ...(at ? { at } : {}),
            iters: [],
            status: "streaming",
          },
        ],
      };
    }

    case "iterStart": {
      // ⭐⭐ **中途插嘴 ⇒ 封口当前段、另起一个气泡**（2026-11-01）
      //
      // ## 问题
      //
      // 原来一个 turn 只用**一条** assistant 消息（id = turnId），所有 iter
      // 往里追加。用户插嘴时 `appendUser` 把 user 消息插到了它后面，于是渲染出来是：
      //
      // ```text
      // assistant 块：思考… / 跑第1个 / 跑第2个 /   ← 跨过 user 还在继续
      //   user：「嘻嘻」
      // assistant 块：第2个完成… / 第3个…          ← 还是同一个块
      // ```
      //
      // 视觉上那条 user 像被夹在助手内容**中间**，读不出「这里是两段对话」。
      //
      // ## 判据：**数组里 user 的位置就是分界**，不需要额外字段
      //
      // `messages` 的顺序本身已经表达了「他插在哪儿」。所以只要在 `iterStart`
      // 时问一句：**当前段后面还有没有 user 消息？**
      //
      // - 有 ⇒ 那一轮被插嘴切断了 ⇒ 新开一段
      // - 没有 ⇒ 照旧往当前段追加
      //
      // ⚠️ 这也顺带保证了**实时和历史同形**：`history.ts` 组历史时，
      //    `case "user"` 会 `flushAssistant()` 把前面的内容封口，切出来的
      //    就是 user/assistant/user/assistant 交替。两边现在一致了。
      const lastIdx = lastSegmentIndex(state.messages, e.turnId);
      if (lastIdx < 0) {
        // 没收到 turnStart 就先来了 iterStart —— 上游不会这样，但别崩
        return state;
      }
      const cutByUser = state.messages
        .slice(lastIdx + 1)
        .some((m) => m.kind === "user");

      if (cutByUser) {
        const prev = state.messages[lastIdx] as AssistantTurn;
        // ⚠️ **插嘴不会再产生 `turnStart`** —— 同一个 turn 还在跑，只是切段。
        //    所以新段的 `at` 只能从被封口的那一段继承；插嘴的 user 消息
        //    同样没有 `at`，也在这里一起补。少了这一步，插嘴之后的段
        //    在每日分割线上就成了「不知道是哪天」。
        const at = prev.at;
        const between = state.messages.slice(lastIdx + 1);
        return {
          messages: [
            // 前一段**收口**：它的输出到插嘴那一刻就结束了。
            // 不收的话会一直显示「正在输入」，而它其实已经不再长了。
            ...state.messages.slice(0, lastIdx),
            sealTurn(prev),
            // ⚠️ 这一段是**用户插进来的那些消息**，不能丢 —— 它们本身就是分界。
            ...(at ? backfillUserAt(between, at) : between),
            {
              kind: "assistant" as const,
              // ⚠️ id 必须唯一（`{#each (m.id)}` 见重复 key 直接抛错，
              //    2026-11-01 真机炸过一次 —— 那次是历史侧，同一个病）。
              //    第一段沿用 turnId（保持既有行为），后续段才是 `#s{k}`。
              id: segmentId(e.turnId, countSegments(state.messages, e.turnId)),
              ...(at ? { at } : {}),
              iters: [{ index: e.iter, parts: [] }],
              status: "streaming" as const,
            },
          ],
        };
      }

      return mapTurn(state, e.turnId, (t) => ({
        ...t,
        // ⚠️ 用**上游给的 iter 编号**，不是 `iters.length + 1`。
        //    自己数会在「某个 iter 没产生任何 part 被跳过」时错位，
        //    而编号一旦和 upsteam 对不上，排查时就分不清是哪一轮。
        iters: [...t.iters, { index: e.iter, parts: [] }],
      }));
    }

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
            /**
             * ⭐ #583：起点由 `enrich()` 已经塞在事件上了，这里只是**搬运**。
             *
             * ⚠️**不能在这里写 `performance.now()`** —— reducer 是纯函数
             * （本文件顶部第一句：「纯函数，零依赖，可直接单测」），
             * 而 `performance.now()` 是个不确定性源：每调一次结果不同，
             * 于是「同一个 state + 同一个事件 ⇒ 同一个结果」不成立了。
             *
             * ⇒ 副作用留在 store 的 `enrich()`（那里已经在给 turn 计时）。
             */
            ...(e.startedAt !== undefined ? { startedAt: e.startedAt } : {}),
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

    case "done": {
      // ⚠️ **收口这个 turn 的所有段**，不只是最后一段。
      //
      // 被插嘴切断的段通常在 `iterStart` 时就 seal 过了；但有一种情况 seal 不到：
      // 用户插完嘴，agent **直接结束了 turn**（没有新的 iterStart）——
      // 那段会永远停在 streaming，光标一直闪。
      //
      // 耗时只给**最后一段**：界面上它显示在整轮末尾，前面的段不该各带一个。
      const last = lastSegmentIndex(state.messages, e.turnId);
      return {
        messages: state.messages.map((m, i) => {
          if (m.kind !== "assistant" || !isSegmentOf(m.id, e.turnId)) return m;
          const closed: AssistantTurn = {
            ...m,
            iters: m.iters.map((it) => ({ ...it, parts: it.parts.map(closePart) })),
            status: "done" as const,
          };
          // ⭐ `lastFinish` 挂 turn 级（跟 `elapsedMs` 一样只给最后一段）——
          //    它是「这一轮最终那条回复怎么了」，不是每次迭代的事。
          //
          // ⚠️ 显式写 `undefined` 而不是省略：`done` 可能带 `lastFinish`，
          //    也可能不带（正常收尾）。带的时候必须落到 turn 上，否则
          //    「实时看得见、一刷新就没了」—— 历史走 history.ts 的字段。
          // ⭐ `usage` 跟 `lastFinish` 同层、同样只给最后一段（turn 级）。
          //    ⚠️ 必须走实时通路（不能只靠落库）：否则「实时看得见、刷新就没了」，
          //       历史走 history.ts 的 `turn.usage`（同一个结构）。
          return i === last
            ? {
                ...closed,
                elapsedMs: e.elapsedMs,
                lastFinish: e.lastFinish,
                usage: e.usage,
              }
            : closed;
        }),
      };
    }

    case "error": {
      const last = lastSegmentIndex(state.messages, e.turnId);
      return {
        messages: state.messages.map((m, i) => {
          if (m.kind !== "assistant" || !isSegmentOf(m.id, e.turnId)) return m;
          const failed: AssistantTurn = {
            ...m,
            iters: m.iters.map((it) => ({ ...it, parts: it.parts.map(closePart) })),
            status: "error" as const,
          };
          /*
           * 错误信息只挂在最后一段（那是「这一轮怎么结束的」，属于末尾）。
           *
           * ⭐ `elapsedMs` 跟 `done` 同义（2026-11-09）：错误轮次也要有耗时，
           *    这样「执行中 → 出错」跟「执行中 → 完成」走同一条显示路径
           *    （`<ElapsedTicker>` 拿到 fallback 就定格，不管这轮是怎么结束的）。
           */
          return i === last
            ? { ...failed, error: e.detail, elapsedMs: e.elapsedMs }
            : failed;
        }),
      };
    }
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

// ── 一个 turn 可能被插嘴切成多段（见 `iterStart`） ──

/**
 * 这条 assistant 是不是属于 `turnId` 这个 turn？
 *
 * 第一段沿用 `turnId` 当 id（保持既有行为），插嘴切出来的后续段是 `{turnId}#s{k}`。
 *
 * ⚠️ 判据必须用 `startsWith(\`${turnId}#s\`)`，**不能**用裸 `startsWith(turnId)` ——
 * `t1#1` 和 `t1#10` 会互相误判（`"t1#10".startsWith("t1#1") === true`）。
 */
function isSegmentOf(id: string, turnId: string): boolean {
  return id === turnId || id.startsWith(`${turnId}#s`);
}

/**
 * 段 id → 它属于哪一轮。
 *
 * ```
 * "t1#3"      → "t1#3"     （第一段，沿用 turnId）
 * "t1#3#s2"   → "t1#3"     （插嘴切出来的后续段）
 * ```
 *
 * ⭐ 为什么要这个函数：**段 id 的格式只该有一个地方知道**。
 * `<ElapsedTicker>` 要拿 `turnId` 去查起点，但它拿到的是 `message.id`
 * （可能是段 id）—— 让每个调用方自己 `split("#s")` 就是格式泄漏，
 * 将来改格式会静默漏掉一处。
 */
export function turnIdOf(id: string): string {
  const i = id.indexOf("#s");
  return i > 0 ? id.slice(0, i) : id;
}

/** 这个 turn 的**最后一段**在 `messages` 里的下标（没有则 -1） */
function lastSegmentIndex(messages: readonly ChatMessage[], turnId: string): number {
  for (let i = messages.length - 1; i >= 0; i--) {
    const m = messages[i];
    if (m.kind === "assistant" && isSegmentOf(m.id, turnId)) return i;
  }
  return -1;
}

/** 这个 turn 已经有几段了（第一段算 1） */
function countSegments(messages: readonly ChatMessage[], turnId: string): number {
  let n = 0;
  for (const m of messages) {
    if (m.kind === "assistant" && isSegmentOf(m.id, turnId)) n++;
  }
  return n;
}

/** 第 k 段的 id（k=0 沿用 turnId，保持既有行为） */
function segmentId(turnId: string, k: number): string {
  return k === 0 ? turnId : `${turnId}#s${k}`;
}

/**
 * 把一段**收口**：后续不会再往它里面写了。
 *
 * 用于「用户插嘴把这一段切断」—— 不收的话它一直显示「正在输入」，
 * 而它其实已经停在那儿不动了。
 */
function sealTurn(t: AssistantTurn): AssistantTurn {
  return {
    ...t,
    iters: t.iters.map((it) => ({ ...it, parts: it.parts.map(closePart) })),
    // ⚠️ `done` 而不是新造一个 `sealed` 状态：**这一段**确实讲完了，
    //    跟整个 turn 结不结束是两件事（turn 级的终态在最后一跳才写）。
    status: "done",
  };
}

/**
 * 把事件作用到 turn 的**最后一段**上。
 *
 * ⚠️ 为什么不是「所有段」：`delta` / `toolResult` 这些属于**当前正在写的**
 * 那一段。被插嘴切断的旧段已经定稿，不该再被改动。
 */
function mapTurn(
  state: ChatState,
  turnId: string,
  fn: (t: AssistantTurn) => AssistantTurn,
): ChatState {
  const idx = lastSegmentIndex(state.messages, turnId);
  if (idx < 0) return state;
  return {
    messages: state.messages.map((m, i) =>
      i === idx && m.kind === "assistant" ? fn(m) : m,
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
