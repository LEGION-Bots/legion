import { ipc, type AgentStreamEvent, type UnlistenFn } from "$lib/ipc";
/**
 * ⭐ **直接复用聊天区折叠块那套取法**（`trace.ts`）。
 *
 * 判据（煊 2026-11-12）：「学习 chatmessage 折叠块 murmur 的做法，
 * 他永远只截第一行然后直接覆盖，不 append 的。」
 *
 * 两处必须**同一份实现**，否则侧栏和聊天区会对同一轮显示出两句话 ——
 * 用户一眼就看出不一致。
 */
import { clamp, MURMUR_MAX } from "./trace";

/**
 * **murmur（咕哝）—— 每个 agent 正在说的最新一句话**（issue #414）。
 *
 * ## 它解决的是什么
 *
 * 侧栏「伙伴」每项的第二行原来是 `online` 三态，而 `online` 从来没数据源
 * ⇒ 永远显示 `—`。煊（2026-11-12）：
 *
 * > 其实这块主要是告诉用户 agent 的**意图**，他在**自言自语什么**。
 *
 * 所以这一行要的是「它现在在嘟囔啥」，不是「它在跑哪个工具」。
 *
 * ## ⚠️ 为什么是**独立 store**，不塞进 `chatStore`
 *
 * `chatStore` 只保留**用户打开过**的 agent 的完整对话态：
 *
 * ```ts
 * // chatStore.svelte.ts:150
 * const entry = byAgent[owner];
 * if (!entry) return;   // 从没打开过 ⇒ 不缓存
 * ```
 *
 * 那个丢法是**对的** —— 不能为了侧栏一行字给每个 agent 建一份完整 chat state
 * （一轮 49.7 KB，十几个 agent 就是 MB 级）。
 *
 * ⇒ 侧栏要的东西**比 chat state 少得多**：一句 64 字的文本 + 两个布尔。
 *   单独一个 `Map<agentId, MurmurEntry>` 就够。
 *
 * ## 数据源已经是现成的（后端一行没改）
 *
 * `src-tauri/src/agent_cmds.rs:56` 的 `TauriSink` 是**每个 agent 一个实例**，
 * 全都 `emit("agent:stream")` 到同一个事件名（注释原话「事件是**汇聚**出来的」），
 * 每条事件带 `agentId` ⇒ 订阅一次就拿到**所有** agent 的流。
 *
 * ⇒ 这里跟 `chatStore` listen 同一个事件名，互不干扰
 *   （Tauri 的 `listen` 和 mock 的 `MockBus` 都支持多订阅者）。
 */

/**
 * 单个 iter 的正文缓冲上限。
 *
 * ## ⚠️ 为什么是「每个 iter」而不是「整轮」
 *
 * 这是这个文件**最重要的一条**（2026-11-12 煊实测报的 bug 的根因）。
 *
 * 第一版是**跨 iter 累加**：一个 turn 里 iter1 说完、iter2 接着说，
 * 两段文本 append 到同一个 buffer 里。后果：
 *
 * ```
 * buffer = "我看清楚了。先别猜 —— 对着本地 shadcn 的 dialog 组件比。"   ← iter1
 *        + "找到了关键嫌疑：我们不引 preflight…"                      ← iter2
 * ```
 *
 * 侧栏那一行只有 ~14 个中文字的宽度，`truncate` 从**右边**省略
 * ⇒ **用户永远看到 iter1 的开头**，哪怕 iter2 早就说完了。
 *
 * 煊的原话：「右边聊天里其实你已经 murmur 了很多了，左边 agent item
 * 下面还是第一跳 murmur」—— **不是没更新，是更新的部分被省略号吃掉了。**
 *
 * ## ✅ 正确形状：每个 iter 一条，跟聊天区折叠块一样
 *
 * `trace.ts` 的 `murmurs` 是**一个 iter 一条**（`murmurs.push(murmur)`），
 * 渲染时滚到最后一条 —— 所以聊天区永远显示当前那个 iter 的话。
 *
 * ⇒ 这里照抄：`iterStart` 时**清空** buffer，每个 iter 从零开始。
 *    iter2 一开始，侧栏那句立刻换成 iter2 的内容 —— 这就是「跟上」。
 *
 * ## 为什么单个 iter 可以攒全量
 *
 * 一个 iter 的正文是**过渡语**（`trace.ts` 实测：长度中位数 62 字），
 * 不是整轮的几万字。攒全量再 `clamp` 完全没问题。
 * 上限 4096 只是防御 —— 万一某个 iter 吐了几千字，别让 buffer 无限长。
 */
