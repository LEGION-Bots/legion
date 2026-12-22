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
      id: "hist:t1#1#m0",
      text: "你好",
      at: "2026-10-27T12:00:00Z",
    });
    expect(got[1]).toMatchObject({
      kind: "assistant",
      id: "hist:t1#1#m1",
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

  it("⭐ usage 原样透传到 AssistantTurn（刷新后还在）；没采到就不传", () => {
    const usage = {
      inputTokens: 15000,
      outputTokens: 2400,
      cachedTokens: 9300,
      calls: 2,
      totalUsd: 0.0142,
    };
    const got = turnToChatMessages(
      turn({
        usage,
        messages: [msg({ role: "user", content: "q" }), msg({ role: "assistant", content: "a" })],
      }),
    );
    expect(got[1]).toMatchObject({ usage });

    const none = turnToChatMessages(
      turn({ messages: [msg({ role: "user", content: "q" }), msg({ role: "assistant", content: "a" })] }),
    );
    expect("usage" in (none[1] as object)).toBe(false);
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
    expect(a.id).toBe("hist:t1#1#m1");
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
      "hist:t1#1#m1",
      "第二句",
      "hist:t1#2#m1",
    ]);
  });
});

/**
 * ⭐ **turn 级的 `endReason` 要传到 iter 上**（2026-10-31 修，真机反馈）。
 *
 * # 这个文件守什么
 *
 * 同一份事实从**两条路径**进来，层级不一致：
 *
 * | 路径 | `endReason` 在哪 |
 * |---|---|
 * | 实时流 | `iterDone` 事件 ⇒ **iter 级** |
 * | 存储 | `chat_turn.end_reason` ⇒ **turn 级** |
 *
 * ⇒ 从库里加载的轮次，`it.endReason` 永远 `undefined`。
 * 任何按 iter 判断的逻辑（thinking 块该不该展开）**在历史消息上永不生效** ——
 * 而用户看到的绝大多数轮次都是历史消息。
 *
 * ⭐ 可复用判据：**同一份事实从两条路径进来时，要检查层级是否一致。**
 * 「实时能看见、刷新就没了」几乎都是这个原因。
 */
describe("turn 级 endReason 下传到 iter", () => {
  it("⭐ aborted 的 turn：最后一个 iter 带上 endReason", () => {
    const got = turnToChatMessages(
      turn({
        endReason: "aborted",
        messages: [
          msg({ role: "user", content: "帮我查个东西" }),
          // 只有思维链、没有正文 —— 就是真机上「一直展开」的那种
          msg({ role: "assistant", content: "", reasoning: "我在想……" }),
        ],
      }),
    );

    const assistant = got.find((m) => m.kind === "assistant");
    expect(assistant).toBeTruthy();
    if (assistant?.kind !== "assistant") throw new Error("类型收窄");
    expect(assistant.iters).toHaveLength(1);
    expect(assistant.iters[assistant.iters.length - 1].endReason).toBe("aborted");
  });

  /** 多个 iter 时，落**最后**一个 —— 中断就是「停在这里」。 */
  it("多个 iter：只落到最后一个", () => {
    const got = turnToChatMessages(
      turn({
        endReason: "aborted",
        messages: [
          msg({ role: "user", content: "跑两步" }),
          msg({ role: "assistant", content: "第一步" }),
          msg({ role: "assistant", content: "", reasoning: "第二步想一半被打断" }),
        ],
      }),
    );

    const assistant = got.find((m) => m.kind === "assistant");
    if (assistant?.kind !== "assistant") throw new Error("类型收窄");
    expect(assistant.iters).toHaveLength(2);
    expect(assistant.iters[0].endReason).toBeUndefined();
    expect(assistant.iters[1].endReason).toBe("aborted");
  });

  /**
   * ⚠️ 正常结束（`endReason` 缺席）**不许编一个值**。
   *
   * `undefined` 在契约里的语义是「正常收尾，不显示任何提示」——
   * 兜底成别的值会让每条普通消息都挂上一个假的异常标记。
   */
  it("正常结束：不填（别编值）", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "你好" }),
          msg({ role: "assistant", content: "你好呀" }),
        ],
      }),
    );

    const assistant = got.find((m) => m.kind === "assistant");
    if (assistant?.kind !== "assistant") throw new Error("类型收窄");
    expect(assistant.iters[0].endReason).toBeUndefined();
  });

  /** 没有 assistant 消息（只有 user）时不该崩。 */
  it("没有 assistant 消息也不崩", () => {
    const got = turnToChatMessages(
      turn({ endReason: "aborted", messages: [msg({ role: "user", content: "只发了消息" })] }),
    );
    expect(got).toHaveLength(1);
    expect(got[0].kind).toBe("user");
  });
});

