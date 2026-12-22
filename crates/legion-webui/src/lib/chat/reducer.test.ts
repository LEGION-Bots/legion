import { describe, expect, it } from "vitest";
import {
  allParts,
  applyEvent,
  appendUser,
  isStreaming,
  emptyState,
  hasPart,
  shouldExpandThinking,
  textOf,
  turnIdOf,
  type AssistantTurn,
  type ChatState,
  type ChatMessage,
  type TextPart,
  type ThinkingPart,
  type ToolPart,
  type UserMessage,
} from "./reducer";
import type { AgentStreamEvent } from "$lib/ipc";
import { dayBreakIndices } from "$lib/records/date";

const TID = "t1";

const run = (events: AgentStreamEvent[], from: ChatState = emptyState) =>
  events.reduce<ChatState>(applyEvent, from);

/** 取第 n 条消息并**断言它是 assistant**（联合类型，测试里总要知道自己在测哪种） */
function turnOf(s: ChatState, i = -1): AssistantTurn {
  const m = i === -1 ? s.messages[s.messages.length - 1] : s.messages[i];
  if (m.kind !== "assistant") throw new Error(`messages[${i}] 不是 assistant`);
  return m;
}

const partsOfIter = (s: ChatState, iter = 1, msg = -1) => {
  const it = turnOf(s, msg).iters.find((x) => x.index === iter);
  if (!it) throw new Error(`没有 iter ${iter}`);
  return it.parts;
};

