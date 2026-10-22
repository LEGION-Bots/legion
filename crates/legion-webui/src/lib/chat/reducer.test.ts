import { describe, expect, it } from "vitest";
import {
  applyEvent,
  appendUser,
  emptyState,
  type ChatState,
} from "./reducer";
import type { AgentStreamEvent } from "$lib/ipc";

const MID = "m1";
const run = (events: AgentStreamEvent[], from: ChatState = emptyState) =>
  events.reduce<ChatState>(applyEvent, from);

describe("reducer（纯函数状态机）", () => {
  it("appendUser 追加用户消息，且不改原状态（不可变）", () => {
    const s = appendUser(emptyState, "你好", "u1");
    expect(s.messages).toHaveLength(1);
    expect(s.messages[0]).toMatchObject({
      id: "u1",
      role: "user",
      content: "你好",
    });
    expect(emptyState.messages).toHaveLength(0); // 原状态没被改
  });

  it("start 创建一条 streaming 的助手消息", () => {
    const s = run([{ type: "start", messageId: MID }]);
    expect(s.messages[0]).toMatchObject({ id: MID, status: "streaming" });
    expect(s.messages[0].content).toBe("");
  });

  it("delta 逐帧追加内容（流式吐字）", () => {
    const s = run([
      { type: "start", messageId: MID },
      { type: "delta", messageId: MID, text: "你" },
      { type: "delta", messageId: MID, text: "好" },
    ]);
    expect(s.messages[0].content).toBe("你好");
  });

  it("tool_call → tool_result 状态流转 running → done", () => {
    const mid = run([
      { type: "start", messageId: MID },
      {
        type: "tool_call",
        messageId: MID,
        callId: "c1",
        name: "web_search",
        args: "{}",
      },
    ]);
    expect(mid.messages[0].toolCalls[0]).toMatchObject({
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
    });
    expect(done.messages[0].toolCalls[0]).toMatchObject({
      result: "晴",
      status: "done",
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
    expect(mid.messages[0].toolCalls).toHaveLength(2);

    // ⚠️ 故意让后发起的先返回（真实并发就是这样）
    const afterB = applyEvent(mid, {
      type: "tool_result",
      messageId: MID,
      callId: "cB",
      name: "read_file",
      result: "B 的内容",
    });
    const afterA = applyEvent(afterB, {
      type: "tool_result",
      messageId: MID,
      callId: "cA",
      name: "read_file",
      result: "A 的内容",
    });

    const [a, b] = afterA.messages[0].toolCalls;
    expect(a).toMatchObject({ callId: "cA", result: "A 的内容", status: "done" });
    expect(b).toMatchObject({ callId: "cB", result: "B 的内容", status: "done" });
    // 关键断言：两个结果都在、且各归各的
    expect(a.result).not.toBe(b.result);
  });

  it("tool_result 找不到对应 callId 时不动任何项（不误伤）", () => {
    const mid = run([
      { type: "start", messageId: MID },
      { type: "tool_call", messageId: MID, callId: "cA", name: "read_file", args: "{}" },
    ]);
    const after = applyEvent(mid, {
      type: "tool_result",
      messageId: MID,
      callId: "不存在的id",
      name: "read_file",
      result: "X",
    });
    expect(after.messages[0].toolCalls[0]).toMatchObject({
      callId: "cA",
      status: "running",
    });
    expect(after.messages[0].toolCalls[0].result).toBeUndefined();
  });

  it("done / error 置终态", () => {
    const ended = run([
      { type: "start", messageId: MID },
      { type: "done", messageId: MID },
    ]);
    expect(ended.messages[0].status).toBe("done");

    const errored = run([
      { type: "start", messageId: MID },
      { type: "error", messageId: MID, detail: "429" },
    ]);
    expect(errored.messages[0].status).toBe("error");
    expect(errored.messages[0].error).toBe("429");
  });

  it("事件指向未知 id 时不炸、不乱改", () => {
    const s = run([
      { type: "start", messageId: MID },
      { type: "delta", messageId: "不存在", text: "X" },
    ]);
    expect(s.messages).toHaveLength(1);
    expect(s.messages[0].content).toBe("");
  });
});