const ITER_BUFFER_MAX = 4096;

/** 一个 agent 的咕哝状态。 */
export type MurmurEntry = {
  /**
   * 当前这句话。
   *
   * ⚠️ 是**单个 iter** 的内容（压成单行、≤ `MURMUR_MAX` 字），
   * 不是整轮的累积 —— 见 `ITER_BUFFER_MAX` 那段说明。
   */
  text: string;
  /**
   * 现在是否在跑。
   *
   * ⚠️ 目前 UI **没有**用它（煊只要「文本 + 红点」）。留着是因为
   * 「正在跑」和「跑完了」在语义上是两件事，将来要加一个转圈或
   * 呼吸点时不至于回头改 store 的形状。
   */
  streaming: boolean;
  /**
   * 有待消的**红点** ——「它干完了，但你还没回来看」。
   *
   * 判据（煊 2026-11-12 拍板）：
   * - **只在「你不在看那个 agent」时**置真（正在看还冒红点 = 噪音）
   * - **点开就消**（`setCurrent()` 里清）
   */
  pending: boolean;
};

const blank = (): MurmurEntry => ({ text: "", streaming: false, pending: false });

/**
 * murmur store —— 侧栏「伙伴」第二行的数据源。
 *
 * ⚠️ 它**不持有消息**、**不做 reducer**、**不进历史**。
 * 它只是一个「订阅事件 → 留一句话」的轻量观察者。
 */
