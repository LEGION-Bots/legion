import { describe, expect, it } from "vitest";
import {
  allParts,
  applyEvent,
  appendUser,
  emptyState,
  hasPart,
  textOf,
  type AssistantTurn,
  type ChatState,
  type ChatMessage,
  type TextPart,
  type ThinkingPart,
  type ToolPart,
} from "./reducer";
import type { AgentStreamEvent } from "$lib/ipc";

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
    const s = run([{ type: "turn_start", turnId: TID }]);
    expect(turnOf(s)).toMatchObject({ kind: "assistant", id: TID, status: "streaming" });
    // ⭐ 关键：**没有 iter** ≠ 「有一个空 iter」—— 前者天然不画圆点
    expect(turnOf(s).iters).toHaveLength(0);
  });

  it("iter_start 追加一个 iter，编号用**上游给的**而不是自己数", () => {
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "iter_start", turnId: TID, iter: 2 },
    ]);
    expect(turnOf(s).iters.map((i) => i.index)).toEqual([1, 2]);
  });

  it("⚠️ 编号跟上游走：上游跳号时前端也跳（不自己 num+1）", () => {
    // 自己数会导致「某个 iter 空被跳过后编号全错位」，
    // 而编号一旦和上游对不上，排查时分不清是哪一轮。
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "iter_start", turnId: TID, iter: 3 }, // 上游给了 3（2 被跳过）
    ]);
    expect(turnOf(s).iters.map((i) => i.index)).toEqual([1, 3]);
  });

  it("delta 逐帧追加到**对应 iter**（不串到别的 iter）", () => {
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "第" },
      { type: "delta", turnId: TID, iter: 1, text: "一" },
      { type: "iter_start", turnId: TID, iter: 2 },
      { type: "delta", turnId: TID, iter: 2, text: "第" },
      { type: "delta", turnId: TID, iter: 2, text: "二" },
    ]);
    expect(partsOfIter(s, 1).map((p) => (p as TextPart).text)).toEqual(["第一"]);
    expect(partsOfIter(s, 2).map((p) => (p as TextPart).text)).toEqual(["第二"]);
  });

  it("delta 指向不存在的 iter 时不动任何东西（不误伤）", () => {
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 99, text: "野的" },
    ]);
    expect(partsOfIter(s, 1)).toHaveLength(0);
  });

  // ─────────────────────────────────────────────────────────────
  // ⭐ parts[] 存在的理由：**顺序**
  // ─────────────────────────────────────────────────────────────

  it("⭐⭐ 正文 → 工具 → 正文 交错时，顺序原样保留（老形状做得到吗？做不到）", () => {
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "我先看一眼。" },
      { type: "tool_call", turnId: TID, iter: 1, callId: "c1", name: "read", args: '{"p":"a.ts"}' },
      {
        type: "tool_result", turnId: TID, iter: 1, callId: "c1", name: "read",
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
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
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
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "A" },
      { type: "iter_done", turnId: TID, iter: 1, hasMessage: true },
      { type: "iter_start", turnId: TID, iter: 2 },
      { type: "tool_call", turnId: TID, iter: 2, callId: "c1", name: "read", args: "{}" },
      { type: "iter_done", turnId: TID, iter: 2, hasMessage: true },
      { type: "iter_start", turnId: TID, iter: 3 },
      { type: "delta", turnId: TID, iter: 3, text: "C" },
      { type: "iter_done", turnId: TID, iter: 3, hasMessage: true },
    ]);

    const t = turnOf(s);
    expect(t.iters).toHaveLength(3);
    expect(t.iters.map((i) => i.parts.length)).toEqual([1, 1, 1]);
    // ⭐ 一个 turn 一个消息 ⇒ 3 个 iter；压平的话这里会是 1 个 parts 数组
    expect(t.iters[1].parts[0].kind).toBe("tool");
  });

  it("⭐ iter_done 只记 reason，不删 parts（只有 thinking 的 iter 不能丢）", () => {
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "thinking_delta", turnId: TID, iter: 1, text: "想了想" },
      // ⚠️ 上游 has_message 的语义是「有没有产出 assistant 消息」，
      //    只有 reasoning 也算 true。即便给 false，我们也不该把 thinking 删掉。
      { type: "iter_done", turnId: TID, iter: 1, hasMessage: true },
    ]);
    expect(partsOfIter(s, 1).map((p) => p.kind)).toEqual(["thinking"]);
  });

  it("⭐ 三种异常结束各自记进对应的 iter（Normal 不记）", () => {
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "a" },
      { type: "iter_done", turnId: TID, iter: 1, hasMessage: true }, // Normal
      { type: "iter_start", turnId: TID, iter: 2 },
      { type: "delta", turnId: TID, iter: 2, text: "b" },
      { type: "iter_done", turnId: TID, iter: 2, hasMessage: true, endReason: "max_iterations" },
      { type: "iter_start", turnId: TID, iter: 3 },
      { type: "delta", turnId: TID, iter: 3, text: "c" },
      { type: "iter_done", turnId: TID, iter: 3, hasMessage: true, endReason: "aborted" },
    ]);
    const t = turnOf(s);
    expect(t.iters[0].endReason).toBeUndefined(); // Normal ⇒ 不显示任何提示
    expect(t.iters[1].endReason).toBe("max_iterations");
    expect(t.iters[2].endReason).toBe("aborted");
  });

  // ─────────────────────────────────────────────────────────────
  // 思维链
  // ─────────────────────────────────────────────────────────────

  it("thinking_delta 生成 thinking part，与 text part 并列（不混进正文）", () => {
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "thinking_delta", turnId: TID, iter: 1, text: "他问的是……" },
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
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "thinking_delta", turnId: TID, iter: 1, text: "算了，不说了。" },
      { type: "iter_done", turnId: TID, iter: 1, hasMessage: true },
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
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "tool_call", turnId: TID, iter: 1, callId: "c1", name: "web_search", args: "{}" },
    ]);
    expect(partsOfIter(mid)[0]).toMatchObject({
      kind: "tool",
      callId: "c1",
      status: "running",
    });

    const done = applyEvent(mid, {
      type: "tool_result", turnId: TID, iter: 1, callId: "c1", name: "web_search",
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
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "tool_call", turnId: TID, iter: 1, callId: "c1", name: "bash", args: "{}" },
    ]);
    const after = applyEvent(mid, {
      type: "tool_result", turnId: TID, iter: 1, callId: "c1", name: "bash",
      result: "timeout", ok: false, elapsedMs: 30000, detail: "超时",
    });
    expect(partsOfIter(after)[0]).toMatchObject({ status: "error", detail: "超时" });
  });

  it("⭐ 同名工具并发：按 callId 配对，结果不会互相污染", () => {
    const mid = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "tool_call", turnId: TID, iter: 1, callId: "cA", name: "read_file", args: '{"p":"a.rs"}' },
      { type: "tool_call", turnId: TID, iter: 1, callId: "cB", name: "read_file", args: '{"p":"b.rs"}' },
    ]);
    expect(partsOfIter(mid).filter((p) => p.kind === "tool")).toHaveLength(2);

    // ⚠️ 故意让后发起的先返回（真实并发就是这样）
    const afterB = applyEvent(mid, {
      type: "tool_result", turnId: TID, iter: 1, callId: "cB", name: "read_file",
      result: "B 的内容", ok: true, elapsedMs: 10,
    });
    const afterA = applyEvent(afterB, {
      type: "tool_result", turnId: TID, iter: 1, callId: "cA", name: "read_file",
      result: "A 的内容", ok: true, elapsedMs: 20,
    });

    const tools = partsOfIter(afterA).filter((p): p is ToolPart => p.kind === "tool");
    expect(tools[0]).toMatchObject({ callId: "cA", result: "A 的内容", status: "done" });
    expect(tools[1]).toMatchObject({ callId: "cB", result: "B 的内容", status: "done" });
    expect(tools[0].result).not.toBe(tools[1].result);
  });

  it("tool_result 找不到对应 callId 时不动任何项（不误伤）", () => {
    const mid = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "tool_call", turnId: TID, iter: 1, callId: "cA", name: "read_file", args: "{}" },
    ]);
    const after = applyEvent(mid, {
      type: "tool_result", turnId: TID, iter: 1, callId: "不存在的id", name: "read_file",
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
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "甲" },
      { type: "iter_done", turnId: TID, iter: 1, hasMessage: true },
      { type: "iter_start", turnId: TID, iter: 2 },
      { type: "thinking_delta", turnId: TID, iter: 2, text: "乙" },
      { type: "done", turnId: TID },
    ]);
    expect(turnOf(ended).status).toBe("done");
    // 两个 iter 的 part 都得定稿（只收最后一个 iter 是常见漏法）
    for (const it of turnOf(ended).iters) {
      expect(it.parts.every((p) => p.kind === "tool" || p.status === "done")).toBe(true);
    }

    const errored = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "半截" },
      { type: "error", turnId: TID, detail: "429" },
    ]);
    expect(turnOf(errored).status).toBe("error");
    expect(turnOf(errored).error).toBe("429");
    expect((partsOfIter(errored)[0] as TextPart).status).toBe("done");
  });

  it("⭐ done 带 elapsedMs 就存下来；不带就保持 undefined（历史消息不显示）", () => {
    const withMs = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "x" },
      { type: "done", turnId: TID, elapsedMs: 278000 },
    ]);
    expect(turnOf(withMs).elapsedMs).toBe(278000);

    // ⭐ 历史消息：从没掐过表 ⇒ 没有这个数 ⇒ 渲染层「没有就不画」，不给兜底
    const noMs = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "x" },
      { type: "done", turnId: TID },
    ]);
    expect(turnOf(noMs).elapsedMs).toBeUndefined();
  });

  it("事件指向未知 turn 时不炸、不乱改", () => {
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "delta", turnId: "不存在", iter: 1, text: "X" },
    ]);
    expect(s.messages).toHaveLength(1);
    expect(turnOf(s).iters).toHaveLength(0);
  });

  it("allParts 是调试用的扁平视图（不是渲染路径）", () => {
    const s = run([
      { type: "turn_start", turnId: TID },
      { type: "iter_start", turnId: TID, iter: 1 },
      { type: "delta", turnId: TID, iter: 1, text: "a" },
      { type: "iter_start", turnId: TID, iter: 2 },
      { type: "delta", turnId: TID, iter: 2, text: "b" },
    ]);
    expect(allParts(turnOf(s))).toHaveLength(2);
    // user 消息没有 parts
    const u: ChatMessage = { kind: "user", id: "u", text: "x" };
    expect(allParts(u)).toEqual([]);
  });
});
