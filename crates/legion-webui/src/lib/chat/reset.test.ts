
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { mockBus } from "$lib/ipc";
import type { AgentStreamEvent } from "$lib/ipc";
import { createChatStore } from "./chatStore.svelte";
import type { ChatMessage } from "./reducer";

/**
 * ⭐⭐ **切 agent = 重置**（煊 2026-11-08 定，修正 #156 的做法）
 *
 * # 语义（用户原话）
 *
 * > 我打开 legion 切到 t1，聊天展示 30 条。我滚历史消息加载了 120 条，
 * > 那么聊天里就有 150 条。我切到 t2，然后切回 t1 ——
 * > 应该只显示 30 条，**不把之前 load 的 120 条也加载进来**。
 *
 * # 但有一条铁律不能破：#156 的「半截」
 *
 * 切走期间 `agent:stream` 还在往那份 state 里喂（全局订阅，不分当前会话），
 * 而库里**没有半截** —— 落盘要等一轮结束才完整。
 * ⇒ 有半截时重新拉库 = **把正在吐的那段抹掉**。
 *
 * # 所以判据是「有没有半截」，不是「hydrated 了没」
 *
 * | 场景 | 做什么 |
 * |---|---|
 * | 有半截在流 | 保住内存那份（**不重置**） |
 * | 没有半截 | 重置成首屏那批（轮数见 `App.svelte` 的 `INITIAL_TURNS`） |
 *
 * ⚠️ 用一个明面的状态判断（`status === "streaming"`），
 *    不用「猜」——`AssistantTurn.status` 就是这么定义的。
 */
const turnStart = (agentId: string, turnId: string): AgentStreamEvent => ({
  agentId,
  type: "turnStart",
  turnId,
});

const iterStart = (agentId: string, turnId: string): AgentStreamEvent => ({
  agentId,
  type: "iterStart",
  turnId,
  iter: 1,
});

const delta = (agentId: string, turnId: string, text: string): AgentStreamEvent => ({
  agentId,
  type: "delta",
  turnId,
  iter: 1,
  text,
});

/** 当前 agent 的纯文本（拼所有 text part）—— 用来验「半截没丢」 */
function texts(msgs: ChatMessage[]): string {
  return msgs
    .filter((m) => m.kind === "assistant")
    .flatMap((m) => (m.kind === "assistant" ? m.iters : []))
    .flatMap((it) => it.parts)
    .filter((p) => p.kind === "text")
    .map((p) => (p.kind === "text" ? p.text : ""))
    .join("");
}

describe("chatStore 切换重置（#248 之后）", () => {
  let chat: ReturnType<typeof createChatStore>;

  beforeEach(async () => {
    mockBus.clear();
    chat = createChatStore();
    await chat.connect();
  });

  afterEach(() => {
    chat.disconnect();
  });

  const user = (id: string): ChatMessage => ({ kind: "user", id, text: id });

  const assistant = (id: string, status: "streaming" | "done"): ChatMessage => ({
    kind: "assistant",
    id,
    iters: [],
    status,
  });

  it("loadFresh 是**整体替换**，不保留内存里的历史", () => {
    chat.setAgent("t1");
    // 先装 150 条（模拟「滚了 120 条历史」）
    chat.load("t1", Array.from({ length: 150 }, (_, i) => user(`h${i}`)), {
      oldestCursor: 1,
      hasOlder: true,
    });
    expect(chat.messages).toHaveLength(150);

    // 切走再切回来 ⇒ 重置成 30 条
    chat.setAgent("t2");
    chat.setAgent("t1");
    chat.loadFresh("t1", Array.from({ length: 30 }, (_, i) => user(`n${i}`)), {
      oldestCursor: 500,
      hasOlder: true,
    });

    expect(chat.messages).toHaveLength(30);
    // ⚠️ 关键：那 120 条历史**真的没了**，不是被合并进来
    expect(chat.messages.some((m) => m.id === "h0")).toBe(false);
  });

  it("对照：`load` 是合并且**保留**历史（首次打开用的就是它）", () => {
    chat.setAgent("t1");
    chat.load("t1", Array.from({ length: 150 }, (_, i) => user(`h${i}`)), {
      oldestCursor: 1,
      hasOlder: true,
    });
    chat.load("t1", [user("h0"), user("new")], { oldestCursor: 900, hasOlder: true });

    // 合并语义：老的还在，新的加进来，重复的不重复加
    expect(chat.messages).toHaveLength(151);
  });

  it("有半截在流 ⇒ hasLiveStream 为真（调用方据此不重置）", () => {
    chat.setAgent("t1");
    chat.load("t1", [user("u1"), assistant("a1", "streaming")], {
      hasOlder: false,
    });

    expect(chat.hasLiveStream("t1")).toBe(true);
  });

  it("已经跑完（done）⇒ hasLiveStream 为假（可以安全重置）", () => {
    chat.setAgent("t1");
    chat.load("t1", [user("u1"), assistant("a1", "done")], { hasOlder: false });

    expect(chat.hasLiveStream("t1")).toBe(false);
  });

  it("空对话 ⇒ hasLiveStream 为假（不算「有半截」）", () => {
    chat.setAgent("t1");
    chat.load("t1", [], { hasOlder: false });

    expect(chat.hasLiveStream("t1")).toBe(false);
  });

  it("hasLiveStream 只看**指定 agent**，不串台", () => {
    chat.setAgent("t1");
    chat.load("t1", [assistant("a1", "streaming")], { hasOlder: false });
    chat.setAgent("t2");
    chat.load("t2", [assistant("a2", "done")], { hasOlder: false });

    expect(chat.hasLiveStream("t1")).toBe(true);
    expect(chat.hasLiveStream("t2")).toBe(false);
  });

  it("⚠️ 真事件流：切走期间仍在流的 agent，切回来必须保住半截", () => {
    chat.setAgent("t1");
    chat.load("t1", [user("u1")], { hasOlder: false });

    // t1 开始流式，然后用户切到 t2
    mockBus.emit("agent:stream", turnStart("t1", "turn-1"));
    mockBus.emit("agent:stream", iterStart("t1", "turn-1"));
    mockBus.emit("agent:stream", delta("t1", "turn-1", "正在"));
    chat.setAgent("t2");

    // 切走期间继续吐（全局订阅，不该被当前会话过滤掉）
    mockBus.emit("agent:stream", delta("t1", "turn-1", "干活"));

    // 切回 t1 —— 因为有半截，调用方会跳过重置
    chat.setAgent("t1");
    expect(chat.hasLiveStream("t1")).toBe(true);

    // ⚠️ 内容在切走期间**没丢**（这才是 #156 要保的东西）
    expect(texts(chat.messages)).toContain("正在干活");
  });
});
