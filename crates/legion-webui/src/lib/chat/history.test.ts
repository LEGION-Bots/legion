import { describe, expect, it } from "vitest";

import { turnToChatMessages, turnsToChatMessages } from "./history";
import type { StoredMessage, StoredTurn } from "$lib/ipc";

function msg(over: Partial<StoredMessage> & { role: StoredMessage["role"] }): StoredMessage {
  return {
    content: "",
    parts: [],
    toolCalls: [],
    ...over,
  };
}

function turn(over: Partial<StoredTurn> = {}): StoredTurn {
  return {
    id: "t1#1",
    agentId: "t1",
    startedAt: "2026-10-27T12:00:00Z",
    cursor: 1,
    messages: [],
    ...over,
  };
}

describe("turnToChatMessages", () => {
  it("最简单的一轮：user + assistant 一条", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "你好" }),
          msg({ role: "assistant", content: "你好呀" }),
        ],
      }),
    );

    expect(got).toHaveLength(2);
    // ⭐ `at` = 这一轮的开始时间（每日分割线要靠它分组）
    expect(got[0]).toEqual({
      kind: "user",
      id: "t1#1#u0",
      text: "你好",
      at: "2026-10-27T12:00:00Z",
    });
    expect(got[1]).toMatchObject({
      kind: "assistant",
      id: "hist:t1#1",
      // ⭐ 同一个 turn 的 user 和 assistant **共享同一个 `at`** ——
      //    分割线只认 turn 边界，一轮里翻不了天
      at: "2026-10-27T12:00:00Z",
      status: "done",
      iters: [{ index: 1, parts: [{ kind: "text", text: "你好呀", status: "done" }] }],
    });
  });

  it("⭐ 一条 assistant = 一个 iter（不是一条 part）", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "改个 bug" }),
          msg({ role: "assistant", content: "我先看看" }),
          msg({ role: "assistant", content: "改好了" }),
        ],
      }),
    );

    const a = got[1] as Extract<(typeof got)[number], { kind: "assistant" }>;
    expect(a.iters).toHaveLength(2);
    expect(a.iters[0].index).toBe(1);
    expect(a.iters[1].index).toBe(2);
  });

  it("思维链在正文之前（它是「说之前想的」）", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "q" }),
          msg({ role: "assistant", content: "答", reasoning: "想一下" }),
        ],
      }),
    );

    const parts = (got[1] as Extract<(typeof got)[number], { kind: "assistant" }>).iters[0].parts;
    expect(parts).toEqual([
      { kind: "thinking", text: "想一下", status: "done" },
      { kind: "text", text: "答", status: "done" },
    ]);
  });

  it("⚠️ tool 消息**不新开 iter**，是填进对应那项的结果", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "读一下 a.rs" }),
          msg({
            role: "assistant",
            content: "我看看",
            toolCalls: [{ id: "c1", name: "read", arguments: '{"path":"a.rs"}' }],
          }),
          msg({ role: "tool", content: "fn main() {}", toolCallId: "c1" }),
          msg({ role: "assistant", content: "看完了" }),
        ],
      }),
    );

    const a = got[1] as Extract<(typeof got)[number], { kind: "assistant" }>;
    // 2 条 assistant ⇒ 2 个 iter（tool 不算）
    expect(a.iters).toHaveLength(2);

    const toolPart = a.iters[0].parts.find((p) => p.kind === "tool");
    expect(toolPart).toMatchObject({
      callId: "c1",
      name: "read",
      args: '{"path":"a.rs"}',
      result: "fn main() {}",
      status: "done",
    });
  });

  it("⚠️ 同名工具按 callId 配对（不能按 name，会串）", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "读两个文件" }),
          msg({
            role: "assistant",
            toolCalls: [
              { id: "c1", name: "read", arguments: '{"path":"a.rs"}' },
              { id: "c2", name: "read", arguments: '{"path":"b.rs"}' },
            ],
          }),
          msg({ role: "tool", content: "内容A", toolCallId: "c1" }),
          msg({ role: "tool", content: "内容B", toolCallId: "c2" }),
        ],
      }),
    );

    const parts = (got[1] as Extract<(typeof got)[number], { kind: "assistant" }>).iters[0].parts;
    const tools = parts.filter((p) => p.kind === "tool") as Array<{
      callId: string;
      result?: string;
    }>;
    expect(tools[0].result).toBe("内容A");
    expect(tools[1].result).toBe("内容B");
  });

  it("没配上的工具结果是 running（不是假装成功）", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "q" }),
          msg({
            role: "assistant",
            toolCalls: [{ id: "c1", name: "read", arguments: "{}" }],
          }),
          // 没有对应的 tool 消息（比如被中断了）
        ],
      }),
    );

    const parts = (got[1] as Extract<(typeof got)[number], { kind: "assistant" }>).iters[0].parts;
    const tool = parts.find((p) => p.kind === "tool");
    expect(tool).toMatchObject({ status: "running" });
    // ⚠️ 断言「字段不存在」而不是「值为 undefined」——
    //    JSON 序列化时 undefined 会被丢掉，两种写法测的不是一回事。
    expect(tool !== undefined && "result" in tool).toBe(false);
  });

  it("system 消息不给用户看", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "system", content: "你是助手" }),
          msg({ role: "user", content: "hi" }),
          msg({ role: "assistant", content: "hi" }),
        ],
      }),
    );
    expect(JSON.stringify(got)).not.toContain("你是助手");
  });

  it("failed 的一轮 status = error（不能显示成正常）", () => {
    const got = turnToChatMessages(
      turn({
        endReason: "failed",
        error: "LLM 超时",
        messages: [msg({ role: "user", content: "q" }), msg({ role: "assistant", content: "" })],
      }),
    );
    expect(got[1]).toMatchObject({ status: "error", error: "LLM 超时" });
  });

  it("⚠️ elapsedMs 没测到时**不传**（undefined ≠ 0）", () => {
    const got = turnToChatMessages(
      turn({
        elapsedMs: undefined,
        messages: [msg({ role: "user", content: "q" }), msg({ role: "assistant", content: "a" })],
      }),
    );
    expect("elapsedMs" in (got[1] as object)).toBe(false);
  });

  it("elapsedMs 有时原样透传", () => {
    const got = turnToChatMessages(
      turn({
        elapsedMs: 2340,
        messages: [msg({ role: "user", content: "q" }), msg({ role: "assistant", content: "a" })],
      }),
    );
    expect(got[1]).toMatchObject({ elapsedMs: 2340 });
  });

  it("空的 reasoning 不产生空 thinking part", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "q" }),
          msg({ role: "assistant", content: "a", reasoning: "" }),
        ],
      }),
    );
    const parts = (got[1] as Extract<(typeof got)[number], { kind: "assistant" }>).iters[0].parts;
    expect(parts.some((p) => p.kind === "thinking")).toBe(false);
  });

  it("一轮里没有 assistant 就不产出空 turn", () => {
    const got = turnToChatMessages(
      turn({ messages: [msg({ role: "user", content: "只问不答" })] }),
    );
    expect(got).toHaveLength(1);
    expect(got[0].kind).toBe("user");
  });
});