describe("reducer（纯函数状态机）", () => {
  it("appendUser 追加用户消息，且不改原状态（不可变）", () => {
    const s = appendUser(emptyState, "你好", "u1");
    expect(s.messages).toHaveLength(1);
    expect(s.messages[0]).toMatchObject({ kind: "user", id: "u1", text: "你好" });
    expect(textOf(s.messages[0])).toBe("你好");
    expect(emptyState.messages).toHaveLength(0); // 原状态没被改
  });

  it("⭐ user 和 assistant 是两种形状：user 没有 iters，assistant 没有 text", () => {
    // 这是联合类型存在的理由 —— 非法状态在类型上表达不出来。
    // （运行时断言：user 消息里根本没有 iters 这个字段）
    const s = appendUser(emptyState, "hi", "u1");
    expect("iters" in s.messages[0]).toBe(false);
    expect((s.messages[0] as { kind: string }).kind).toBe("user");
  });

  it("turn_start 创建空 turn（iters 为空数组，不是空 iter）", () => {
    const s = run([{ type: "turnStart", turnId: TID }]);
    expect(turnOf(s)).toMatchObject({ kind: "assistant", id: TID, status: "streaming" });
    // ⭐ 关键：**没有 iter** ≠ 「有一个空 iter」—— 前者天然不画圆点
    expect(turnOf(s).iters).toHaveLength(0);
  });

  it("iter_start 追加一个 iter，编号用**上游给的**而不是自己数", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "iterStart", turnId: TID, iter: 2 },
    ]);
    expect(turnOf(s).iters.map((i) => i.index)).toEqual([1, 2]);
  });

  it("⚠️ 编号跟上游走：上游跳号时前端也跳（不自己 num+1）", () => {
    // 自己数会导致「某个 iter 空被跳过后编号全错位」，
    // 而编号一旦和上游对不上，排查时分不清是哪一轮。
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "iterStart", turnId: TID, iter: 3 }, // 上游给了 3（2 被跳过）
    ]);
    expect(turnOf(s).iters.map((i) => i.index)).toEqual([1, 3]);
  });

  it("delta 逐帧追加到**对应 iter**（不串到别的 iter）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "第" },
      { type: "delta", turnId: TID, iter: 1, text: "一" },
      { type: "iterStart", turnId: TID, iter: 2 },
      { type: "delta", turnId: TID, iter: 2, text: "第" },
      { type: "delta", turnId: TID, iter: 2, text: "二" },
    ]);
    expect(partsOfIter(s, 1).map((p) => (p as TextPart).text)).toEqual(["第一"]);
    expect(partsOfIter(s, 2).map((p) => (p as TextPart).text)).toEqual(["第二"]);
  });

  it("delta 指向不存在的 iter 时不动任何东西（不误伤）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 99, text: "野的" },
    ]);
    expect(partsOfIter(s, 1)).toHaveLength(0);
  });

  // ─────────────────────────────────────────────────────────────
  // ⭐ parts[] 存在的理由：**顺序**
  // ─────────────────────────────────────────────────────────────

  it("⭐⭐ 正文 → 工具 → 正文 交错时，顺序原样保留（老形状做得到吗？做不到）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "我先看一眼。" },
      { type: "toolCall", turnId: TID, iter: 1, callId: "c1", name: "read", args: '{"p":"a.ts"}' },
      {
        type: "toolResult", turnId: TID, iter: 1, callId: "c1", name: "read",
        result: "内容", ok: true, elapsedMs: 180,
      },
      { type: "delta", turnId: TID, iter: 1, text: "找到了。" },
    ]);

    expect(partsOfIter(s).map((p) => p.kind)).toEqual(["text", "tool", "text"]);
    expect((partsOfIter(s)[0] as TextPart).text).toBe("我先看一眼。");
    expect((partsOfIter(s)[2] as TextPart).text).toBe("找到了。");
  });

  it("⚠️ 已 done 的 text part 不会被后续 delta「复活」续写", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "第一段" },
      { type: "done", turnId: TID },
      { type: "delta", turnId: TID, iter: 1, text: "第二段" },
    ]);
    expect(partsOfIter(s)).toHaveLength(2);
    expect((partsOfIter(s)[0] as TextPart).status).toBe("done");
    expect((partsOfIter(s)[1] as TextPart).status).toBe("streaming");
  });

  // ─────────────────────────────────────────────────────────────
  // ⭐ 时间线（①）存在的理由：**iter 分段**
  // ─────────────────────────────────────────────────────────────

  it("⭐⭐ 三个 iter 各自独立成段（圆点数得出来）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "A" },
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "iterStart", turnId: TID, iter: 2 },
      { type: "toolCall", turnId: TID, iter: 2, callId: "c1", name: "read", args: "{}" },
      { type: "iterDone", turnId: TID, iter: 2, hasMessage: true },
      { type: "iterStart", turnId: TID, iter: 3 },
      { type: "delta", turnId: TID, iter: 3, text: "C" },
      { type: "iterDone", turnId: TID, iter: 3, hasMessage: true },
    ]);

    const t = turnOf(s);
    expect(t.iters).toHaveLength(3);
    expect(t.iters.map((i) => i.parts.length)).toEqual([1, 1, 1]);
    // ⭐ 一个 turn 一个消息 ⇒ 3 个 iter；压平的话这里会是 1 个 parts 数组
    expect(t.iters[1].parts[0].kind).toBe("tool");
  });

  it("⭐ iter_done 只记 reason，不删 parts（只有 thinking 的 iter 不能丢）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "thinkingDelta", turnId: TID, iter: 1, text: "想了想" },
      // ⚠️ 上游 has_message 的语义是「有没有产出 assistant 消息」，
      //    只有 reasoning 也算 true。即便给 false，我们也不该把 thinking 删掉。
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
    ]);
    expect(partsOfIter(s, 1).map((p) => p.kind)).toEqual(["thinking"]);
  });

  it("⭐ done 的 lastFinish 落到 turn 上（不是落在某个 iter）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "答一半" },
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "done", turnId: TID, elapsedMs: 1000, lastFinish: "length" },
    ]);
    const t = turnOf(s);
    // ⚠️ turn 级 —— 跟 `elapsedMs` 同层，因为它回答的是「这一轮最终那条回复怎么了」
    expect(t.lastFinish).toBe("length");
    // ⚠️ 不许污染 iter 级 —— `lastFinish` 和 `endReason` 是两个维度
    expect(t.iters[0].endReason).toBeUndefined();
  });

  it("正常结束 ⇒ lastFinish 缺席（不是 null、不是编一个值）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "答完了" },
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "done", turnId: TID, elapsedMs: 500 },
    ]);
    expect(turnOf(s).lastFinish).toBeUndefined();
  });

  it("⭐ 三种异常结束各自记进对应的 iter（Normal 不记）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "a" },
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true }, // Normal
      { type: "iterStart", turnId: TID, iter: 2 },
      { type: "delta", turnId: TID, iter: 2, text: "b" },
      { type: "iterDone", turnId: TID, iter: 2, hasMessage: true, endReason: "max_iterations" },
      { type: "iterStart", turnId: TID, iter: 3 },
      { type: "delta", turnId: TID, iter: 3, text: "c" },
      { type: "iterDone", turnId: TID, iter: 3, hasMessage: true, endReason: "aborted" },
    ]);
    const t = turnOf(s);
    expect(t.iters[0].endReason).toBeUndefined(); // Normal ⇒ 不显示任何提示
    expect(t.iters[1].endReason).toBe("max_iterations");
    expect(t.iters[2].endReason).toBe("aborted");
  });

  /**
   * ⭐⭐⭐ **abort 发生在第 3 个 iter** —— shi 2026-10-26 指出的场景，
   * 是「三个 iter」+「异常结束」两条测试的**组合**（之前只有分开的版本）。
   *
   * # 为什么要单独一条
   *
   * 真实链路里 abort 是**中途打断**，形态必然是：
   *
   * ```
   * iter 1 ✓ 完整      ← 圆点 1，内容齐
   * iter 2 ✓ 完整      ← 圆点 2，内容齐
   * iter 3 ✗ 半截      ← 圆点 3 存在、内容不完整、带 aborted 提示
   * ```
   *
   * 三个断言，**少一个就漏一类 bug**：
   *
   * | 断言 | 少了它会漏掉什么 |
   * |---|---|
   * | 前两个 iter **内容完整** | 只验「最后有个 aborted」⇒ 前两轮被误伤也过 |
   * | 第 3 个 iter **存在**（不被丢弃） | 实现可能把「不完整的 iter」过滤掉 ⇒ 圆点消失 |
   * | 第 3 个**带 aborted** | 保留了 iter 但没传 reason ⇒ 用户不知道是被打断的 |
   *
   * ⚠️ 这是**纯函数**能验的（`applyEvent` 是纯的）：
   * 不需要真工具、不需要真 LLM、不碰 Rust。
   *
   * ⇒ shi 的判据（2026-10-26）：**「状态转换」和「视觉渲染」是两层，别混在一个测试里。**
   *   Rust 那条 `real_llm_calls_tool_and_produces_multiple_iters` 验的是
   *   「工具能不能用 + 事件真发出来」，它红了分不清是工具坏了还是 iter 层坏了。
   *   这一条只验状态转换，红了就**一定**是 reducer 的问题。
   *
   * ## 做过负向验证（不验就是验空气）
   *
   * 在 reducer 里注入「`endReason === "aborted"` 时把这个 iter 从数组里删掉」：
   * 本测试红，报 `expected [...] to have a length of 3 but got 2`。
   * ⇒ 它真能抓住「半截的被丢弃」这个 bug。
   */
  it("⭐⭐⭐ abort 落在第 3 个 iter：前两个完整、第三个半截且带 aborted", () => {
    const s = run([
      { type: "turnStart", turnId: TID },

      // ── iter 1：完整（thinking → 工具 → 正文）──
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "thinkingDelta", turnId: TID, iter: 1, text: "先查一下。" },
      { type: "toolCall", turnId: TID, iter: 1, callId: "c1", name: "read", args: "{}" },
      {
        type: "toolResult", turnId: TID, iter: 1, callId: "c1", name: "read",
        result: "内容", ok: true, elapsedMs: 120,
      },
      { type: "delta", turnId: TID, iter: 1, text: "第一轮完整回答。" },
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },

      // ── iter 2：完整 ──
      { type: "iterStart", turnId: TID, iter: 2 },
      { type: "delta", turnId: TID, iter: 2, text: "第二轮也完整。" },
      { type: "iterDone", turnId: TID, iter: 2, hasMessage: true },

      // ── iter 3：说到一半被用户按 STOP ──
      { type: "iterStart", turnId: TID, iter: 3 },
      { type: "delta", turnId: TID, iter: 3, text: "第三轮说到一半" },
      { type: "iterDone", turnId: TID, iter: 3, hasMessage: true, endReason: "aborted" },
      { type: "done", turnId: TID },
    ]);

    const t = turnOf(s);

    // ① 三个 iter 都在 —— 半截的那个**不能因为「不完整」被丢掉**
    expect(t.iters).toHaveLength(3);
    expect(t.iters.map((i) => i.index)).toEqual([1, 2, 3]);

    // ② 前两个完整，且**没有** endReason（Normal ⇒ 不显示任何提示）
    expect(t.iters[0].endReason).toBeUndefined();
    expect(t.iters[1].endReason).toBeUndefined();
    //    内容要真的在（只验「有 3 个 iter」不等于验了内容）
    expect(textOf({ ...t, iters: [t.iters[0]] })).toBe("第一轮完整回答。");
    expect(textOf({ ...t, iters: [t.iters[1]] })).toBe("第二轮也完整。");
    //    iter 1 里的工具也完好（被误伤的话这里会变成 0）
    expect(t.iters[0].parts.filter((p) => p.kind === "tool")).toHaveLength(1);

    // ③ 第三个是半截 + aborted
    expect(t.iters[2].endReason).toBe("aborted");
    expect(textOf({ ...t, iters: [t.iters[2]] })).toBe("第三轮说到一半");

    // ④ 整个 turn 定稿（streaming 光标不能一直闪）
    expect(t.status).toBe("done");
    //    而且**所有** iter 的 part 都收口了（只收最后一个 iter 是常见漏法）
    for (const it of t.iters) {
      expect(it.parts.every((p) => p.kind === "tool" || p.status === "done")).toBe(true);
    }

    // ⑤ 拼接顺序：前两轮完整 + 第三轮半截，不乱
    expect(textOf(t)).toBe("第一轮完整回答。第二轮也完整。第三轮说到一半");
  });

  // ─────────────────────────────────────────────────────────────
  // 思维链
  // ─────────────────────────────────────────────────────────────

  it("thinking_delta 生成 thinking part，与 text part 并列（不混进正文）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "thinkingDelta", turnId: TID, iter: 1, text: "他问的是……" },
      { type: "delta", turnId: TID, iter: 1, text: "我的看法是" },
    ]);
    expect(partsOfIter(s).map((p) => p.kind)).toEqual(["thinking", "text"]);
    // thinking 不计进「纯文本」—— 复制/搜索不该带出心里话
    expect(textOf(turnOf(s))).toBe("我的看法是");
    expect(hasPart(turnOf(s), "thinking")).toBe(true);
    expect(hasPart(turnOf(s), "text")).toBe(true);
  });

  it("⭐⭐ 只有思考、没有正文：结构上就成立，不需要任何特殊处理", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "thinkingDelta", turnId: TID, iter: 1, text: "算了，不说了。" },
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "done", turnId: TID },
    ]);
    expect(partsOfIter(s).map((p) => p.kind)).toEqual(["thinking"]);
    expect((partsOfIter(s)[0] as ThinkingPart).text).toBe("算了，不说了。");
    expect((partsOfIter(s)[0] as ThinkingPart).status).toBe("done");
    expect(textOf(turnOf(s))).toBe("");
    // 消息本身仍然保留（它承载了 thinking，删了就什么都看不见）
    expect(turnOf(s).status).toBe("done");
  });

  // ─────────────────────────────────────────────────────────────
  // 工具配对 / 状态流转
  // ─────────────────────────────────────────────────────────────

  it("tool_call → tool_result 状态流转 running → done，并带上真实耗时", () => {
    const mid = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "toolCall", turnId: TID, iter: 1, callId: "c1", name: "web_search", args: "{}" },
    ]);
    expect(partsOfIter(mid)[0]).toMatchObject({
      kind: "tool",
      callId: "c1",
      status: "running",
    });

    const done = applyEvent(mid, {
      type: "toolResult", turnId: TID, iter: 1, callId: "c1", name: "web_search",
      result: "晴", ok: true, elapsedMs: 842,
    });
    expect(partsOfIter(done)[0]).toMatchObject({
      result: "晴",
      status: "done",
      elapsedMs: 842,
    });
  });

  it("⚠️ ok=false（失败 / 未知工具 / 被中断）⇒ status=error，且 detail 带原因", () => {
    const mid = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "toolCall", turnId: TID, iter: 1, callId: "c1", name: "bash", args: "{}" },
    ]);
    const after = applyEvent(mid, {
      type: "toolResult", turnId: TID, iter: 1, callId: "c1", name: "bash",
      result: "timeout", ok: false, elapsedMs: 30000, detail: "超时",
    });
    expect(partsOfIter(after)[0]).toMatchObject({ status: "error", detail: "超时" });
  });

  it("⭐ 同名工具并发：按 callId 配对，结果不会互相污染", () => {
    const mid = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "toolCall", turnId: TID, iter: 1, callId: "cA", name: "read_file", args: '{"p":"a.rs"}' },
      { type: "toolCall", turnId: TID, iter: 1, callId: "cB", name: "read_file", args: '{"p":"b.rs"}' },
    ]);
    expect(partsOfIter(mid).filter((p) => p.kind === "tool")).toHaveLength(2);

    // ⚠️ 故意让后发起的先返回（真实并发就是这样）
    const afterB = applyEvent(mid, {
      type: "toolResult", turnId: TID, iter: 1, callId: "cB", name: "read_file",
      result: "B 的内容", ok: true, elapsedMs: 10,
    });
    const afterA = applyEvent(afterB, {
      type: "toolResult", turnId: TID, iter: 1, callId: "cA", name: "read_file",
      result: "A 的内容", ok: true, elapsedMs: 20,
    });

    const tools = partsOfIter(afterA).filter((p): p is ToolPart => p.kind === "tool");
    expect(tools[0]).toMatchObject({ callId: "cA", result: "A 的内容", status: "done" });
    expect(tools[1]).toMatchObject({ callId: "cB", result: "B 的内容", status: "done" });
    expect(tools[0].result).not.toBe(tools[1].result);
  });

  it("tool_result 找不到对应 callId 时不动任何项（不误伤）", () => {
    const mid = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "toolCall", turnId: TID, iter: 1, callId: "cA", name: "read_file", args: "{}" },
    ]);
    const after = applyEvent(mid, {
      type: "toolResult", turnId: TID, iter: 1, callId: "不存在的id", name: "read_file",
      result: "X", ok: true, elapsedMs: 1,
    });
    expect(partsOfIter(after)[0]).toMatchObject({ callId: "cA", status: "running" });
    expect((partsOfIter(after)[0] as ToolPart).result).toBeUndefined();
  });

  // ─────────────────────────────────────────────────────────────
  // 终态收口 / 耗时
  // ─────────────────────────────────────────────────────────────

  it("⭐ done / error 会收口**所有 iter 的所有 part**（否则光标一直闪）", () => {
    const ended = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "甲" },
      { type: "iterDone", turnId: TID, iter: 1, hasMessage: true },
      { type: "iterStart", turnId: TID, iter: 2 },
      { type: "thinkingDelta", turnId: TID, iter: 2, text: "乙" },
      { type: "done", turnId: TID },
    ]);
    expect(turnOf(ended).status).toBe("done");
    // 两个 iter 的 part 都得定稿（只收最后一个 iter 是常见漏法）
    for (const it of turnOf(ended).iters) {
      expect(it.parts.every((p) => p.kind === "tool" || p.status === "done")).toBe(true);
    }

    const errored = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "半截" },
      { type: "error", turnId: TID, detail: "429" },
    ]);
    expect(turnOf(errored).status).toBe("error");
    expect(turnOf(errored).error).toBe("429");
    expect((partsOfIter(errored)[0] as TextPart).status).toBe("done");
  });

  it("⭐ done 带 elapsedMs 就存下来；不带就保持 undefined（历史消息不显示）", () => {
    const withMs = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "x" },
      { type: "done", turnId: TID, elapsedMs: 278000 },
    ]);
    expect(turnOf(withMs).elapsedMs).toBe(278000);

    // ⭐ 历史消息：从没掐过表 ⇒ 没有这个数 ⇒ 渲染层「没有就不画」，不给兜底
    const noMs = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "x" },
      { type: "done", turnId: TID },
    ]);
    expect(turnOf(noMs).elapsedMs).toBeUndefined();
  });

  it("⭐ done 带 usage 就落到最后一段 turn 上；不带就保持 undefined", () => {
    const usage = {
      inputTokens: 15000,
      outputTokens: 2400,
      cachedTokens: 9300,
      calls: 2,
      totalUsd: 0.0142,
    };
    const withUsage = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "x" },
      { type: "done", turnId: TID, usage },
    ]);
    expect(turnOf(withUsage).usage).toEqual(usage);

    const noUsage = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "x" },
      { type: "done", turnId: TID },
    ]);
    expect(turnOf(noUsage).usage).toBeUndefined();
  });

  it("事件指向未知 turn 时不炸、不乱改", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "delta", turnId: "不存在", iter: 1, text: "X" },
    ]);
    expect(s.messages).toHaveLength(1);
    expect(turnOf(s).iters).toHaveLength(0);
  });

  it("allParts 是调试用的扁平视图（不是渲染路径）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "a" },
      { type: "iterStart", turnId: TID, iter: 2 },
      { type: "delta", turnId: TID, iter: 2, text: "b" },
    ]);
    expect(allParts(turnOf(s))).toHaveLength(2);
    // user 消息没有 parts
    const u: ChatMessage = { kind: "user", id: "u", text: "x" };
    expect(allParts(u)).toEqual([]);
  });
});

