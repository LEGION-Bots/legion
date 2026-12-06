import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { mockBus } from "$lib/ipc";
import type { AgentStreamEvent } from "$lib/ipc";
import { createChatStore } from "./chatStore.svelte";
import type { ChatMessage } from "./reducer";

/**
 * `chatStore` 的**归属路由**测试（issue #156）。
 *
 * ⚠️ 这些测试全都走**真事件入口**（`mockBus.emit` → `ipc.listen` → `route()`），
 * 不走 `feed()` —— `feed()` 是给夹具/回放用的（它自动补当前 agent，
 * 正是「猜归属」那件事）。**要验「会不会串台」，必须走真入口。**
 */

const delta = (agentId: string | undefined, turnId: string, text: string): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "delta",
  turnId,
  iter: 1,
  text,
});

const turnStart = (agentId: string | undefined, turnId: string): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "turnStart",
  turnId,
});

const iterStart = (agentId: string | undefined, turnId: string): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "iterStart",
  turnId,
  iter: 1,
});

const done = (agentId: string | undefined, turnId: string): AgentStreamEvent => ({
  ...(agentId === undefined ? {} : { agentId }),
  type: "done",
  turnId,
});

/** 当前 agent 的纯文本（拼所有 text part） */
function texts(msgs: ChatMessage[]): string {
  return msgs
    .filter((m) => m.kind === "assistant")
    .flatMap((m) => (m.kind === "assistant" ? m.iters : []))
    .flatMap((it) => it.parts)
    .filter((p) => p.kind === "text")
    .map((p) => (p.kind === "text" ? p.text : ""))
    .join("");
}

