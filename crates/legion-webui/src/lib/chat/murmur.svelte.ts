import { ipc, type AgentStreamEvent, type UnlistenFn } from "$lib/ipc";

/**
 * **murmur（咕哝）—— 每个 agent 正在说的最新一行**（issue #414）。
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
 * ⇒ 侧栏要的东西**比 chat state 少得多**：一句 200 字的文本 + 一个布尔。
 *   单独一个 `Map<agentId, MurmurEntry>` 就够，几十字节一个 agent。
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
 * 尾缓冲保留多少字符。
 *
 * ⚠️ 为什么是 512 而不是「保留全量」：取「最新一行」不需要前面的内容
 * （详见 `advance()` 的注释）。512 够装一整段长正文里的一行还有富余。
 */
const TAIL_CHARS = 512;

/**
 * murmur 最多保留多少字符（煊：「持续读取流式最新行 200 字」）。
 *
 * ⚠️ 这只是**兜底** —— 视觉上的省略号交给 CSS 的 `truncate`
 * （`text-overflow: ellipsis`）。留 200 字是为了：侧栏宽度变了、
 * 或者将来 hover 展开看全文时，手里还有一截可用的文本，不用回去翻。
 */
const MURMUR_CHARS = 200;

/** 一个 agent 的咕哝状态。 */
export type MurmurEntry = {
  /** 最新一行正文（≤ `MURMUR_CHARS` 字） */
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
   * 每个 agent 的**正文尾缓冲**（非响应式 —— 它只是算最新一行的原料）。
   *
   * ⚠️ 不放 `$state`：这个值变了**不需要**重渲染，重渲染该由 `entries` 触发。
   *    放进去反而会让每个 delta 多一次无意义的依赖失效。
   */
  const tail = new Map<string, string>();

  let unlisten: UnlistenFn | null = null;

  /** 改一个 agent 的条目（不存在就建） */
  function touch(id: string, patch: Partial<MurmurEntry>) {
    entries[id] = { ...(entries[id] ?? blank()), ...patch };
  }

  /**
   * ⭐ **把「最新一行」从尾缓冲里算出来**。
   *
   * ## ⚠️ 绝对不能写成这样
   *
   * ```ts
   * full += text;                        // 攒全量
   * const line = full.split("\n").pop(); // 每来一段就切一遍全量
   * ```
   *
   * 一轮几万字 ⇒ 每个 token 一次 O(n) 切分 ⇒ **O(n²)**。
   * 流式一快（每秒几十段）侧栏就开始掉帧，而且是越跑越卡的那种。
   *
   * ## 现在的写法
   *
   * ① 只留尾巴：`(buffer + text).slice(-TAIL_CHARS)` —— 容量恒定
   * ② 先剔掉**尾部的空白**（含换行）—— 见下面那段「为什么」
   * ③ 再从后往前找最后一个换行：`lastIndexOf` —— O(512)，跟这一轮多长无关
   *
   * 判据：**只要最后一行，就不要留着前面的。**
   *
   * ## ⚠️ 为什么先剔尾部空白（2026-11-12 测试真实的坑）
   *
   * 模型经常**一次就吐到行尾**：`delta = "说完了这句\n"`。
   * 天真地取 `lastIndexOf("\n")` 之后的段 ⇒ 拿到空串 ⇒ 侧栏闪成空白
   * （而且如果这是本轮第一段，那就连「上一句」都没有，那一行直接是空的）。
   *
   * 单靠「空就不覆盖」只能救「已经有上一句」的情况。
   * ⇒ 真正的语义应该是：**「最新一行」= 最后一个有内容的行**，
   *    空行不算一行。所以先去尾部空白，再取最后一行。
   */
  function advance(id: string, text: string): void {
    const buf = ((tail.get(id) ?? "") + text).slice(-TAIL_CHARS);
    tail.set(id, buf);

    // ② 剔尾部空白（含 `\n` / `\r` / 空格）—— 让「空行」退回到上一行
    const trimmedEnd = buf.replace(/\s+$/, "");
    const nl = trimmedEnd.lastIndexOf("\n");
    const line = (nl >= 0 ? trimmedEnd.slice(nl + 1) : trimmedEnd).trim();

    // ③ 整段都还是空的（刚开始吐 / 只吐了空行）⇒ 保留现状，不写空串进去
    if (!line) return;

    touch(id, { text: line.slice(-MURMUR_CHARS), streaming: true });
  }

  /**
   * ⭐ **事件路由** —— 只认三种。
   *
   * | 事件 | 做什么 | 为什么 |
   * |---|---|---|
   * | `turnStart` | 清尾缓冲 + `streaming = true` | 新一轮从零算「最新一行」 |
   * | `delta` | 追加 + 算最新一行 | **只有正文算 murmur** |
   * | `done` / `error` | `streaming = false` + 视情况置红点 | 一轮结束 |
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
   * 反而看不出它刚干完什么。`text` 保留到**下一轮 `turnStart` + 第一条
   * 有内容的 `delta`** 自然覆盖。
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
        // ⚠️ 只清尾缓冲，不清 `text`（见上面那段注释）
        tail.delete(owner);
        touch(owner, { streaming: true });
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

      // 其余事件（thinkingDelta / iterStart / toolCall / toolResult / iterDone）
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
   * ⚠️ 不要在这里兜底成「—」—— 那是渲染层的决定（i18n 的 `account.noData`），
   * store 不该知道界面要写什么符号。
   */
  function of(agentId: string): MurmurEntry | undefined {
    return entries[agentId];
  }

  return { of, setCurrent, connect, disconnect };
}

export type MurmurStore = ReturnType<typeof createMurmurStore>;