/**
 * ⭐⭐ **多 iter 的消息，abort 要能"扩散"到整条消息**（2026-10-31 第二次真机反馈）。
 *
 * # 这个文件守什么
 *
 * `endReason` 只落在**最后一个** iter 上（存储里不知道是第几个断的）。
 * 但组件判断「该不该折叠」用的是**消息级**的 `isAborted`：
 *
 * ```ts
 * message.iters.some(it => it.endReason === "aborted")
 * ```
 *
 * ⇒ 这条测试验的就是「用这个判据，从多 iter 的 aborted turn 里能不能拿到 true」。
 *
 * ⚠️ 真机上的 bug 长相：一条 3 个 iter 的被中断消息里，
 * **第一个思考块展开（还巨长）、后两个折叠** —— 像"修了一半"。
 * 根因就是逐 iter 判，而前两个 iter 的 `endReason` 是 `undefined`。
 */
describe("多 iter 的 abort 判定", () => {
  it("⭐ 3 个 iter 被 abort：消息级判据能拿到 true", () => {
    const got = turnToChatMessages(
      turn({
        endReason: "aborted",
        messages: [
          msg({ role: "user", content: "改个东西" }),
          msg({ role: "assistant", content: "", reasoning: "第一步" }),
          msg({ role: "assistant", content: "", reasoning: "第二步" }),
          msg({ role: "assistant", content: "", reasoning: "第三步被打断" }),
        ],
      }),
    );

    const assistant = got.find((m) => m.kind === "assistant");
    if (assistant?.kind !== "assistant") throw new Error("类型收窄");

    // 逐 iter 看：只有最后一个是 aborted（前面两个是 undefined）
    expect(assistant.iters.map((i) => i.endReason)).toEqual([
      undefined,
      undefined,
      "aborted",
    ]);

    // 消息级判据（组件里用的就是这个）：能拿到 true
    const isAborted = assistant.iters.some((i) => i.endReason === "aborted");
    expect(isAborted, "← 多 iter 时必须能扩散到整条消息").toBe(true);
  });

  /** 对照：没被 abort 的多 iter 消息，消息级判据必须是 false。 */
  it("3 个 iter 正常结束：消息级判据是 false", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "跑三步" }),
          msg({ role: "assistant", content: "", reasoning: "一" }),
          msg({ role: "assistant", content: "", reasoning: "二" }),
          msg({ role: "assistant", content: "做完了" }),
        ],
      }),
    );

    const assistant = got.find((m) => m.kind === "assistant");
    if (assistant?.kind !== "assistant") throw new Error("类型收窄");

    expect(assistant.iters.some((i) => i.endReason === "aborted")).toBe(false);
  });


  it("⭐⭐⭐ 插嘴：一个 turn 里多段 assistant，id 必须各不相同（2026-11-01 真机炸的）", () => {
    // 真实数据（库里的 t1#1793491516069#2）：一轮 10 个 sleep 的测试里插了 3 次嘴
    const got = turnToChatMessages(
      turn({
        id: "t1#1793491516069#2",
        messages: [
          msg({ role: "user", content: "跑 10 个 sleep" }),        // 0
          msg({ role: "assistant", content: "第 1 个" }),            // 1  ← 段1 起点
          msg({ role: "tool", content: "{}", toolCallId: "c1" }),    // 2
          msg({ role: "assistant", content: "第 3 个" }),            // 3
          msg({ role: "user", content: "nih奥" }),                   // 4  ← 插嘴
          msg({ role: "assistant", content: "看到了。" }),            // 5  ← 段2 起点
          msg({ role: "tool", content: "{}", toolCallId: "c2" }),    // 6
          msg({ role: "user", content: "哈哈" }),                    // 7  ← 插嘴
          msg({ role: "assistant", content: "第 6 个" }),             // 8  ← 段3 起点
          msg({ role: "user", content: "停下吧" }),                   // 9  ← 插嘴
          msg({ role: "assistant", content: "停。" }),                // 10 ← 段4 起点
        ],
      }),
    );

    const ids = got.map((m) => m.id);
    // ① 这是真 bug 的判据：Svelte 的 keyed each 见重复 key 直接抛错，
    //    整块不渲染 —— 不是「显示得难看」，是**消息全没了**。
    expect(new Set(ids).size).toBe(ids.length);

    // ② 结构：4 条 user + 4 段 assistant 交替
    expect(got.map((m) => m.kind)).toEqual([
      "user", "assistant", "user", "assistant", "user", "assistant", "user", "assistant",
    ]);

    // ③ id 认得出「从哪条消息开始的一段」（下标即语义，不是随手编的序号）
    expect(ids).toEqual([
      "hist:t1#1793491516069#2#m0",
      "hist:t1#1793491516069#2#m1", // 段1
      "hist:t1#1793491516069#2#m4",
      "hist:t1#1793491516069#2#m5", // 段2（插嘴之后）
      "hist:t1#1793491516069#2#m7",
      "hist:t1#1793491516069#2#m8", // 段3
      "hist:t1#1793491516069#2#m9",
      "hist:t1#1793491516069#2#m10", // 段4
    ]);
  });

  it("插嘴的 user 消息文本要正确（不能串到别的段里去）", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "开始" }),
          msg({ role: "assistant", content: "A1" }),
          msg({ role: "user", content: "插一句" }),
          msg({ role: "assistant", content: "A2" }),
        ],
      }),
    );
    expect(got.filter((m) => m.kind === "user").map((m) => (m as any).text)).toEqual([
      "开始",
      "插一句",
    ]);
    // 两段 assistant 各装自己的 iter，不能混
    const asst = got.filter((m) => m.kind === "assistant") as any[];
    expect(asst).toHaveLength(2);
    expect(asst[0].iters[0].parts[0].text).toBe("A1");
    expect(asst[1].iters[0].parts[0].text).toBe("A2");
  });

  it("⭐ 同一份数据算两次，id 完全一样（稳定，不依赖遍历状态）", () => {
    const build = () =>
      turn({
        messages: [
          msg({ role: "user", content: "q" }),
          msg({ role: "assistant", content: "a1" }),
          msg({ role: "user", content: "插" }),
          msg({ role: "assistant", content: "a2" }),
        ],
      });
    const a = turnToChatMessages(build()).map((m) => m.id);
    const b = turnToChatMessages(build()).map((m) => m.id);
    expect(a).toEqual(b);
  });


  describe("⭐ 引擎注入的消息不该冒充用户（ides-core#18）", () => {
    it("origin=injected 的 user 消息不生成气泡", () => {
      const got = turnToChatMessages(
        turn({
          messages: [
            msg({ role: "user", content: "跑一下", origin: "user" }),
            msg({ role: "assistant", content: "好" }),
            // 用户按了停止 ⇒ 引擎插的告知（协议上 role 仍是 user）
            msg({
              role: "user",
              content: "[IMPORTANT] 用户打断了你。工具可能只做了一半…",
              origin: "injected",
            }),
          ],
        }),
      );

      const users = got.filter((m) => m.kind === "user");
      expect(users).toHaveLength(1);
      expect((users[0] as any).text).toBe("跑一下");
      // 那条 [IMPORTANT] 一个字都不该出现在界面上
      expect(got.some((m) => (m as any).text?.includes("[IMPORTANT]"))).toBe(false);
    });

    it("注入消息**不切段**（它不是对话分界）", () => {
      const got = turnToChatMessages(
        turn({
          messages: [
            msg({ role: "user", content: "问", origin: "user" }),
            msg({ role: "assistant", content: "A1" }),
            msg({ role: "user", content: "[IMPORTANT] 打断", origin: "injected" }),
            msg({ role: "assistant", content: "A2" }),
          ],
        }),
      );
      // 注入消息前后的 assistant 应该拼在同一段（同一轮叙述）
      const asst = got.filter((m) => m.kind === "assistant") as any[];
      expect(asst).toHaveLength(1);
      expect(asst[0].iters).toHaveLength(2);
    });

    it("⭐ 真插嘴（origin=user）照常切段 —— 别把功能误伤掉", () => {
      const got = turnToChatMessages(
        turn({
          messages: [
            msg({ role: "user", content: "跑 10 个 sleep", origin: "user" }),
            msg({ role: "assistant", content: "第 1 个" }),
            msg({ role: "user", content: "嘻嘻", origin: "user" }),
            msg({ role: "assistant", content: "看到了" }),
          ],
        }),
      );
      expect(got.map((m) => m.kind)).toEqual([
        "user", "assistant", "user", "assistant",
      ]);
    });

    it("⚠️ 老数据没 origin（undefined）⇒ 按用户消息显示，不倒退", () => {
      // 默认当成 injected 会让**所有历史用户消息消失** —— 灾难。
      // 老数据里绝大多数 user 消息就是真用户消息。
      const got = turnToChatMessages(
        turn({
          messages: [
            msg({ role: "user", content: "老的消息" }), // 没有 origin 字段
            msg({ role: "assistant", content: "好" }),
          ],
        }),
      );
      const users = got.filter((m) => m.kind === "user");
      expect(users).toHaveLength(1);
      expect((users[0] as any).text).toBe("老的消息");
    });

    it("⭐ 反例：同样文本，origin 不同结果不同（判据是来源不是文本）", () => {
      const build = (origin: "user" | "injected" | undefined) =>
        turnToChatMessages(
          turn({
            messages: [
              msg({ role: "user", content: "[IMPORTANT] 同样的话", origin }),
              msg({ role: "assistant", content: "好" }),
            ],
          }),
        ).filter((m) => m.kind === "user").length;

      expect(build("user")).toBe(1);       // 人真打的 ⇒ 显示
      expect(build("injected")).toBe(0);   // 引擎插的 ⇒ 不显示
      expect(build(undefined)).toBe(1);    // 不知道 ⇒ 按现状显示
    });
  });
});

