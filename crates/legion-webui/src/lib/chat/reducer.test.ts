import { describe, expect, it } from "vitest";
import {
  applyEvent,
  appendUser,
  emptyState,
  textOf,
  type ChatState,
  type TextPart,
  type ThinkingPart,
  type ToolPart,
} from "./reducer";
import type { AgentStreamEvent } from "$lib/ipc";

const MID = "m1";
const run = (events: AgentStreamEvent[], from: ChatState = emptyState) =>
  events.reduce<ChatState>(applyEvent, from);

/** 取第 n 条消息的 parts（断言里反复用，免得每处都写 `messages[0].parts`） */
const partsOf = (s: ChatState, i = 0) => s.messages[i].parts;

describe("reducer（纯函数状态机）", () => {
  it("appendUser 追加用户消息，且不改原状态（不可变）", () => {
    const s = appendUser(emptyState, "你好", "u1");
    expect(s.messages).toHaveLength(1);
    expect(s.messages[0]).toMatchObject({ id: "u1", role: "user" });
    expect(textOf(s.messages[0])).toBe("你好");
    expect(emptyState.messages).toHaveLength(0); // 原状态没被改
  });

  it("start 创建一条 streaming 的空消息（parts 为空数组，不是空字符串 part）", () => {
    const s = run([{ type: "start", messageId: MID }]);
    expect(s.messages[0]).toMatchObject({ id: MID, status: "streaming" });
    // ⭐ 关键：**没有 part** ≠ 「有一个空 text part」
    //    前者天然不渲染；后者会渲染出一个空气泡（老形状的坑）
    expect(partsOf(s)).toHaveLength(0);
  });

  it("delta 逐帧追加内容（流式吐字，续写同一段）", () => {
    const s = run([
      { type: "start", messageId: MID },
      { type: "delta", messageId: MID, text: "你" },
      { type: "delta", messageId: MID, text: "好" },
    ]);
    expect(partsOf(s)).toHaveLength(1);
    expect(partsOf(s)[0]).toMatchObject({ kind: "text", text: "你好" });
    expect(textOf(s.messages[0])).toBe("你好");
  });

  // ─────────────────────────────────────────────────────────────
  // ⭐ 以下是 parts[] 存在的理由：**顺序**
  // ─────────────────────────────────────────────────────────────

  it("⭐⭐ 正文 → 工具 → 正文 交错时，顺序原样保留（老形状做得到吗？做不到）", () => {
    const s = run([
      { type: "start", messageId: MID },
      { type: "delta", messageId: MID, text: "我先看一眼。" },
      { type: "tool_call", messageId: MID, callId: "c1", name: "read", args: '{"p":"a.ts"}' },
      { type: "tool_result", messageId: MID, callId: "c1", name: "read", result: "内容", ok: true, elapsedMs: 180 },
      { type: "delta", messageId: MID, text: "找到了。" },
    ]);

    // 顺序 = 数组顺序 = 真实发生顺序
    expect(partsOf(s).map((p) => p.kind)).toEqual(["text", "tool", "text"]);
    expect((partsOf(s)[0] as TextPart).text).toBe("我先看一眼。");
    expect((partsOf(s)[2] as TextPart).text).toBe("找到了。");
    // ← 老形状（content + toolCalls 两个平行字段）只能渲染成
    //   「工具 → 我先看一眼。找到了。」—— 顺序全错，且看起来不像错。
  });

  it("⭐ 两轮工具交替：工具之间夹的正文各自成段，不会串成一段", () => {
    const s = run([
      { type: "start", messageId: MID },
      { type: "delta", messageId: MID, text: "A" },
      { type: "tool_call", messageId: MID, callId: "c1", name: "read", args: "{}" },
      { type: "delta", messageId: MID, text: "B" },
      { type: "tool_call", messageId: MID, callId: "c2", name: "bash", args: "{}" },
      { type: "delta", messageId: MID, text: "C" },
    ]);

    expect(partsOf(s).map((p) => p.kind)).toEqual([
      "text",
      "tool",
      "text",
      "tool",
      "text",
    ]);
    const texts = partsOf(s)
      .filter((p): p is TextPart => p.kind === "text")
      .map((p) => p.text);
    expect(texts).toEqual(["A", "B", "C"]);
  });

  it("⚠️ 已 done 的 text part 不会被后续 delta「复活」续写", () => {
    // 判据里 `status === "streaming"` 不能省：少了它，一个已定稿的段会被接着写，
    // 两段本该分开的内容串成一段（重连 / 补发场景）。
    const s = run([
      { type: "start", messageId: MID },
      { type: "delta", messageId: MID, text: "第一段" },
      { type: "done", messageId: MID },
      { type: "delta", messageId: MID, text: "第二段" },
    ]);
    expect(partsOf(s)).toHaveLength(2);
    expect((partsOf(s)[0] as TextPart).text).toBe("第一段");
    expect((partsOf(s)[0] as TextPart).status).toBe("done");
    expect((partsOf(s)[1] as TextPart).text).toBe("第二段");
    expect((partsOf(s)[1] as TextPart).status).toBe("streaming");
  });

  // ─────────────────────────────────────────────────────────────
  // 思维链
  // ─────────────────────────────────────────────────────────────

  it("thinking_delta 生成 thinking part，与 text part 并列（不混进正文）", () => {
    const s = run([
      { type: "start", messageId: MID },
      { type: "thinking_delta", messageId: MID, text: "他问的是……" },
      { type: "delta", messageId: MID, text: "我的看法是" },
    ]);
    expect(partsOf(s).map((p) => p.kind)).toEqual(["thinking", "text"]);
    // thinking 不计进「纯文本」—— 复制/搜索不该带出心里话
    expect(textOf(s.messages[0])).toBe("我的看法是");
  });

  it("⭐⭐ 只有思考、没有正文：结构上就成立，不需要任何特殊处理", () => {
    // 煊 2026-10-22：LLM 只思考不回答是**常态**，不是故障。
    // `parts[]` 下没有 text part ⇒ 天然不渲染正文（老形状得渲染空 <p> 再藏起来）。
    const s = run([
      { type: "start", messageId: MID },
      { type: "thinking_delta", messageId: MID, text: "算了，不说了。" },
      { type: "done", messageId: MID },
    ]);
    expect(partsOf(s).map((p) => p.kind)).toEqual(["thinking"]);
    expect((partsOf(s)[0] as ThinkingPart).text).toBe("算了，不说了。");
    expect((partsOf(s)[0] as ThinkingPart).status).toBe("done");
    expect(textOf(s.messages[0])).toBe("");
    // 消息本身仍然保留（它承载了 thinking，删了就什么都看不见）
    expect(s.messages[0].status).toBe("done");
  });

  // ─────────────────────────────────────────────────────────────
  // 工具配对 / 状态流转
  // ─────────────────────────────────────────────────────────────

  it("tool_call → tool_result 状态流转 running → done，并带上真实耗时", () => {
    const mid = run([
      { type: "start", messageId: MID },
      { type: "tool_call", messageId: MID, callId: "c1", name: "web_search", args: "{}" },
    ]);
    expect(partsOf(mid)[0]).toMatchObject({
      kind: "tool",
      callId: "c1",
      name: "web_search",
      status: "running",
    });

    const done = applyEvent(mid, {
      type: "tool_result",
      messageId: MID,
      callId: "c1",
      name: "web_search",
      result: "晴",
      ok: true,
      elapsedMs: 842,
    });
    expect(partsOf(done)[0]).toMatchObject({
      result: "晴",
      status: "done",
      elapsedMs: 842,
    });
  });

  it("⚠️ ok=false（失败 / 未知工具 / 被中断）⇒ status=error，且 detail 带原因", () => {
    // 上游 ToolComplete 的 `ok: false` 覆盖三种情况，中文都叫「没成功」，
    // 但界面上必须能区分「失败了」和「正在跑」。
    const mid = run([
      { type: "start", messageId: MID },
      { type: "tool_call", messageId: MID, callId: "c1", name: "bash", args: "{}" },
    ]);
    const after = applyEvent(mid, {
      type: "tool_result",
      messageId: MID,
      callId: "c1",
      name: "bash",
      result: "timeout",
      ok: false,
      elapsedMs: 30000,
      detail: "超时",
    });
    expect(partsOf(after)[0]).toMatchObject({
      status: "error",
      detail: "超时",
    });
  });

  it("⭐ 同名工具并发：按 callId 配对，结果不会互相污染", () => {
    // 两个 read_file 同时跑（exec_tools 是 tokio::spawn 并发）。
    // 曾经按 name 配对 ⇒ 前一个结果写进所有同名项，后一个结果被丢弃。
    const mid = run([
      { type: "start", messageId: MID },
      { type: "tool_call", messageId: MID, callId: "cA", name: "read_file", args: '{"p":"a.rs"}' },
      { type: "tool_call", messageId: MID, callId: "cB", name: "read_file", args: '{"p":"b.rs"}' },
    ]);
    expect(partsOf(mid).filter((p) => p.kind === "tool")).toHaveLength(2);

    // ⚠️ 故意让后发起的先返回（真实并发就是这样）
    const afterB = applyEvent(mid, {
      type: "tool_result", messageId: MID, callId: "cB", name: "read_file",
      result: "B 的内容", ok: true, elapsedMs: 10,
    });
    const afterA = applyEvent(afterB, {
      type: "tool_result", messageId: MID, callId: "cA", name: "read_file",
      result: "A 的内容", ok: true, elapsedMs: 20,
    });

    const tools = partsOf(afterA).filter((p): p is ToolPart => p.kind === "tool");
    expect(tools[0]).toMatchObject({ callId: "cA", result: "A 的内容", status: "done" });
    expect(tools[1]).toMatchObject({ callId: "cB", result: "B 的内容", status: "done" });
    // 关键断言：两个结果都在、且各归各的
    expect(tools[0].result).not.toBe(tools[1].result);
  });

  it("tool_result 找不到对应 callId 时不动任何项（不误伤）", () => {
    const mid = run([
      { type: "start", messageId: MID },
      { type: "tool_call", messageId: MID, callId: "cA", name: "read_file", args: "{}" },
    ]);
    const after = applyEvent(mid, {
      type: "tool_result", messageId: MID, callId: "不存在的id", name: "read_file",
      result: "X", ok: true, elapsedMs: 1,
    });
    expect(partsOf(after)[0]).toMatchObject({ callId: "cA", status: "running" });
    expect((partsOf(after)[0] as ToolPart).result).toBeUndefined();
  });

  // ─────────────────────────────────────────────────────────────
  // 终态收口
  // ─────────────────────────────────────────────────────────────

  it("⭐ done / error 会收口所有还在 streaming 的 part（否则光标一直闪）", () => {
    const ended = run([
      { type: "start", messageId: MID },
      { type: "thinking_delta", messageId: MID, text: "想" },
      { type: "delta", messageId: MID, text: "说" },
      { type: "done", messageId: MID },
    ]);
    expect(ended.messages[0].status).toBe("done");
    // 消息定稿了，里面每一段都得定稿 —— 漏掉的话 text part 永远 streaming
    expect(ended.messages[0].parts.every((p) => p.kind === "tool" || p.status === "done")).toBe(true);

    const errored = run([
      { type: "start", messageId: MID },
      { type: "delta", messageId: MID, text: "半截" },
      { type: "error", messageId: MID, detail: "429" },
    ]);
    expect(errored.messages[0].status).toBe("error");
    expect(errored.messages[0].error).toBe("429");
    expect((errored.messages[0].parts[0] as TextPart).status).toBe("done");
  });

  it("事件指向未知 id 时不炸、不乱改", () => {
    const s = run([
      { type: "start", messageId: MID },
      { type: "delta", messageId: "不存在", text: "X" },
    ]);
    expect(s.messages).toHaveLength(1);
    expect(partsOf(s)).toHaveLength(0);
  });
});
