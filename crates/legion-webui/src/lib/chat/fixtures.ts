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

/** turn id（= 上游 turn_id 的字符串形式） */
const TID = "turn-1";

/** 辅助：把一段文本切成逐帧吐字（模拟 token 流），落在第 `iter` 次迭代 */
export function spell(text: string, iter = 1): AgentStreamEvent[] {
  return [...text].map((ch) => ({
    type: "delta" as const,
    turnId: TID,
    iter,
    text: ch,
  }));
}

/** 同上，但是思维链（`thinking_delta`）—— 两个变体刻意分开，见契约注释 */
export function spellThinking(text: string, iter = 1): AgentStreamEvent[] {
  return [...text].map((ch) => ({
    type: "thinkingDelta" as const,
    turnId: TID,
    iter,
    text: ch,
  }));
}

export const scenes: Record<string, Scene> = {
  plain: {
    label: "普通对话",
    userText: "你好",
    frames: [
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spell("你好，我是 legion。"),
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      // ⭐ 带 usage 的样本（#1593）—— StateWall 的「普通对话」能看到 footer 里的用量/费用。
      {
        type: "done",
        turnId: TID,
        elapsedMs: 3200,
        usage: {
          inputTokens: 15200,
          outputTokens: 2400,
          cachedTokens: 9300,
          calls: 1,
          totalUsd: 0.0142,
        },
      },
    ],
  },

  long: {
    label: "超长文本",
    userText: "讲个长点的",
    frames: [
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spell(
        "legion 是一个平台层，它和 ides 的关系不是「fork」，而是「下游」。".repeat(3),
      ),
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "done", turnId: TID, elapsedMs: 8600 },
    ],
  },

  tool: {
    label: "工具调用",
    userText: "查一下天气",
    frames: [
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spell("我先查一下。"),
      {
        type: "toolCall",
        turnId: TID,
        iter: 1,
        callId: "call_1",
        name: "web_search",
        args: '{"q":"北京天气"}',
      },
      {
        type: "toolResult",
        turnId: TID,
        iter: 1,
        callId: "call_1",
        name: "web_search",
        result: "晴，18°C",
        ok: true,
        elapsedMs: 842,
      },
      ...spell(" 今天北京晴，18 度。"),
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "done", turnId: TID, elapsedMs: 2140 },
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
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spell("我先看一眼代码。"),
      {
        type: "toolCall",
        turnId: TID,
        iter: 1,
        callId: "call_read",
        name: "read",
        args: '{"path":"src/lib/chat/reducer.ts","offset":40,"limit":20}',
      },
      {
        type: "toolResult",
        turnId: TID,
        iter: 1,
        callId: "call_read",
        name: "read",
        result: "  40→  const last = parts[parts.length - 1];\n  41→  if (last && …",
        ok: true,
        elapsedMs: 180,
      },
      ...spell('找到了 —— 判据里少了 `status === "streaming"`。'),
      {
        type: "toolCall",
        turnId: TID,
        iter: 1,
        callId: "call_bash",
        name: "bash",
        args: '{"command":"npm test -- reducer"}',
      },
      {
        type: "toolResult",
        turnId: TID,
        iter: 1,
        callId: "call_bash",
        name: "bash",
        result: "✓ 12 passed (1.2s)",
        ok: true,
        elapsedMs: 1284,
      },
      ...spell("修好了，测试全绿。"),
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "done", turnId: TID, elapsedMs: 5400 },
    ],
  },

  /**
   * ⭐⭐ **多 iter 场景** —— 时间线竖线 + 圆点存在的理由。
   *
   * 上游 `iter = 一次 LLM 调用 + 它要求的工具全部跑完`。
   * 3 个 iter = 模型想了三轮、中间调了两次工具。
   *
   * 这个场景**画不出来**就是 ① 没做完 —— 一个 turn 压成一个消息时，
   * 三个 iter 会被压成一条平铺的 parts，圆点数不出来。
   */
  multiIter: {
    label: "多迭代（3 个 iter）",
    userText: "帮我看下工具并发会不会串结果",
    frames: [
      { type: "turnStart", turnId: TID },

      // ── iter 1：想一下 → 读文件 → 说一句 ──
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spellThinking("先找 reducer 里怎么配对 tool_result 的。", 1),
      {
        type: "toolCall",
        turnId: TID,
        iter: 1,
        callId: "c1",
        name: "read_file",
        args: '{"p":"reducer.ts"}',
      },
      {
        type: "toolResult",
        turnId: TID,
        iter: 1,
        callId: "c1",
        name: "read_file",
        result: "61: parts: [...it.parts, { kind: 'tool', ... }]",
        ok: true,
        elapsedMs: 180,
      },
      ...spell("先看一下 reducer.ts 里工具结果是怎么配对的。", 1),
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },

      // ── iter 2：再想 → grep → 下结论 ──
      { type: "iterStart", turnId: TID, iter: 2 },
      ...spellThinking("确认了：用的不是 find，是按 callId 匹配。", 2),
      {
        type: "toolCall",
        turnId: TID,
        iter: 2,
        callId: "c2",
        name: "grep",
        args: '{"q":"callId","p":"src/"}',
      },
      {
        type: "toolResult",
        turnId: TID,
        iter: 2,
        callId: "c2",
        name: "grep",
        result: "3 处命中",
        ok: true,
        elapsedMs: 63,
      },
      ...spell("确认没串：按 callId 精确定位，同名工具并发也不会互相污染。", 2),
      { type: "iterDone", turnId: TID, iter: 2, hasMessage: true },

      // ── iter 3：只有思考、没有正文（Normal）—— 「碰到空不显示」 ──
      { type: "iterStart", turnId: TID, iter: 3 },
      ...spellThinking(
        "那我应该把 callId 加进 key…… 不过他没问这个，别多嘴。",
        3,
      ),
      { type: "iterDone", turnId: TID, iter: 3, hasMessage: true },

      // 4分38秒 ⇒ 考试 turn 总耗时脚注会显示
      {
        type: "done",
        turnId: TID,
        elapsedMs: 278000,
        // ⭐ 多 iter 的一轮：calls=3，cached“不知道”（有 iter 的 provider 没说缓存）⇒ 不画命中率
        usage: {
          inputTokens: 48000,
          outputTokens: 6100,
          calls: 3,
          totalUsd: 0.089,
        },
      },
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
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spellThinking("嗯……他问的是「我觉得」，不是在问事实。"),
      ...spellThinking("这种问题给一堆分析反而像在躲。简短点。"),
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "done", turnId: TID, elapsedMs: 4100 },
    ],
  },

  /**
   * 三种非正常结束（`IterDone.reason`）。
   * ⚠️ `maxIterations` 那档**必须显式提示** —— 否则用户以为它还在想，其实已经放弃了。
   */
  aborted: {
    label: "被打断",
    userText: "算了别跑了",
    frames: [
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spellThinking("那我应该把 callId 加上……"),
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true, endReason: "aborted" },
      { type: "done", turnId: TID, elapsedMs: 15000 },
    ],
  },

  maxIterations: {
    label: "迭代到上限",
    userText: "把那个循环调通",
    frames: [
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spell("再试一次。", 1),
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "iterStart", turnId: TID, iter: 2 },
      // ⚠️ 必须显式传 iter=2 —— 忘了传就落到 iter 1，
      //    而 iter 2 会变成空 iter 被渲染层过滤掉，于是「迭代到上限」这格什么都看不见
      ...spell("还是不行，换个写法。", 2),
      {
        type: "iterDone",
        turnId: TID,
        iter: 2,
        hasMessage: true,
        endReason: "max_iterations",
      },
      { type: "done", turnId: TID, elapsedMs: 278000 },
    ],
  },

  /**
   * ⭐ 「跑满迭代」**和**「回复被截断」同时成立 —— 两个事实都要显示。
   *
   * 这是 #33 那个洞的真实场景：模型被 `length` 截断，但那次的 `tool_calls`
   * 已经解析出来了（`id`/`name` 收到、`arguments` 半截）⇒ 循环继续 ⇒ 反复撞上限。
   * 只显示「跑满迭代」等于没答「为什么跑满」。
   */
  truncated: {
    label: "被截断（只显示事实）",
    userText: "把整个文件重写一遍",
    frames: [
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spell("好的，我先把整个文件写出来：", 1),
      {
        type: "iterDone",
        turnId: TID,
        iter: 1,
        hasMessage: true,
        endReason: "max_iterations",
      },
      { type: "done", turnId: TID, elapsedMs: 95000, lastFinish: "length" },
    ],
  },

  /**
   * ⭐ **用户按了 STOP，但上一轮 iter 留了个 `Length`** —— 优先级链的反例场。
   *
   * 数据层两个事实都真（`TurnCtx.last_finish` 无条件覆盖，abort 走
   * `push_partial_assistant` 那行不执行 ⇒ 保留前值）。但**只显示这一个**：
   *
   * > 用户自己知道按了 STOP，再告诉他「被截断」只会让他困惑
   * > 「我都停了你还截断什么」。
   *
   * ⇒ 判据：同一时刻只给一个最关键的原因。多的不是信息，是噪音。
   */
  abortedWithLength: {
    label: "打断 + 上一轮被截断（只显示打断）",
    userText: "算了别跑了",
    frames: [
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spell("我先把整份文件写出来……", 1),
      {
        type: "iterDone",
        turnId: TID,
        iter: 1,
        hasMessage: true,
        endReason: "aborted",
      },
      // ⚠️ 关键：done 同时带 lastFinish —— 数据层不删它，展示层才压
      { type: "done", turnId: TID, elapsedMs: 8000, lastFinish: "length" },
    ],
  },

  error: {
    label: "报错",
    userText: "触发个错误",
    frames: [
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      ...spell("好的，我这就"),
      { type: "error", turnId: TID, detail: "模型调用失败：429 Too Many Requests" },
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