/**
 * ⭐ **`lastFinish` 走的是「turn 级进、turn 级出」，不重演 `endReason` 那次坑。**
 *
 * # 为什么单独一组
 *
 * `endReason` 的坑（见上一组）：同一份事实两条路径**层级不一致**
 * ⇒ 实时有、刷新没。
 *
 * `lastFinish` 刻意设计成**两条路径同层级**：
 *
 * | 路径 | `lastFinish` 在哪 |
 * |---|---|
 * | 实时流 | `done` 事件 ⇒ **turn 级** |
 * | 存储 | `chat_turn.last_finish` ⇒ **turn 级** |
 *
 * ⇒ 不需要「下传」补丁，直接带过去。
 *
 * ## ⚠️ 这条测试是必要的，不是凑数
 *
 * 如果 `history.ts` 漏了带 `lastFinish`，**其余测试全绿** ——
 * 实时路径正常、reducer 正常、类型也通过（字段可选）。
 * 症状只有真机上看得见：**刷新一下，「被截断」提示就没了**。
 *
 * 那正是这个功能存在的理由（用户以为答完了），丢了就等于没做。
 * ⇒ 判据：**可选字段的「没带」不报错，必须专门测它「带了」。**
 */
describe("lastFinish 从存储带到渲染形状", () => {
  it("⭐ 存了 length ⇒ 读回来还在（刷新不丢）", () => {
    const got = turnToChatMessages(
      turn({
        lastFinish: "length",
        messages: [
          msg({ role: "user", content: "把文件重写一遍" }),
          msg({ role: "assistant", content: "好的，我先把整个文件写出来：" }),
        ],
      }),
    );
    const a = got.find((m) => m.kind === "assistant");
    expect(a).toBeDefined();
    // turn 级 —— 跟实时流 `done.lastFinish` 落在同一层
    expect((a as any).lastFinish).toBe("length");
  });

  it("content_filter 同理（两档都要能出来，不能只测一档）", () => {
    const got = turnToChatMessages(
      turn({
        lastFinish: "content_filter",
        messages: [
          msg({ role: "user", content: "说点什么" }),
          msg({ role: "assistant", content: "..." }),
        ],
      }),
    );
    expect((got.find((m) => m.kind === "assistant") as any).lastFinish).toBe(
      "content_filter",
    );
  });

  it("正常结束 ⇒ 字段缺席（不是 null、不编一个值）", () => {
    const got = turnToChatMessages(
      turn({
        messages: [
          msg({ role: "user", content: "你好" }),
          msg({ role: "assistant", content: "你好" }),
        ],
      }),
    );
    const a = got.find((m) => m.kind === "assistant") as any;
    // ⚠️ `undefined` 而不是 `null`：前端契约用 `lastFinish?: kind`，
    //    「缺席」和「明确为 null」在 TS 里是两种形状。
    expect(a.lastFinish).toBeUndefined();
  });

  it("⭐ 跟 endReason **同时**存在时两个都保留（不是二选一）", () => {
    // 真实场景：模型被 length 截断 → tool_calls 半截 → 循环继续 → 撞满迭代
    const got = turnToChatMessages(
      turn({
        endReason: "max_iterations",
        lastFinish: "length",
        messages: [
          msg({ role: "user", content: "重写" }),
          msg({ role: "assistant", content: "写了一半" }),
        ],
      }),
    );
    const a = got.find((m) => m.kind === "assistant") as any;
    expect(a.lastFinish).toBe("length");
    // ⚠️ 存储里 endReason 是 turn 级，会下传到最后一个 iter（旧补丁）；
    //    这里只断言 lastFinish 没把 endReason 顶掉。
    expect(a.iters[a.iters.length - 1].endReason).toBe("max_iterations");
  });
});
