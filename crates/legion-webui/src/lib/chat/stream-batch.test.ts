import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockBus } from "$lib/ipc";
import type { AgentStreamEvent } from "$lib/ipc";
import { createChatStore } from "./chatStore.svelte";
import type { ChatMessage } from "./reducer";

/**
 * 流式增量的**渲染合帧**测试（2026-11-22）。
 *
 * ══════════════════════════════════════════════════════════════════
 * ⚠️⚠️ 为什么这个文件必须自己装一套 rAF
 * ══════════════════════════════════════════════════════════════════
 *
 * 实现里有一条降级：**没有 `requestAnimationFrame` 就同步提交**
 * （node 单测环境就是这种情况）。那是为了不破坏既有的
 * 「emit 完立刻断言」姿势 —— 但它有个副作用：
 *
 * > `chat/` 下那 296 条测试**全绿**，而合帧这条路**一行都没跑到**。
 *
 * 「全绿」在这里是**假绿灯**：它们走的是「跟改动前逐字节相同」的旧路径。
 *
 * ⇒ 要验合帧，必须自己把 `requestAnimationFrame` 装上，并**手动跑帧**。
 *   本文件只测「调度」，不测 reducer（那是 `reducer.test.ts` 的事）。
 *
 * ══════════════════════════════════════════════════════════════════
 * 每条测试守什么（负向验证见 `PR` 正文的对照表）
 * ══════════════════════════════════════════════════════════════════
 *
 * | 测试 | 守什么 | 注入什么错它会红 |
 * |---|---|---|
 * | 一批增量只提交一次 | **合帧本身** | `enqueueBulk` 直接 `applyNow` |
 * | `done` 先结算再应用 | **顺序纪律** | `route` 里 `flush()` 挪到 `applyNow` 之后 |
 * | 攒够上限当场提交 | **pending 有界** | 删掉 `MAX_PENDING` 那道闸 |
 * | 最小间隔没到就再等一帧 | **降频** | 删掉 `FLUSH_MIN_INTERVAL_MS` 判断 |
 * | 没有 rAF 时同步提交 | **降级路径** | 降级分支改成 `return` |
 * | 100 条一条不丢 | **合帧不改内容** | `flush` 里只保留最后一条 |
 * | 两个 agent 各归各的 | **owner 随事件走** | `pending` 只存 event 不存 owner |
 */

/* ── rAF 假体 ───────────────────────────────────────────────────── */

type FakeFrame = { id: number; cb: FrameRequestCallback; cancelled: boolean };

let frames: FakeFrame[] = [];
let nextFrameId = 1;
/** 受控时钟（`FLUSH_MIN_INTERVAL_MS` 的基准） */
let fakeNow = 1000;

function installFrames(): void {
  frames = [];
  nextFrameId = 1;
  vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
    const id = nextFrameId++;
    frames.push({ id, cb, cancelled: false });
    return id;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    const f = frames.find((x) => x.id === id);
    if (f) f.cancelled = true;
  });
}

/**
 * 跑**当前排队的**那一帧（不递归）。
 *
 * ⚠️ 不递归是有意的：`onFrame` 在「间隔不够」时会**再排一帧**，
 * 递归跑就会把「等多久」这件事糊掉 —— 而那正是要验的。
 */
function runFrame(now: number): void {
  fakeNow = now;
  const due = frames.filter((f) => !f.cancelled);
  frames = frames.filter((f) => f.cancelled);
  for (const f of due) f.cb(now);
}

/* ── 事件夹具（跟 `chatStore.test.ts` 同形） ──────────────────── */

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

const done = (agentId: string, turnId: string): AgentStreamEvent => ({
  agentId,
  type: "done",
  turnId,
});

function texts(msgs: ChatMessage[]): string {
  return msgs
    .filter((m) => m.kind === "assistant")
    .flatMap((m) => (m.kind === "assistant" ? m.iters : []))
    .flatMap((it) => it.parts)
    .filter((p) => p.kind === "text")
    .map((p) => (p.kind === "text" ? p.text : ""))
    .join("");
}

/** 还有没有 part 处在 streaming（用来判「done 之后还有东西在流」= 顺序错了） */
function anyStreaming(msgs: ChatMessage[]): boolean {
  return msgs.some(
    (m) =>
      m.kind === "assistant" &&
      m.iters.some((it) => it.parts.some((p) => p.status === "streaming")),
  );
}

/** 一个已经开了 turn、准备接增量的会话 */
function openTurn(agentId: string, turnId: string): void {
  mockBus.emit("agent:stream", turnStart(agentId, turnId));
  mockBus.emit("agent:stream", iterStart(agentId, turnId));
}

