import type { AgentStreamEvent } from "$lib/ipc";

/**
 * 场景夹具：一个场景 = 一串**按顺序发生的事件**（帧序列）。
 *
 * ⚠️ 关键设计（AGENTS.md §2.1）：
 *   - 帧序列是**死的数组**，不是「跑起来自己长的状态」
 *   - 推进由 step() **显式手动**完成，**不用 setInterval 自动滴**
 *     （自动滴 = 随机源，测试就没法断言了）
 *   - 所以「看到哪个状态」永远是确定的，不看运气
 *
 * 想看「吐到一半」？step() 到第 3 帧，停。不用等、不用运气。
 */

export type Scene = {
  /** 场景名（显示用） */
  label: string;
  /** 用户先发了什么 */
  userText: string;
  /** 事件帧序列 */
  frames: AgentStreamEvent[];
};

const MID = "m-fixture";

/** 辅助：把一段文本切成逐帧吐字（模拟 token 流） */
export function spell(text: string): AgentStreamEvent[] {
  return [...text].map((ch) => ({
    type: "delta" as const,
    messageId: MID,
    text: ch,
  }));
}

/** 同上，但是思维链（`thinking_delta`）—— 两个变体刻意分开，见契约注释 */
export function spellThinking(text: string): AgentStreamEvent[] {
  return [...text].map((ch) => ({
    type: "thinking_delta" as const,
    messageId: MID,
    text: ch,
  }));
}

export const scenes: Record<string, Scene> = {
  plain: {
    label: "普通对话",
    userText: "你好",
    frames: [
      { type: "start", messageId: MID },
      ...spell("你好，我是 legion。"),
      { type: "done", messageId: MID },
    ],
  },

  long: {
    label: "超长文本",
    userText: "讲个长的",
    frames: [
      { type: "start", messageId: MID },
      ...spell(
        "这是一段用来测试换行、滚动和容器撑开行为的长文本。".repeat(6),
      ),
      { type: "done", messageId: MID },
    ],
  },

  tool: {
    label: "工具调用",
    userText: "查一下天气",
    frames: [
      { type: "start", messageId: MID },
      ...spell("我先查一下。"),
      {
        type: "tool_call",
        messageId: MID,
        callId: "call_1",
        name: "web_search",
        args: '{"q":"北京天气"}',
      },
      {
        type: "tool_result",
        messageId: MID,
        callId: "call_1",
        name: "web_search",
        result: "晴，18°C",
        ok: true,
        elapsedMs: 842,
      },
      ...spell(" 今天北京晴，18 度。"),
      { type: "done", messageId: MID },
    ],
  },

  /**
   * ⭐ **这个场景才是 `parts[]` 存在的理由** —— 交错顺序。
   *
   * 老形状（`content: string` + `toolCalls: []`）只能渲染成
   * 「所有工具，然后一整段正文」，而这个场景真实的顺序是：
   *
   * ```
   * 正文「我先看代码」 → tool(read) → 正文「发现 bug」 → tool(bash) → 正文「修好了」
   * ```
   *
   * 老结构渲染出来会变成「read、bash、我先看代码发现 bug 修好了」——
   * **顺序全错，而且看起来不像错**（因为它总能蒙对「一轮一个工具」的简单情况）。
   */
  interleaved: {
    label: "交错：正文 / 工具 / 正文",
    userText: "看看这个 bug 是怎么来的",
    frames: [
      { type: "start", messageId: MID },
      ...spell("我先看一眼代码。"),
      {
        type: "tool_call",
        messageId: MID,
        callId: "call_read",
        name: "read",
        args: '{"path":"src/lib/chat/reducer.ts","offset":40,"limit":20}',
      },
      {
        type: "tool_result",
        messageId: MID,
        callId: "call_read",
        name: "read",
        result: "  40→  const last = parts[parts.length - 1];\n  41→  if (last && …",
        ok: true,
        elapsedMs: 180,
      },
      ...spell("找到了 —— 判据里少了 `status === \"streaming\"`。"),
      {
        type: "tool_call",
        messageId: MID,
        callId: "call_bash",
        name: "bash",
        args: '{"command":"npm test -- reducer"}',
      },
      {
        type: "tool_result",
        messageId: MID,
        callId: "call_bash",
        name: "bash",
        result: "✓ 12 passed (1.2s)",
        ok: true,
        elapsedMs: 1284,
      },
      ...spell("修好了，测试全绿。"),
      { type: "done", messageId: MID },
    ],
  },

  /**
   * ⭐ **只有思考、没有正文** —— 煊 2026-10-22 定的：这是**常态**（不是故障），
   * 而且「碰到空不显示是最好的」。
   *
   * 在 `parts[]` 结构下这个场景**不需要任何特殊处理**：没有 text part 就天然不渲染。
   * 老结构里得渲染一个空 `<p>` 再想办法藏起来。
   */
  thinkingOnly: {
    label: "只有思考，没吐正文",
    userText: "你觉得呢",
    frames: [
      { type: "start", messageId: MID },
      ...spellThinking("嗯……他问的是「我觉得」，不是在问事实。"),
      ...spellThinking("这种问题给一堆分析反而像在躲。简短点。"),
      { type: "done", messageId: MID },
    ],
  },

  error: {
    label: "报错",
    userText: "触发个错误",
    frames: [
      { type: "start", messageId: MID },
      ...spell("正在处理"),
      { type: "error", messageId: MID, detail: "模型返回 429：请求过于频繁" },
    ],
  },
};

export type Player = {
  readonly scene: Scene;
  readonly index: number;
  readonly total: number;
  readonly done: boolean;
  /** 推一帧；推完返回 null */
  step(): AgentStreamEvent | null;
  reset(): void;
};

/**
 * 场景播放器：显式 step() 逐帧推。
 * 纯逻辑，无 timer、无随机 —— 可直接单测。
 */
export function createPlayer(scene: Scene): Player {
  let i = 0;
  return {
    scene,
    get index() {
      return i;
    },
    get total() {
      return scene.frames.length;
    },
    get done() {
      return i >= scene.frames.length;
    },
    step() {
      return scene.frames[i++] ?? null;
    },
    reset() {
      i = 0;
    },
  };
}