describe("isStreaming（STOP 按钮出不出现）", () => {
  const start: AgentStreamEvent = { type: "turnStart", turnId: TID };
  // 要有 iterStart + delta 才是「真的在生成」（只有 turnStart 还不够）
  const iter: AgentStreamEvent = { type: "iterStart", turnId: TID, iter: 1 };
  const delta: AgentStreamEvent = {
    type: "delta",
    turnId: TID,
    iter: 1,
    text: "说到一半",
  };

  it("空状态 = 没在生成", () => {
    expect(isStreaming([])).toBe(false);
  });

  it("只有用户消息 = 还没开始生成", () => {
    const s = appendUser(emptyState, "你好", "u1");
    expect(isStreaming(s.messages)).toBe(false);
  });

  it("start 之后 = 生成中", () => {
    const s = run([start, iter, delta]);
    expect(isStreaming(s.messages)).toBe(true);
  });

  it("done 之后 = 不在生成", () => {
    const s = run([start, iter, delta, { type: "done", turnId: TID }]);
    expect(isStreaming(s.messages)).toBe(false);
  });

  /**
   * ⭐⭐ 这条是防回归的**核心**：插嘴之后 STOP 按钮不能消失。
   *
   * 如果实现写成 `messages[messages.length-1].kind === "assistant"`，
   * 插嘴消息追加在最后 ⇒ 判定成「没在生成」⇒ **agent 还在干活、按钮却没了**。
   * 而这个 bug 的表现是「偶尔点不到 STOP」，最难查。
   */
  it("⭐⭐ 生成中插嘴（用户消息追加在最后）—— 仍然算生成中", () => {
    const s = run([start, iter, delta]);
    // 用户插嘴：send() 是乐观追加，user 消息排在 assistant 后面
    const after = appendUser(s, "顺便看下空气质量", "u2");

    // 前提：确实是「user 在最后」这个形状（否则这条测试在验别的东西）
    expect(after.messages[after.messages.length - 1].kind).toBe("user");

    expect(isStreaming(after.messages)).toBe(true);
  });

  it("⭐⭐ 插嘴后这一轮跑完 —— 才转成没在生成", () => {
    const s = run([start, iter, delta]);
    const after = appendUser(s, "插一句", "u2");
    const done = applyEvent(after, { type: "done", turnId: TID });
    expect(isStreaming(done.messages)).toBe(false);
  });
});