describe("⚠️ id 唯一性（真 bug：each_key_duplicate 把聊天区整个搞崩）", () => {
  it("历史的 assistant id 带 hist: 前缀（和实时的 turnId 分开）", () => {
    const got = turnToChatMessages(
      turn({
        messages: [msg({ role: "user", content: "q" }), msg({ role: "assistant", content: "a" })],
      }),
    );
    const a = got[1] as Extract<(typeof got)[number], { kind: "assistant" }>;
    expect(a.id).toBe("hist:t1#1");
  });

  it("⭐ 历史 + 实时并存时 id 不撞（重启后 turn_id 又从 1 开始）", () => {
    // 上次运行存下来的：t1#1
    const historical = turnToChatMessages(
      turn({
        id: "t1#1",
        messages: [msg({ role: "user", content: "上次的话" }), msg({ role: "assistant", content: "上次的答" })],
      }),
    );

    // 重启后本次运行：turn_id 又从 1 开始 ⇒ 实时事件也带来 t1#1
    const live: typeof historical = [
      { kind: "user", id: "u-1730000000000", text: "这次的话" },
      { kind: "assistant", id: "t1#1", iters: [], status: "streaming" },
    ];

    const all = [...historical, ...live];
    const ids = all.map((m) => m.id);
    expect(new Set(ids).size).toBe(ids.length);

    // 具体点：如果历史不加前缀，这里就是两个 "t1#1"
    expect(ids.filter((id) => id === "t1#1")).toHaveLength(1);
  });

  it("多轮之间 id 也不重复", () => {
    const got = turnsToChatMessages([
      turn({ id: "t1#1", messages: [msg({ role: "user", content: "a" }), msg({ role: "assistant", content: "x" })] }),
      turn({ id: "t1#2", messages: [msg({ role: "user", content: "b" }), msg({ role: "assistant", content: "y" })] }),
    ]);
    const ids = got.map((m) => m.id);
    expect(new Set(ids).size).toBe(ids.length);
  });
});

describe("turnsToChatMessages", () => {
  it("按输入顺序拼接（调用方负责排成时间正序）", () => {
    const got = turnsToChatMessages([
      turn({
        id: "t1#1",
        messages: [msg({ role: "user", content: "第一句" }), msg({ role: "assistant", content: "a1" })],
      }),
      turn({
        id: "t1#2",
        messages: [msg({ role: "user", content: "第二句" }), msg({ role: "assistant", content: "a2" })],
      }),
    ]);

    expect(got.map((m) => (m.kind === "user" ? m.text : m.id))).toEqual([
      "第一句",
      "hist:t1#1",
      "第二句",
      "hist:t1#2",
    ]);
  });
});