describe("chatStore 流式合帧", () => {
  let chat: ReturnType<typeof createChatStore>;

  beforeEach(async () => {
    mockBus.clear();
    installFrames();
    vi.spyOn(performance, "now").mockImplementation(() => fakeNow);
    chat = createChatStore();
    await chat.connect();
    chat.setAgent("t1");
  });

  afterEach(() => {
    chat.disconnect();
    mockBus.clear();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    frames = [];
  });

  it("一批增量只提交一次：跑帧之前看不见，跑一帧一次到位", () => {
    openTurn("t1", "t1#1");

    for (const ch of ["a", "b", "c", "d", "e"]) {
      mockBus.emit("agent:stream", delta("t1", "t1#1", ch));
    }

    // ⭐ 核心判据：**五条都还挂在队列里**，一次都没提交
    expect(texts(chat.messages)).toBe("");

    runFrame(1100);

    // ⭐ 一帧之内全部到位 —— 这就是「N 条 → 1 次渲染」
    expect(texts(chat.messages)).toBe("abcde");
  });

  it("done 到达时先结算增量：正文不丢，且 done 之后不存在还在流的 part", () => {
    openTurn("t1", "t1#1");
    for (const ch of ["a", "b", "c"]) {
      mockBus.emit("agent:stream", delta("t1", "t1#1", ch));
    }
    mockBus.emit("agent:stream", done("t1", "t1#1"));

    /*
     * ⚠️ 这里**故意不跑帧**：`done` 是结构事件，它自己必须先 `flush()`。
     * 如果顺序反了（先应用 done 再 flush），那批增量会追到**已经 done 的 turn** 上
     * ⇒ `appendDelta` 找不到 streaming part ⇒ 新建一个 streaming part
     * ⇒ 界面「说完了字还在冒」。两个断言各抓一半：
     */
    expect(texts(chat.messages)).toBe("abc");
    expect(anyStreaming(chat.messages)).toBe(false);
  });

  it(`攒够上限就当场提交（隐藏时 rAF 不跑，pending 不会无限涨）`, () => {
    openTurn("t1", "t1#1");

    // 一帧都不跑 —— 模拟窗口最小化（实测 rAF 一次都不派发）
    for (let i = 0; i < 70; i++) {
      mockBus.emit("agent:stream", delta("t1", "t1#1", "x"));
    }

    // 上限 64：到那一刻就该落了，剩下的 6 条继续挂着
    const t = texts(chat.messages);
    expect(t.length).toBeGreaterThanOrEqual(64);
    expect(t.length).toBeLessThan(70);
  });

  it("最小间隔没到就再等一帧，不会把合帧降级成 60 次/秒", () => {
    openTurn("t1", "t1#1");

    mockBus.emit("agent:stream", delta("t1", "t1#1", "a"));
    runFrame(1100); // 首帧：距 lastFlushAt(0) 早就够了 ⇒ 提交
    expect(texts(chat.messages)).toBe("a");

    mockBus.emit("agent:stream", delta("t1", "t1#1", "b"));
    runFrame(1120); // 只过了 20ms < 60ms ⇒ **不提交**
    expect(texts(chat.messages)).toBe("a");

    runFrame(1200); // 过了 100ms ⇒ 提交
    expect(texts(chat.messages)).toBe("ab");
  });

  it("100 条增量 + done：一条不丢，最终内容逐字节等于拼接", () => {
    openTurn("t1", "t1#1");
    const expected: string[] = [];
    for (let i = 0; i < 100; i++) {
      const chunk = `第${i}段`;
      expected.push(chunk);
      mockBus.emit("agent:stream", delta("t1", "t1#1", chunk));
    }
    mockBus.emit("agent:stream", done("t1", "t1#1"));

    expect(texts(chat.messages)).toBe(expected.join(""));
  });

  it("两个 agent 的增量同时挂着：一次提交，各归各的", () => {
    chat.setAgent("t2");
    chat.setAgent("t1"); // 当前看 t1，但 t2 的条目已建好

    openTurn("t2", "t2#1");
    openTurn("t1", "t1#1");
    mockBus.emit("agent:stream", delta("t1", "t1#1", "我是t1"));
    mockBus.emit("agent:stream", delta("t2", "t2#1", "我是t2"));

    expect(texts(chat.messages)).toBe(""); // 还挂着

    runFrame(1100);

    expect(texts(chat.messages)).toBe("我是t1");

    chat.setAgent("t2");
    expect(texts(chat.messages)).toBe("我是t2");
  });
});

describe("chatStore 流式合帧 · 没有 rAF 的降级路径", () => {
  let chat: ReturnType<typeof createChatStore>;

  beforeEach(async () => {
    mockBus.clear();
    // ⚠️ 刻意**不**装 rAF —— 这就是 node 单测 / 老环境的形态
    delete (globalThis as { requestAnimationFrame?: unknown }).requestAnimationFrame;
    chat = createChatStore();
    await chat.connect();
    chat.setAgent("t1");
  });

  afterEach(() => {
    chat.disconnect();
    mockBus.clear();
  });

  it("没有 rAF ⇒ 同步提交，emit 完立刻可见（既有测试的姿势靠这条成立）", () => {
    openTurn("t1", "t1#1");
    mockBus.emit("agent:stream", delta("t1", "t1#1", "立刻"));

    // 没有跑任何帧
    expect(texts(chat.messages)).toBe("立刻");
  });
});