/**
 * ⭐ **thinking 块该不该默认展开**（2026-10-31 真机反馈修的）。
 *
 * # 这个文件守什么
 *
 * 原来的判据只有 `!hasText` —— **没正文就展开**。
 *
 * 出发点是对的：模型只给了 reasoning 没给正文时，折叠起来就是**空白气泡**
 * （用户什么都看不见，以为坏了）。
 *
 * ⚠️ 但它漏了一档：**被 abort 的 turn**。
 * 用户点「停止」= 他不想再看这轮了，此时还给他摊开一大块推理过程，反直觉。
 * 真机上的表现是「aborted 的那轮思维链一直摊着」，看着像"被持久化了"，
 * 其实不是持久化 —— 是**每次渲染都用默认值把它打开**。
 *
 * ⭐ 判据：**默认值不是"有没有内容"，是"用户还想不想看"。**
 */
describe("shouldExpandThinking", () => {
  it("有正文 ⇒ 折叠（默认形态）", () => {
    expect(shouldExpandThinking(true, false)).toBe(false);
    expect(shouldExpandThinking(true, true)).toBe(false);
  });

  /**
   * ⚠️ 没正文 + 没 abort ⇒ **必须展开**。
   *
   * 这是原有的意图，不能因为修 abort 就一起改掉 ——
   * 折叠起来用户看到的是个空白气泡，比展开更糟。
   */
  it("没正文、正常结束 ⇒ 展开（否则是空白气泡）", () => {
    expect(shouldExpandThinking(false, false)).toBe(true);
    // 流式中：还没结束，自然也不算 aborted
    expect(shouldExpandThinking(false, false)).toBe(true);
  });

  /**
   * ⭐ 这条是本次修的正主。
   *
   * ⚠️ **`isAborted` 是消息级的**：一个多 iter 的 turn 里，
   * 只有最后一个 iter 带 `endReason`，前面几个是 `undefined`。
   * 逐 iter 判的话前几个思维链照旧摊着（真机就是这样，看起来像"修了一半"）。
   */
  it("⭐ 没正文 + 被 abort ⇒ 折叠（用户主动打断，不想再看了）", () => {
    expect(shouldExpandThinking(false, true)).toBe(false);
  });

  /**
   * ⚠️ 别的异常结束**不**折叠。
   *
   * `max_iterations` / `failed` 都是「没跑完但不是用户喊停」——
   * 那时内容对用户仍有价值，展开让他看到究竟发生了什么。
   * （所以它们是 `isAborted = false`，走「没正文 ⇒ 展开」那一档。）
   */
  it("没正文 + 别的异常结束 ⇒ 仍然展开（不是用户喊停）", () => {
    expect(shouldExpandThinking(false, false)).toBe(true);
  });


  describe("⭐ 中途插嘴：封口当前段、另起一个气泡（2026-11-01）", () => {
    // 真实场景：agent 跑 10 个 sleep，用户跑到一半插嘴
    const run = (events: AgentStreamEvent[], st: ChatState = emptyState) =>
      events.reduce((acc, e) => applyEvent(acc, e), st);

    it("插嘴后下一个 iterStart 新开一段，id 不撞", () => {
      let st = run([
        { type: "turnStart", turnId: TID },
        { type: "iterStart", turnId: TID, iter: 1 },
        { type: "delta", turnId: TID, iter: 1, text: "跑第 1 个" },
      ]);
      // 用户插嘴（前端乐观追加）
      st = appendUser(st, "嘻嘻", "u-1");
      // agent 消费到插嘴后，接着跑下一个 iter
      st = run(
        [
          { type: "iterStart", turnId: TID, iter: 2 },
          { type: "delta", turnId: TID, iter: 2, text: "看到了" },
        ],
        st,
      );

      // ① 形状：assistant / user / assistant
      expect(st.messages.map((m) => m.kind)).toEqual(["assistant", "user", "assistant"]);

      // ② id 各不相同（`{#each (m.id)}` 见重复 key 会崩）
      const ids = st.messages.map((m) => m.id);
      expect(new Set(ids).size).toBe(ids.length);

      // ③ 前一段被收口（不再「正在输入」）
      const [seg1, , seg2] = st.messages as [AssistantTurn, any, AssistantTurn];
      expect(seg1.status).toBe("done");
      expect(seg2.status).toBe("streaming");

      // ④ 内容各归各的，不能串
      expect(textOf(seg1)).toBe("跑第 1 个");
      expect(textOf(seg2)).toBe("看到了");
      // user 消息还在，且分界正确
      expect((st.messages[1] as any).text).toBe("嘻嘻");
    });

    it("没插嘴时行为不变（一个 turn 仍是一条消息）", () => {
      const st = run([
        { type: "turnStart", turnId: TID },
        { type: "iterStart", turnId: TID, iter: 1 },
        { type: "delta", turnId: TID, iter: 1, text: "a" },
        { type: "iterStart", turnId: TID, iter: 2 },
        { type: "delta", turnId: TID, iter: 2, text: "b" },
      ]);
      expect(st.messages).toHaveLength(1);
      expect((st.messages[0] as AssistantTurn).iters).toHaveLength(2);
    });

    it("插两次嘴 ⇒ 三段，形状交替", () => {
      let st = run([{ type: "turnStart", turnId: TID }, { type: "iterStart", turnId: TID, iter: 1 }]);
      st = appendUser(st, "第一次插嘴", "u-1");
      st = run([{ type: "iterStart", turnId: TID, iter: 2 }], st);
      st = appendUser(st, "第二次插嘴", "u-2");
      st = run([{ type: "iterStart", turnId: TID, iter: 3 }], st);

      expect(st.messages.map((m) => m.kind)).toEqual([
        "assistant", "user", "assistant", "user", "assistant",
      ]);
      const ids = st.messages.map((m) => m.id);
      expect(new Set(ids).size).toBe(5);
    });

    it("⭐ done 时收口所有段，耗时只给最后一段", () => {
      // 插嘴 → 新 iterStart（真的切成两段）→ done
      let st = run([{ type: "turnStart", turnId: TID }, { type: "iterStart", turnId: TID, iter: 1 }]);
      st = appendUser(st, "插嘴", "u-1");
      st = run(
        [
          { type: "iterStart", turnId: TID, iter: 2 },
          { type: "delta", turnId: TID, iter: 2, text: "第二段" },
          { type: "done", turnId: TID, elapsedMs: 1234 },
        ],
        st,
      );

      const segs = st.messages.filter((m) => m.kind === "assistant") as AssistantTurn[];
      expect(segs).toHaveLength(2);
      for (const s of segs) expect(s.status).toBe("done");
      // 耗时只给最后一段（界面上显示在整轮末尾，前面那段不该各带一个）
      expect(segs[1].elapsedMs).toBe(1234);
      expect(segs[0].elapsedMs).toBeUndefined();
    });

    it("⚠️ 插嘴后 agent 直接结束（没有新 iterStart）：段仍要收口，别一直闪「正在输入」", () => {
      let st = run([
        { type: "turnStart", turnId: TID },
        { type: "iterStart", turnId: TID, iter: 1 },
        { type: "delta", turnId: TID, iter: 1, text: "跑着" },
      ]);
      st = appendUser(st, "停下吧", "u-1");
      st = run([{ type: "done", turnId: TID, elapsedMs: 999 }], st);

      const segs = st.messages.filter((m) => m.kind === "assistant") as AssistantTurn[];
      expect(segs).toHaveLength(1); // 没有新 iter，所以只有一段
      expect(segs[0].status).toBe("done");
      expect(segs[0].elapsedMs).toBe(999);
    });

    it("⭐⭐ 判据防错：turnId 互为前缀时不能误判（t1#1 vs t1#10）", () => {
      let st = run([
        { type: "turnStart", turnId: "t1#1" },
        { type: "iterStart", turnId: "t1#1", iter: 1 },
        { type: "delta", turnId: "t1#1", iter: 1, text: "A" },
      ]);
      // 另一个 turn，id 是前一个的前缀关系
      st = run(
        [
          { type: "turnStart", turnId: "t1#10" },
          { type: "iterStart", turnId: "t1#10", iter: 1 },
          { type: "delta", turnId: "t1#10", iter: 1, text: "B" },
        ],
        st,   // ← 别忘了带上旧状态
      );
      expect(st.messages).toHaveLength(2);
      expect(textOf(st.messages[0])).toBe("A");
      expect(textOf(st.messages[1])).toBe("B");
    });

    it("插嘴后 delta 只写进新段，旧段不再被改", () => {
      let st = run([
        { type: "turnStart", turnId: TID },
        { type: "iterStart", turnId: TID, iter: 1 },
        { type: "delta", turnId: TID, iter: 1, text: "旧" },
      ]);
      st = appendUser(st, "插", "u-1");
      st = run([{ type: "iterStart", turnId: TID, iter: 2 }], st);
      // 又来一条 iter-1 的 delta（迟到的事件）
      st = run([{ type: "delta", turnId: TID, iter: 1, text: "迟到" }], st);

      const segs = st.messages.filter((m) => m.kind === "assistant") as AssistantTurn[];
      // 旧段不受影响
      expect(textOf(segs[0])).toBe("旧");
    });
  });
});