export function createMurmurStore() {
  /**
   * `agentId → 它的咕哝`。
   *
   * ⚠️ 跟 `chatStore` 的 `byAgent` 不同，这里用**原地赋值**（`entries[id] = next`）
   * 而不是整表替换：`delta` 是高频事件，整表替换会让所有读 `entries` 的
   * 订阅者都重跑一遍。原地改只惊动**那一个 id** 的读者。
   */
  let entries = $state<Record<string, MurmurEntry>>({});

  /**
   * 用户**正在看**哪个 agent。
   *
   * ⚠️ 这个值的唯一用途是决定「要不要置红点」—— 它不参与渲染。
   * 由 `App.svelte` 在切会话时 `setCurrent()` 喂进来
   * （跟 `chatStore.setAgent()` 同一个时机）。
   */
  let currentAgentId = "";

  /**
   * 每个 agent **当前 iter** 的正文缓冲（非响应式 —— 它只是算 murmur 的原料）。
   *
   * ⚠️ 不放 `$state`：这个值变了**不需要**重渲染，重渲染该由 `entries` 触发。
   *    放进去反而会让每个 delta 多一次无意义的依赖失效。
   *
   * ⚠️ **`iterStart` 会清它** —— 那正是「每个 iter 一条」的实现方式。
   */
  const iterBuf = new Map<string, string>();

  let unlisten: UnlistenFn | null = null;

  /** 改一个 agent 的条目（不存在就建） */
  function touch(id: string, patch: Partial<MurmurEntry>) {
    entries[id] = { ...(entries[id] ?? blank()), ...patch };
  }

  /**
   * ⭐ **把这一段的 murmur 算出来**（每个 iter 一份，不跨 iter 累积）。
   *
   * ## 取法直接复用聊天区折叠块的 `clamp()`
   *
   * `trace.ts` 的 `clamp()` 干两件事：
   *   ① `replace(/\s+/g, " ")` —— **压成单行**（换行变空格）
   *   ② 超过 max 就从头截断 + `…`
   *
   * 那正是煊要的「只截第一行」：一个 iter 的过渡语通常就一句，
   * 压成单行后取开头 64 字，侧栏和聊天区折叠块显示的是**同一句话**。
   *
   * ## ⚠️ 为什么不自己写「取最后一行」
   *
   * 第一版是「512 字符尾缓冲 + 取最后一个 `\n` 之后」——
   * 在跨 iter 累积的前提下，那个「最后一行」是拼接后整段的尾巴，
   * 再被 CSS 从右边截断，用户看到的还是最开头。绕一圈回到原点。
   * 换成「每个 iter 一条 + 取开头」，跟聊天区对齐，问题从结构上消失。
   *
   * ## 为什么不会 O(n²)
   *
   * 单个 iter 的正文是过渡语（实测中位数 62 字），不是整轮几万字。
   * 而且 `ITER_BUFFER_MAX` 兜了上限 ⇒ 每段最多 4096 字符的拼接 +
   * 一次 clamp，跟流式跑多久无关。
   */
  function advance(id: string, text: string): void {
    const buf = ((iterBuf.get(id) ?? "") + text).slice(-ITER_BUFFER_MAX);
    iterBuf.set(id, buf);

    // 压成单行 + 取开头（跟聊天区折叠块同一份实现）
    const line = clamp(buf, MURMUR_MAX);

    // 还是空的（刚开个 iter、只吐了空白）⇒ 保留现状，别写空串进去
    if (!line) return;

    touch(id, { text: line, streaming: true });
  }

  /**
   * ⭐ **事件路由** —— 只认四种。
   *
   * | 事件 | 做什么 | 为什么 |
   * |---|---|---|
   * | `turnStart` | 清 buffer + `streaming = true` | 新一轮从零开始 |
   * | `iterStart` | **清 buffer** | ⭐ 每个 iter 一条 murmur（跟聊天区折叠块一致） |
   * | `delta` | 追加 + `clamp` | **只有正文算 murmur** |
   * | `done` / `error` | `streaming = false` + 视情况置红点 | 一轮结束 |
   *
   * ## ⚠️ `iterStart` 清 buffer 是 2026-11-12 修的那个 bug 的正解
   *
   * 见 `ITER_BUFFER_MAX` 那段。一句话：**不跨 iter append**，
   * 每个 iter 自己一条 —— 这样 iter 一换，侧栏那句整个换掉，
   * 而不是在旧文本后面接一截（那截会被省略号吃掉）。
   *
   * ## ⚠️ 为什么 `thinkingDelta` / `toolCall` / `toolResult` 都不算
   *
   * 煊：「只取正文就好，工具有点噪音了。」
   *
   * 判据：**murmur 回答的是「它在想什么 / 在说什么」，不是「它在做什么」。**
   * 思维链是它不想让你看见的草稿，工具名是流水账 —— 都不该出现在
   * 「路过瞄一眼」的那一行里。
   *
   * ## ⚠️ `done` 之后**不清** `text`
   *
   * 侧栏的价值就是「它最后说了啥」。清掉的话，一跑完那行就变回空白，
   * 反而看不出它刚干完什么。`text` 保留到**下一轮第一条有内容的 `delta`**
   * 自然覆盖。
   */
  function route(e: AgentStreamEvent) {
    const owner = e.agentId;
    if (!owner) {
      // 跟 chatStore 同一个口径：契约破了要**说出来 + 丢掉**，不猜归属。
      console.error("[murmur] agent:stream 事件缺 agentId，已丢弃（契约破了？）", e.type);
      return;
    }

    switch (e.type) {
      case "turnStart":
        // ⚠️ 只清缓冲，不清 `text`（见上面那段注释）
        iterBuf.delete(owner);
        touch(owner, { streaming: true });
        return;

      case "iterStart":
        /*
         * ⭐ **新的一次迭代 ⇒ murmur 从零开始**（这是「不跨 iter append」的落点）。
         *
         * ⚠️ 只清 buffer，**不动 `text`** —— 新 iter 可能先跑工具、
         *    一句话都还没说，那时侧栏该继续显示上一句，而不是闪成空白。
         *    等第一条有内容的 delta 来了自然覆盖。
         */
        iterBuf.delete(owner);
        return;

      case "delta":
        advance(owner, e.text);
        return;

      case "done":
      case "error": {
        const watching = owner === currentAgentId;
        touch(owner, {
          streaming: false,
          /*
           * ⚠️ **正在看就不出红点**（煊 2026-11-12：「我正在看着 冒个红点没意义」）。
           *
           * 不在看 ⇒ 置真，等他点开（`setCurrent` 会清）。
           *
           * ⚠️ 连 `text` 是空的（这一轮只有思维链 / 工具调用，没有正文）也要置 ——
           *    「它干完了」这个信号跟「它说了什么」是两件事，不能因为
           *    murmur 空着就把提醒也吞掉。
           */
          pending: watching ? (entries[owner]?.pending ?? false) : true,
        });
        return;
      }

      // 其余事件（thinkingDelta / toolCall / toolResult / iterDone）
      // —— **故意什么都不做**，见函数头那张表。
    }
  }

  async function connect() {
    if (unlisten) return;
    unlisten = await ipc.listen("agent:stream", (e) => route(e));
  }

  function disconnect() {
    unlisten?.();
    unlisten = null;
  }

  /**
   * 切换「正在看谁」。
   *
   * 由 `App.svelte` 的 `loadMessages()` 调用 —— 那是**切会话的唯一入口**
   * （初次 `onMount` 也走那里），所以不会漏。
   *
   * ⚠️ **顺手清红点**：煊定的「点开就消」。
   */
  function setCurrent(id: string) {
    currentAgentId = id;
    const e = entries[id];
    if (e?.pending) entries[id] = { ...e, pending: false };
  }

  /**
   * 读某个 agent 的咕哝。**没有就返回 `undefined`**（让调用方自己决定显示什么）。
   *
   * ⚠️ 不要在这里兜底成「—」或「空闲中…」—— 那是**渲染层**的决定
   * （i18n 的 `partners.idle`），store 不该知道界面要写什么文案。
   */
  function of(agentId: string): MurmurEntry | undefined {
    return entries[agentId];
  }

  /**
   * ⭐ **回填**「它上次说到哪了」（2026-11-12 煊要的）。
   *
   * > agent item 可不可以用最新的回复来显示 murmur，
   * > 不要启动就是个 -。如果真的没有，就显示「空闲中…」
   *
   * ## 为什么必须是「回填」而不是「订阅」
   *
   * 实时 murmur 只对**本次进程里跑过**的 turn 有效。应用一重启，
   * `entries` 是空的 ⇒ 侧栏所有 agent 都退回空。
   * 而「它上次说了什么」**在库里**（`chat_turn` 表），拉一下就有。
   *
   * 用的是 `agentGetMessages` 的 `TurnBrief.lastReply` ——
   * 契约里的定义就是「**这一轮的结论段**（最后一条 assistant 消息的最后一个非空段）」，
   * 正好是我们要的东西，不用自己钻进 messages 里挑
   * （那段逻辑很容易挑错：要跳过 tool part、跳过 thinking、
   *  还要处理「这一轮只有工具调用没有正文」）。
   *
   * ## ⚠️ 三条纪律
   *
   * ① **不覆盖正在跑的**：已经有实时内容的一律不动。
   *    回填是「它之前说过什么」，绝不能盖掉「它现在正在说」。
   * ② **失败静默**：拉不到就是「没有」，不该在侧栏显示一个错误。
   *    侧栏那一行回答的是「它说了啥」，不是「库读不出来」。
   * ③ **只在有内容时写**：`lastReply` 可能是 `undefined`
   *    （那一轮没有 assistant 消息：中断了 / 还在跑）⇒ 那就**不写**，
   *    让渲染层去显示「空闲中…」。
   */
  function hydrate(agentId: string, text: string | undefined): void {
    if (!text) return;
    // 已经有实时内容的，一律不动（见纪律 ①）
    if (entries[agentId]?.text) return;

    touch(agentId, {
      // 跟实时那条**同一套取法**：压成单行 + 取开头。
      // ⚠️ 别在这里另发明一种截法 —— 那会让「重启前」和「重启后」
      //    显示同一轮却长得不一样。
      text: clamp(text, MURMUR_MAX),
      streaming: false,
      // ⚠️ 不动 pending —— 回填是「它之前说过什么」，跟「有没有新消息没看」无关
    });
  }

  return { of, setCurrent, connect, disconnect, hydrate };
}

export type MurmurStore = ReturnType<typeof createMurmurStore>;
