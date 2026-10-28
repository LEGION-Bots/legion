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
  /**
   * 这段对话属于哪个 agent。
   *
   * ⚠️ 「一个 agent = 一段对话」⇒ chat store 必须知道 agentId，
   * 否则 `agentSendMessage` 没法路由（后端要按 agent 找 runtime）。
   * 由 `App.svelte` 在切换 agent 时设置。
   */
  let agentId = $state<string>("");

  /**
   * 每一轮的开始时刻（`turnId` → `performance.now()`）。
   *
   * ⚠️ **为什么这个时钟住在这里，而不是 reducer 或 Rust**：
   *
   * | 放哪 | 问题 |
   * |---|---|
   * | reducer（纯函数） | 它就不纯了 —— 测试没法「给定时钟断言结果」 |
   * | Rust / Emitter | 一个值两个事实源（core 掐的和 UI 掐的会差几毫秒，冲突时不知信谁） |
   * | **store（不纯的边界）** | ⭐ 对 —— store 本来就负责把纯逻辑接到现实世界上 |
   *
   * 所以：**store 掐表，塞进 `done` 事件，reducer 只负责存**。
   *
   * ⚠️ 这里掐的只是**实时**那一条。历史消息的耗时来自库
   * （`chat_turn.elapsed_ms`，适配器在 TurnStart→TurnEnd 之间测），
   * 走 `history.ts` 的组装，**不经过这里**。
   *
   * 两个数语义不同（前端含 IPC/渲染排队，适配器只算 agent 在跑的时间），
   * 各自诚实，**不是重复事实源**。
   *
   * ⚠️ 2026-10-27 变更：原来这里写「历史消息不显示任何时间信息」——
   * 那时确实没数据。现在存下来了（#29），历史也显示。
   */
  const turnStartedAt = new Map<string, number>();

  async function connect() {
    if (unlisten) return;
    unlisten = await ipc.listen("agent:stream", (e) => {
      state = applyEvent(state, enrich(e));
    });
  }

  /**
   * 给 `done` 补上「这一轮花了多久」。
   *
   * ⚠️ 用 `performance.now()` 而不是 `Date.now()`：后者会被系统时钟调整影响，
   * 算出来可能是负数（真事）。`performance.now()` 是单调递增的。
   */
  function enrich(e: AgentStreamEvent): AgentStreamEvent {
    if (e.type === "turnStart") {
      turnStartedAt.set(e.turnId, performance.now());
      return e;
    }
    if (e.type === "done") {
      const t0 = turnStartedAt.get(e.turnId);
      turnStartedAt.delete(e.turnId);
      // 没记到起点（比如中途重连）⇒ 不编一个数，让它缺席
      if (t0 === undefined) return e;
      return { ...e, elapsedMs: Math.round(performance.now() - t0) };
    }
    return e;
  }

  function disconnect() {
    unlisten?.();
    unlisten = null;
  }

  function send(text: string) {
    // ⭐ **气泡先生成**（2026-10-24 煊定）：用户点发送那一刻界面就要有反应。
    //    后端 `submit` 只是投进队列，runtime 什么时候真的跑那一轮不归前端管
    //    （它有土狼时间合并连续输入）—— 所以不能等 `start` 事件才画气泡。
    state = appendUser(state, text, `u-${Date.now()}`);

    if (!agentId) {
      // ⚠️ 没有 agent 就没有对话对象 —— 说出来，别静默丢弃。
      //    （静默丢弃 = 用户以为发了，实际啥也没发生）
      console.error("[chat] send 被调用但没有 agentId —— 消息没有投递");
      return;
    }
    // 真后端会以事件流回应；mock 下事件由播放器显式推
    void ipc.call("agentSubmitMessage", { agentId, text });
  }

  /**
   * 用户按 STOP —— **只发请求，不改状态**。
   *
   * ⚠️ 改状态是 `done` 事件的事：
   *    内核在**下一个检查点**才发现这个请求，那期间还可能有增量涌进来。
   *    这里要是顺手把 `status` 置成 `done`，就会出现「界面说停了，字还在冒」。
   *
   * 判据：**状态由事件驱动，不由本地动作驱动。**
   */
  function stop() {
    if (!agentId) {
      console.error("[chat] stop 被调用但没有 agentId —— 停止请求没有投递");
      return;
    }
    // 当前没在跑时按也算成功（正常竞态），所以不用先查 agentIsBusy
    void ipc.call("agentAbort", { agentId });
  }

  /** 切换 agent（App 在会话切换时调）。 */
  function setAgent(id: string) {
    agentId = id;
  }

  /** 从事件流直接吃一个事件（mock 回放 / 测试用） */
  function feed(e: AgentStreamEvent) {
    state = applyEvent(state, enrich(e));
  }

  function reset() {
    state = emptyState;
    turnStartedAt.clear();
  }

  /** 用历史消息整体替换（切会话时用） */
  function load(messages: ChatMessage[]) {
    state = { messages };
  }

  /**
   * 把更老的消息**插到前面**（虚拟列表「加载更老」用）。
   *
   * ⚠️ 不能直接用 `load([...older, ...messages])` 之外的写法：
   * **必须换新数组**，Svelte 5 才认得出变了（原地 unshift 不触发更新）。
   */
  function prepend(older: ChatMessage[]) {
    if (older.length === 0) return;
    state = { messages: [...older, ...state.messages] };
  }

  return {
    get agentId() {
      return agentId;
    },
    setAgent,
    get messages() {
      return state.messages;
    },
    connect,
    disconnect,
    send,
    stop,
    feed,
    reset,
    load,
    prepend,
  };
}