/*
 * `turnIdOf` —— 段 id → 轮次 id。
 *
 * ⚠️ 这个函数存在的**唯一理由**是「段 id 的格式只该有一个地方知道」。
 * 所以测试要钉住**格式本身**，而不只是「看起来能用」：
 * 将来改段 id 格式（比如 `#s2` 改成 `-2`），下面这些必须红。
 */
describe("turnIdOf", () => {
  it("第一段（沿用 turnId）原样返回", () => {
    expect(turnIdOf("t1#3")).toBe("t1#3");
  });

  it("插嘴切出来的后续段，剥掉段后缀", () => {
    expect(turnIdOf("t1#3#s2")).toBe("t1#3");
    expect(turnIdOf("t1#3#s10")).toBe("t1#3");
  });

  it("⚠️ 已知局限：agent id 里如果真有 `#s` 会被误切", () => {
    /*
     * 格式是 `{agent}#{turn}`，段后缀是 `#s{k}`。函数只找**第一个** `#s`，
     * 所以 agent id 里含 `#s` 时会切错（上面那个会返回 "a"）。
     *
     * 这条测试**不改行为，只记录局限** —— 写下它是因为：
     * 将来有人给 agent id 加了 `#`，出问题时会先看到这里，而不是瞎猜。
     *
     * 为什么现在不是问题：agent id = profile 目录名，不允许 `#`。
     */
    expect(turnIdOf("a#s1#2")).toBe("a");
  });

  it("没有段后缀就是 turnId，不会返回空", () => {
    expect(turnIdOf("single")).toBe("single");
  });
});