describe("chatStore 归属路由（#156）", () => {
  let chat: ReturnType<typeof createChatStore>;

  beforeEach(async () => {
    mockBus.clear();
    chat = createChatStore();
    await chat.connect();
  });

  afterEach(() => {
    chat.disconnect();
    mockBus.clear();
  });

  it("切走再切回：半截消息还在，而且继续长", () => {
    chat.setAgent("t1");
    mockBus.emit("agent:stream", turnStart("t1", "t1#1"));
    mockBus.emit("agent:stream", iterStart("t1", "t1#1"));
    mockBus.emit("agent:stream", delta("t1", "t1#1", "你"));

    // 切走 —— 关键：**什么都不做**，那份 state 留在 byAgent 里
    chat.setAgent("t2");
    expect(chat.messages).toHaveLength(0);

    // 切走期间 t1 继续吐（事件是全局订阅的，照收）
    mockBus.emit("agent:stream", delta("t1", "t1#1", "好"));

    // 切回来
    chat.setAgent("t1");
    expect(texts(chat.messages)).toBe("你好");
  });

  it("切走期间跑完 → 切回来是完整的那轮（status=done）", () => {
    chat.setAgent("t1");
    mockBus.emit("agent:stream", turnStart("t1", "t1#1"));
    mockBus.emit("agent:stream", iterStart("t1", "t1#1"));
    mockBus.emit("agent:stream", delta("t1", "t1#1", "前半"));

    chat.setAgent("t2");
    mockBus.emit("agent:stream", delta("t1", "t1#1", "后半"));
    mockBus.emit("agent:stream", done("t1", "t1#1"));

    chat.setAgent("t1");
    expect(texts(chat.messages)).toBe("前半后半");
    const first = chat.messages[0];
    expect(first.kind).toBe("assistant");
    expect(first.kind === "assistant" && first.status).toBe("done");
  });

  /**
   * ⭐ issue #156 的验收判据 2：**切 3 次之后，最终内容 == 没切过的对照组**。
   *
   * ⚠️ 为什么单切一次不够：一次切换只验「存了没丢」，验不出
   * 「每次切走都往里写一份 / 每次切回都重放一遍」这类**累积型**错误。
   * 那种错会表现为「切多了字变多」——单次切换全绿。
   */
  it("⭐ 切 3 次，最终内容跟没切过完全一致（一字不丢、不重复）", async () => {
    // 对照组：不切（⚠️ 必须**单独连一次再断开** —— 两个 store 订阅同一个
    // mockBus，不先断开会互相收到对方剧本里的事件，对照组就不是对照组了）
    const control = createChatStore();
    await control.connect();
    control.setAgent("ctl");
    mockBus.emit("agent:stream", turnStart("ctl", "ctl#1"));
    mockBus.emit("agent:stream", iterStart("ctl", "ctl#1"));
    for (const t of ["一", "二", "三"]) mockBus.emit("agent:stream", delta("ctl", "ctl#1", t));
    mockBus.emit("agent:stream", done("ctl", "ctl#1"));
    const expected = texts(control.messages);
    control.disconnect();

    // 实验组：同一个剧本，中间切 3 次
    chat.setAgent("t1");
    mockBus.emit("agent:stream", turnStart("t1", "t1#1"));
    mockBus.emit("agent:stream", iterStart("t1", "t1#1"));
    for (const [i, t] of ["一", "二", "三"].entries()) {
      chat.setAgent(i % 2 === 0 ? "t2" : "t3");
      mockBus.emit("agent:stream", delta("t1", "t1#1", t));
    }
    chat.setAgent("t2");
    mockBus.emit("agent:stream", done("t1", "t1#1"));
    chat.setAgent("t1");

    expect(expected).toBe("一二三");
    expect(texts(chat.messages)).toBe(expected);
    // ⚠️ 顺便钉住「不重复」：assistant 只有一条
    expect(chat.messages.filter((m) => m.kind === "assistant")).toHaveLength(1);
  });

  it("⭐ 串台防护：看 t2 时收到 t1 的 turnStart，t2 一条都不能多", () => {
    chat.setAgent("t2");
    // t1 在后台开始新一轮 —— turnStart 在 reducer 里是**无条件 append**
    mockBus.emit("agent:stream", turnStart("t1", "t1#9"));
    mockBus.emit("agent:stream", iterStart("t1", "t1#9"));

    expect(chat.messages).toHaveLength(0);
  });

  it("⭐ 串台防护：看 t2 时收到 t1 的 delta，t2 不受影响", () => {
    chat.setAgent("t2");
    mockBus.emit("agent:stream", turnStart("t2", "t2#1"));
    mockBus.emit("agent:stream", iterStart("t2", "t2#1"));
    mockBus.emit("agent:stream", delta("t2", "t2#1", "我是 t2"));

    mockBus.emit("agent:stream", delta("t1", "t1#9", "我是 t1"));

    expect(texts(chat.messages)).toBe("我是 t2");
  });

  it("⚠️ 事件缺 agentId ⇒ 丢弃，绝不塞给当前 agent", () => {
    chat.setAgent("t1");
    mockBus.emit("agent:stream", turnStart("t1", "t1#1"));
    mockBus.emit("agent:stream", iterStart("t1", "t1#1"));

    // 契约破了：没有归属
    mockBus.emit("agent:stream", turnStart(undefined, "t1#2"));
    mockBus.emit("agent:stream", iterStart(undefined, "t1#2"));
    mockBus.emit("agent:stream", delta(undefined, "t1#2", "幽灵"));

    // 只该有第一条 turnStart 造成的空 assistant，没有「幽灵」那一条
    expect(chat.messages).toHaveLength(1);
    expect(texts(chat.messages)).toBe("");
  });

  it("⭐ 没打开过的 agent 也收骨架：切过去看得到正在跑的那轮（#1373）", () => {
    chat.setAgent("t1");
    // ghost 从没 setAgent 过 —— 模拟被传呼唤醒、用户在别的会话
    mockBus.emit("agent:stream", turnStart("ghost", "ghost#1"));
    mockBus.emit("agent:stream", iterStart("ghost", "ghost#1"));
    mockBus.emit("agent:stream", delta("ghost", "ghost#1", "偷偷长"));

    chat.setAgent("ghost");
    // 跟用户发消息一样：一条 assistant 骨架 + 正在吐的正文
    expect(chat.messages).toHaveLength(1);
    expect(chat.messages[0].kind).toBe("assistant");
    expect(texts(chat.messages)).toBe("偷偷长");
    // 关键：hydrated=true ⇒ hasLiveStream 为真 ⇒ 浮条出「停止生成」且能中断
    expect(chat.hasLiveStream("ghost")).toBe(true);
  });

  it("⭐ 后台轮跑完落库：hydrated=true ⇒ 切过去走 loadFresh 不留实时残影", () => {
    chat.setAgent("t1");
    mockBus.emit("agent:stream", turnStart("ghost", "ghost#1"));
    mockBus.emit("agent:stream", iterStart("ghost", "ghost#1"));
    mockBus.emit("agent:stream", delta("ghost", "ghost#1", "后台吐完"));
    mockBus.emit("agent:stream", done("ghost", "ghost#1"));

    chat.setAgent("ghost");
    // 跑完了 ⇒ hasLiveStream 假 ⇒ App.loadMessages 会 isReset=true → loadFresh
    expect(chat.hasLiveStream("ghost")).toBe(false);
    expect(chat.isHydrated("ghost")).toBe(true);
    // loadFresh 整体替换：库里的完整轮进来，实时那条不残留（只一条、id 是 hist:）
    chat.loadFresh(
      "ghost",
      [
        {
          kind: "assistant",
          id: "hist:ghost#1#m0",
          iters: [
            {
              index: 1,
              parts: [{ kind: "text", text: "后台吐完", status: "done" }],
            },
          ],
          status: "done",
        },
      ],
      { hasOlder: false },
    );
    expect(chat.messages).toHaveLength(1);
    expect(chat.messages[0].id).toBe("hist:ghost#1#m0");
  });

  it("isHydrated：首次 false，load 之后 true（空对话也算对齐）", () => {
    chat.setAgent("t1");
    expect(chat.isHydrated("t1")).toBe(false);

    chat.load("t1", [], { hasOlder: false });

    expect(chat.isHydrated("t1")).toBe(true);
    expect(chat.messages).toHaveLength(0);
  });

  it("load 保留「库里还没有的」实时半截（首次打开正在跑的 agent）", () => {
    chat.setAgent("t1");
    mockBus.emit("agent:stream", turnStart("t1", "t1#2"));
    mockBus.emit("agent:stream", iterStart("t1", "t1#2"));
    mockBus.emit("agent:stream", delta("t1", "t1#2", "正在吐"));

    // 库里只有更老的一轮（id 是 hist: 前缀，跟实时 id 天然不撞）
    const fromDb: ChatMessage[] = [
      { kind: "user", id: "hist:t1#1#m0", text: "老问题" },
      {
        kind: "assistant",
        id: "hist:t1#1#m1",
        iters: [{ index: 1, parts: [{ kind: "text", text: "老回答", status: "done" }] }],
        status: "done",
      },
    ];
    chat.load("t1", fromDb, { hasOlder: false });

    expect(chat.messages.map((m) => m.id)).toEqual([
      "hist:t1#1#m0",
      "hist:t1#1#m1",
      "t1#2",
    ]);
    expect(texts(chat.messages)).toBe("老回答正在吐");
  });

  /**
   * ⚠️⚠️ **`load` 的目标是显式参数，不是「当前 agent」**。
   *
   * 场景：`loadMessages("t1")` 发出 IPC（几百毫秒）→ 用户切到 t2 →
   * IPC 回来。这时如果按「当前 agent」写，**t1 的历史会写进 t2**。
   *
   * 这个 bug 是 CDP 实测撞出来的（不是想出来的）：切回 adai 看到的是
   * 3 条历史 + 半截消失，因为启动时那次 load 落到了别的 agent 头上。
   */
  it("⭐ load 写给指定的 agent，不受「当前在看谁」影响", () => {
    chat.setAgent("t2");
    chat.setAgent("t1");
    // 假设这时 loadMessages("t2") 的结果才回来 —— 目标仍是 t2
    chat.load("t2", [{ kind: "user", id: "hist:t2#1#m0", text: "t2 的历史" }], {
      hasOlder: false,
    });

    // 当前看 t1，t1 一条都不该多
    expect(chat.messages).toHaveLength(0);
    expect(chat.isHydrated("t2")).toBe(true);
    expect(chat.isHydrated("t1")).toBe(false);

    chat.setAgent("t2");
    expect(chat.messages).toHaveLength(1);
  });

  it("分页游标按 agent 各一份（切回不会拿别人的游标）", () => {
    chat.setAgent("t1");
    chat.load("t1", [], { oldestCursor: 100, hasOlder: true });
    chat.setAgent("t2");
    chat.load("t2", [], { oldestCursor: 999, hasOlder: true });

    expect(chat.oldestCursor).toBe(999);
    chat.setAgent("t1");
    expect(chat.oldestCursor).toBe(100);
  });

  it("prepend 空数组也更新「到头了」（否则切回来按钮又出现）", () => {
    chat.setAgent("t1");
    chat.load("t1", [], { oldestCursor: 5, hasOlder: true });
    expect(chat.hasOlder).toBe(true);

    chat.prepend("t1", [], { hasOlder: false });

    expect(chat.hasOlder).toBe(false);
    expect(chat.oldestCursor).toBeUndefined();
  });

  /**
   * #786：实时那一轮的 `at` 是**前端**补的（`enrich()`，#674 起）。
   *
   * 为什么非要钉住：Rust 侧的 `TurnStart` **从来不带** `at`
   * （`legion-core/src/domain/agent.rs` 只有 `turn_id`），所以这条路径上
   * 时间戳的唯一来源就是 store 里那行 `new Date().toISOString()`。
   * 而在本测试之前，**没有任何测试**断言过它存在 ⇒ 那行删掉，全绿。
   *
   * ⚠️ 与 `reducer.test.ts:940`「turnStart 没有 at ⇒ 两边都不写」不冲突：
   * 那条验的是**纯函数不许凭空摆时间**（reducer 收到的确实没 at）；
   * 这条验的是**进 reducer 之前 store 已经把 at 补上了**。两层各管一段，
   * 少了这条，第二条就成了「实时就该没 at」的书面授权。
   */
  it("⭐ 实时 turnStart 不带 at ⇒ store 补墙钟（#674 的兜底，别当死代码删）", () => {
    chat.setAgent("t1");
    const before = Date.now();
    // helper 造的 turnStart 只有 type / turnId —— 跟 Rust 侧形状一致
    mockBus.emit("agent:stream", turnStart("t1", "t1#1"));
    const after = Date.now();

    const turn = chat.messages.find((m) => m.kind === "assistant");
    if (turn?.kind !== "assistant") throw new Error("turnStart 之后没有 assistant 消息");

    expect(turn.at, "#674 的墙钟兜底被删了 —— 实时消息会没有时间戳").toBeTruthy();

    const t = Date.parse(turn.at!);
    expect(Number.isNaN(t)).toBe(false);
    // 关键：不是库里的老时间、不是编的 —— 必须落在本轮墙钟区间里
    expect(t, "at 早于 emit 之前 ⇒ 不是「刚刚」").toBeGreaterThanOrEqual(before);
    expect(t, "at 晚于 emit 之后 ⇒ 不是「刚刚」").toBeLessThanOrEqual(after);
  });
});