/**
 * #583 —— running 的 tool 行要能显示「跑了多久」。
 *
 * ## 分工（测什么 / 不测什么）
 *
 * `startedAt` 的**来源**在 `chatStore` 的 `enrich()`（那里才允许调
 * `performance.now()`）。reducer 只**搬运**。
 *
 * ⇒ 这里只验搬运。时间从哪里来是 store 层的事，不是本文件的职责。
 */
describe("#583 工具的 startedAt", () => {
  const toolCall = (extra: Record<string, unknown> = {}): AgentStreamEvent =>
    ({
      type: "toolCall",
      turnId: TID,
      iter: 1,
      callId: "c1",
      name: "bash",
      args: '{"command":"sleep 60"}',
      ...extra,
    }) as AgentStreamEvent;

  it("toolCall 带 startedAt ⇒ 透传到 ToolPart（running 态能算出跑了多久）", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      toolCall({ startedAt: 12345 }),
    ]);

    const p = partsOfIter(s)[0] as ToolPart;
    expect(p.kind).toBe("tool");
    expect(p.status).toBe("running");
    expect(p.startedAt).toBe(12345);
  });

  /**
   * ⚠️⚠️ 「不知道起点」和「起点是 0」是两件不同的事。
   *
   * 写成 `startedAt: e.startedAt ?? 0` 的话，ticker 会算
   * `performance.now() - 0` = 页面已加载的全部毫秒数（几万秒），
   * 界面上出现一个巨大的假数字 —— 比不显示坏得多。
   *
   * 所以这个字段**必须是「缺席」而不是 `undefined` 值**。
   */
  it("⭐ 没有 startedAt（历史 / 重连）⇒ 字段缺席，不是 0", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      toolCall(),
    ]);

    const p = partsOfIter(s)[0] as ToolPart;
    expect("startedAt" in p).toBe(false);
  });

  /**
   * ⭐⭐ **护栏：reducer 不许自己造时间。**
   *
   * 同一个 state + 同一个事件调两次，结果必须逐字段相等。
   *
   * 如果哪天有人在 reducer 里写 `startedAt: performance.now()`，这里立刻红 ——
   * 因为那两次的值不同。
   *
   * ⚠️ 说清楚它的分量：这是**快速护栏**，不是证明。主证据是上面那条
   * 「字段缺席」—— 只要 reducer 不造时间，它就自然缺席。
   *
   * （本 issue 的第一版**真的**是在 reducer 里写的 `performance.now()`，
   * 被 reducer.ts 顶部那句「纯函数，零依赖」拦下来了，见 #583 的 PR 说明。）
   */
  it("⭐⭐ 同 state + 同事件，两次结果完全相等（reducer 零不确定性）", () => {
    const base = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
    ]);
    const e = toolCall();

    expect(applyEvent(base, e)).toEqual(applyEvent(base, e));
  });

  it("工具跑完后 elapsedMs 是真值，startedAt 不再参与显示", () => {
    const s = run([
      { type: "turnStart", turnId: TID },
      { type: "iterStart", turnId: TID, iter: 1 },
      toolCall({ startedAt: 1000 }),
      {
        type: "toolResult",
        turnId: TID,
        iter: 1,
        callId: "c1",
        name: "bash",
        result: "ok",
        ok: true,
        elapsedMs: 60000,
      },
    ]);

    const p = partsOfIter(s)[0] as ToolPart;
    expect(p.status).toBe("done");
    // ⭐ 上游算的真耗时，不是「前端收到的时刻差」
    expect(p.elapsedMs).toBe(60000);
  });

  /**
   * #674：实时会话里的消息**一直没有 `at`** ⇒ 每日分割线一条都不画。
   * 历史侧（`history.ts`）从 `turn.startedAt` 拿，所以刷新后才出现 ——
   * 同一个会话刷前刷后两种样子，这才是 bug。
   */
  describe("每日分割线的时间回填（#674）", () => {
    // 本地东八区：UTC 16:00:03 = 次日 00:00:03
    const AT = "2026-11-18T16:00:03.000Z";

    it("turnStart 带 at ⇒ user 和 assistant 拿到同一个值", () => {
      const s = run(
        [{ type: "turnStart", turnId: TID, at: AT }],
        appendUser(emptyState, "晚安", "u1"),
      );
      const u = s.messages[0] as UserMessage;
      expect(u.kind).toBe("user");
      expect(u.at).toBe(AT);
      expect(turnOf(s).at).toBe(AT);
      // ⭐ 必须是同一个值：分割线只认 turn 边界，不认「消息」
      //    （不一致就会把同一轮切成两半）
      expect(u.at).toBe(turnOf(s).at);
    });

    it("⭐ 同一轮跨午夜不会被切成两半", () => {
      // 昨天的对话（已定日）
      const prev = run(
        [{ type: "turnStart", turnId: "t0", at: "2026-11-18T10:00:00.000Z" }],
        appendUser(emptyState, "昨天说的", "u0"),
      );
      // 今天：user 23:59:58 发（无 at），engine 00:00:03 开跑
      const s = run(
        [{ type: "turnStart", turnId: TID, at: AT }],
        appendUser(prev, "快睡了", "u1"),
      );

      // 消息：user(昨) / assistant(t0) / user(今) / assistant(TID)
      // 分割线只能落在两**轮**之间（@0 和 @2），不能落在同一轮内部
      const breaks = dayBreakIndices(s.messages);
      expect([...breaks.keys()]).toEqual([0, 2]);
      expect(breaks.get(2)).toBe("2026-11-19");
    });

    it("turnStart 没有 at ⇒ 两边都不写（不知道就不猜）", () => {
      const s = run(
        [{ type: "turnStart", turnId: TID }],
        appendUser(emptyState, "hi", "u1"),
      );
      expect((s.messages[0] as UserMessage).at).toBeUndefined();
      expect(turnOf(s).at).toBeUndefined();
    });

    it("连发的多条 user（土狼时间合并成一轮）⇒ 都回填同一个 at", () => {
      let s = appendUser(emptyState, "第一句", "u1");
      s = appendUser(s, "第二句", "u2");
      s = run([{ type: "turnStart", turnId: TID, at: AT }], s);
      expect((s.messages[0] as UserMessage).at).toBe(AT);
      expect((s.messages[1] as UserMessage).at).toBe(AT);
      expect(turnOf(s).at).toBe(AT);
    });

    it("⚠️ 回填到 assistant 就停 —— 不会倒着改上一轮", () => {
      // 上一轮是完整的（user + assistant 都定了日）
      let s = run(
        [{ type: "turnStart", turnId: "t0", at: "2026-11-18T10:00:00.000Z" }],
        appendUser(emptyState, "上一轮", "u0"),
      );
      // 这一轮：user 乐观插入，然后 turnStart 到
      s = appendUser(s, "这一轮", "u2");
      s = run([{ type: "turnStart", turnId: TID, at: AT }], s);

      // 消息：[user(上) / assistant(t0) / user(本) / assistant(TID)]
      // 回填碰到 assistant 就停 ⇒ 上一轮那条的日期不变
      expect((s.messages[0] as UserMessage).at).toBe("2026-11-18T10:00:00.000Z");
      expect((s.messages[2] as UserMessage).at).toBe(AT);
    });

    it("⭐ 插嘴切段：新段继承 at，插嘴的那条 user 也补上", () => {
      // ⚠️ 插嘴**不会**产生新的 turnStart —— 同一个 turn 只是被切成多段。
      //    所以这条路径上的 at 只能从被封口的那段继承，不能指望 turnStart。
      let s = run(
        [{ type: "turnStart", turnId: TID, at: AT }],
        appendUser(emptyState, "开始", "u1"),
      );
      s = run([{ type: "iterStart", turnId: TID, iter: 1 }], s);
      s = appendUser(s, "插一句", "u2"); // 乐观插入，没有 at
      s = run([{ type: "iterStart", turnId: TID, iter: 2 }], s);

      // 消息：user(开始) / assistant(段1) / user(插嘴) / assistant(段2)
      expect(s.messages).toHaveLength(4);
      expect((s.messages[2] as UserMessage).at).toBe(AT);
      expect((s.messages[3] as AssistantTurn).at).toBe(AT);
    });
  });
});
