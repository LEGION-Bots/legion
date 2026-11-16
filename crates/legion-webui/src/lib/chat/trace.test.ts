import { describe, expect, it } from "vitest";
import type { AssistantTurn, Iter, MessagePart } from "$lib/ipc/contract";
import {
  buildTrace,
  clamp,
  formatToolElapsed,
  lastSentence,
  murmurOf,
  toolSig,
} from "./trace";

// ══════════════════════════════════════════════════════════════
//  fixture 构造器（**手写的**，不含任何真实聊天记录）
// ══════════════════════════════════════════════════════════════

const think = (text: string): MessagePart => ({ kind: "thinking", text, status: "done" });
const text = (t: string): MessagePart => ({ kind: "text", text: t, status: "done" });
const tool = (
  name: string,
  args: string,
  status: "running" | "done" | "error" = "done",
  elapsedMs?: number,
): MessagePart => ({
  kind: "tool",
  callId: "c-" + name + "-" + args.length,
  name,
  args,
  status,
  ...(elapsedMs !== undefined ? { elapsedMs } : {}),
});

const iter = (index: number, parts: MessagePart[]): Iter => ({ index, parts });

const turn = (
  iters: Iter[],
  elapsedMs?: number,
  status: "streaming" | "done" | "error" = "done",
): AssistantTurn => ({
  kind: "assistant",
  id: "t1#100",
  iters,
  status,
  ...(elapsedMs !== undefined ? { elapsedMs } : {}),
});

/** 流式中的 turn（`report` 恒为 undefined —— 终态判据不适用于过程） */
const streamingTurn = (iters: Iter[]): AssistantTurn => turn(iters, undefined, "streaming");

// ══════════════════════════════════════════════════════════════
//  判据 ①：纯聊天轮次不出 trace
// ══════════════════════════════════════════════════════════════

describe("判据 ①：纯聊天轮次不出 trace", () => {
  it("只有一个 text、没有工具没有思维 ⇒ hasTrace = false", () => {
    const m = buildTrace(turn([iter(1, [text("今天怎么样？我挺好的。")])]));
    expect(m.hasTrace).toBe(false);
    expect(m.toolCount).toBe(0);
  });

  it("有工具调用 ⇒ hasTrace = true", () => {
    const m = buildTrace(turn([iter(1, [text("查一下："), tool("bash", '{"command":"ls"}')])]));
    expect(m.hasTrace).toBe(true);
    expect(m.toolCount).toBe(1);
  });

  it("只有思维链（没有工具）⇒ hasTrace = true（它不是空的）", () => {
    const m = buildTrace(turn([iter(1, [think("想想这个问题。只是想想。")])]));
    expect(m.hasTrace).toBe(true);
    expect(m.murmurs).toHaveLength(1);
  });
});

// ══════════════════════════════════════════════════════════════
//  汇报边界
// ══════════════════════════════════════════════════════════════

describe("汇报边界：最后一个 iter 的 text，且它没有工具", () => {
  it("典型形状：前面干活 + 最后纯 text ⇒ 最后那段是汇报", () => {
    const m = buildTrace(
      turn([
        iter(1, [text("先看一下："), tool("bash", '{"command":"ls"}')]),
        iter(2, [think("差不多了。"), text("都改好了。")]),
      ]),
    );
    expect(m.report).toBe("都改好了。");
  });

  it("⚠️ 最后一个 iter 有工具 ⇒ 没有汇报（任务没收尾）", () => {
    const m = buildTrace(
      turn([
        iter(1, [text("开始："), tool("bash", '{"command":"a"}')]),
        iter(2, [text("继续："), tool("bash", '{"command":"b"}')]),
      ]),
    );
    expect(m.report).toBeUndefined();
  });

  it("汇报那个 iter 的思维链不进窗（避免跟汇报内容重复）", () => {
    const m = buildTrace(
      turn([
        iter(1, [text("干活："), tool("bash", '{"command":"a"}')]),
        iter(2, [think("该怎么总结呢。写总结吧。"), text("总结：都好了。")]),
      ]),
    );
    expect(m.report).toBe("总结：都好了。");
    // 窗里只有 iter1 的 murmur，没有 iter2 的 thinking
    expect(m.murmurs).toEqual(["干活："]);
  });
});

// ══════════════════════════════════════════════════════════════
//  判据 ③：失败项始终可见（模型层：firstFailed 必须给出来）
// ══════════════════════════════════════════════════════════════

describe("判据 ③：失败项", () => {
  it("firstFailed 指向第一个 error 的工具", () => {
    const m = buildTrace(
      turn([
        iter(1, [
          text("跑测试："),
          tool("bash", '{"command":"cargo test"}', "done"),
          tool("bash", '{"command":"cargo fmt"}', "error", 3800),
        ]),
      ]),
    );
    expect(m.failedCount).toBe(1);
    expect(m.firstFailed?.args).toBe('{"command":"cargo fmt"}');
    expect(m.firstFailed?.status).toBe("error");
  });

  it("没有失败 ⇒ firstFailed 是 undefined", () => {
    const m = buildTrace(turn([iter(1, [text("好："), tool("bash", '{"command":"a"}')])]));
    expect(m.failedCount).toBe(0);
    expect(m.firstFailed).toBeUndefined();
  });
});

// ══════════════════════════════════════════════════════════════
//  murmur
// ══════════════════════════════════════════════════════════════

describe("murmur 取法：text 优先，thinking 末句兜底", () => {
  it("有 text ⇒ 用 text（agent 主动写给用户看的过渡语）", () => {
    const parts = [think("用户说要收工了。今天做了不少事。"), text("今天收工，我做一下收尾检查")];
    expect(murmurOf(parts)).toBe("今天收工，我做一下收尾检查");
  });

  it("没有 text ⇒ 用 thinking 的末句", () => {
    const parts = [think("先确认一下。然后跑基线。基线绿了再升级。")];
    expect(murmurOf(parts)).toBe("基线绿了再升级。");
  });

  it("两者都没有 ⇒ 空串（不编）", () => {
    expect(murmurOf([])).toBe("");
    expect(murmurOf([tool("bash", "{}")])).toBe("");
  });

  it("超长截断加省略号", () => {
    const long = "很".repeat(200);
    const got = murmurOf([text(long)], 20);
    expect(got).toHaveLength(20);
    expect(got.endsWith("…")).toBe(true);
  });
});

describe("切句：不能只按 `.` 切（会把 .rs / .md 切开）", () => {
  it("文件名里的点不是句末", () => {
    // 真实踩过：这样切出 "rs)" 这种残句
    const s = "看一下 crates/legion-core/src/db.rs 的实现";
    expect(lastSentence(s)).toBe("看一下 crates/legion-core/src/db.rs 的实现");
  });

  it("真正的句末才切", () => {
    expect(lastSentence("先这样。再那样。最后是这样。")).toBe("最后是这样。");
  });

  it("「点 + 空格」也算句末（英文reasoning）", () => {
    expect(lastSentence("Let me check. Now let me count.")).toBe("Now let me count.");
  });
});

// ══════════════════════════════════════════════════════════════
//  工具签名
// ══════════════════════════════════════════════════════════════

describe("工具签名：<key>=\"<value>\"", () => {
  it("bash 取 command", () => {
    expect(toolSig('{"command":"cargo test --workspace"}')).toBe('command="cargo test --workspace"');
  });

  it("read 取 path", () => {
    expect(toolSig('{"path":"src/lib.rs"}')).toBe('path="src/lib.rs"');
  });

  it("超长 value 截断", () => {
    const got = toolSig('{"command":"' + "x".repeat(100) + '"}', 20);
    expect(got.startsWith('command="')).toBe(true);
    expect(got.endsWith('…"')).toBe(true);
  });

  it("⚠️ 不是 JSON 时退回原串，不能返回空（宁可难看别丢信息）", () => {
    expect(toolSig("半截流的参数")).toBe("半截流的参数");
  });

  it("空 args ⇒ 空串", () => {
    expect(toolSig("")).toBe("");
  });

  it("多行命令压成单行", () => {
    expect(toolSig('{"command":"a\\nb\\nc"}')).toBe('command="a b c"');
  });
});

// ══════════════════════════════════════════════════════════════
//  耗时格式化
// ══════════════════════════════════════════════════════════════

describe("耗时格式化", () => {
  it("毫秒 / 秒 / 分", () => {
    expect(formatToolElapsed(120)).toBe("120ms");
    expect(formatToolElapsed(8200)).toBe("8.2s");
    expect(formatToolElapsed(728000)).toBe("12m 8s");
  });

  /*
   * ⚠️ **档位边界**——这是 #266 加秒表时才暴露出来的（原来只在结束时显示一次，
   * 撞上这几毫秒的概率极低；每秒刷一次之后，59.96s 那一帧的命中率就有 5%）。
   *
   * 判据：**数字不许停在不存在的档上**。
   * 下面每一条都对应一个真实会漏出来的坏值，不是构造的。
   */
  it("59.9s 还是秒档", () => {
    expect(formatToolElapsed(59900)).toBe("59.9s");
  });

  it("59.96s 不能显示成 60.0s（没有这一档）", () => {
    // 旧实现：s=59.96 < 60 ⇒ toFixed(1) ⇒ "60.0s"
    expect(formatToolElapsed(59960)).not.toBe("60.0s");
    expect(formatToolElapsed(59960)).toBe("1m 0s");
  });

  it("正好 60s 走分档", () => {
    expect(formatToolElapsed(60000)).toBe("1m 0s");
  });

  it("119.99s 不能显示成 1m 60s", () => {
    // 旧实现：m=1, rest=Math.round(59.99)=60 ⇒ "1m 60s"
    expect(formatToolElapsed(119990)).toBe("2m 0s");
  });

  it("整分钟不带多余小数", () => {
    expect(formatToolElapsed(720000)).toBe("12m 0s");
    expect(formatToolElapsed(3600000)).toBe("60m 0s");
  });
});

// ══════════════════════════════════════════════════════════════
//  真实形状（照 t1 的数据结构写的，不含真实内容）
// ══════════════════════════════════════════════════════════════

describe("真实形状回归", () => {
  it("7 段干活 + 1 段汇报（对齐 t1#314 的形状）", () => {
    const iters: Iter[] = [
      iter(1, [think("用户要收工了。"), text("做一下收尾检查："), tool("bash", '{"command":"git status"}', "done", 45)]),
      iter(2, [think("还有孤儿进程。"), tool("bash", '{"command":"ps aux"}', "done", 110)]),
      iter(3, [text("清掉了："), tool("bash", '{"command":"kill -9 123"}', "done", 5)]),
      iter(4, [think("写交接卡片。"), text("写卡片："), tool("write", '{"path":"bench/x.md"}', "done", 3)]),
      iter(5, [tool("bash", '{"command":"git status"}', "done", 40)]),
      iter(6, [think("都好了。该怎么写总结。"), text("收工。今天交付了 A、B、C。")]),
    ];
    const m = buildTrace(turn(iters, 124038));

    // 汇报是最后那段
    expect(m.report).toBe("收工。今天交付了 A、B、C。");
    // 窗里 4 组 murmur：
    //   iter1 text ✓ / iter2 thinking ✓ / iter3 text ✓ / iter4 text ✓
    //   iter5 **只有 tool 没有 murmur**（不编一句假的）⇒ 它的工具归上一组
    //   iter6 是汇报 iter ⇒ 整段不进窗
    expect(m.murmurs).toHaveLength(4);
    expect(m.murmurs[0]).toBe("做一下收尾检查：");
    // 工具数：1+1+1+1+1 = 5
    expect(m.toolCount).toBe(5);
    expect(m.failedCount).toBe(0);
    expect(m.elapsedMs).toBe(124038);
  });
});

// ══════════════════════════════════════════════════════════════
//  ⚠️⚠️ 回归：脏数据不该炸（2026-11-08 真机事故）
// ══════════════════════════════════════════════════════════════

/**
 * ## 事故现场
 *
 * `history.ts` 原来的判据 `!== undefined && !== ""` **漏了 null**，
 * 而真实数据里 `reasoning` 有 **21.4%（174/813）是 null**。
 *
 * 后果：造出 `text: null` 的 thinking part → `lastSentence(null)` →
 * `null.split()` 抛 TypeError → **整棵聊天树渲染挂掉**，
 * 页面显示「还没有消息」，但数据其实有 82 轮。
 *
 * 定位花了很久，因为**类型说 text 是 string**，没人会想到传 null。
 *
 * ⇒ 两道防线都要有：
 *   ① 治本：`history.ts` 用 `typeof === "string"` 挡掉
 *   ② 加固：`trace.ts` 的纯函数遇到脏数据返回空，不抛
 */
describe("⚠️ 脏数据防护：thinking.text 是 null 时不能炸", () => {
  it("lastSentence 收到 null ⇒ 空串，不抛", () => {
    expect(() => lastSentence(null as unknown as string)).not.toThrow();
    expect(lastSentence(null as unknown as string)).toBe("");
    expect(lastSentence(undefined as unknown as string)).toBe("");
  });

  it("clamp 收到 null ⇒ 空串，不抛", () => {
    expect(() => clamp(null as unknown as string, 10)).not.toThrow();
    expect(clamp(null as unknown as string, 10)).toBe("");
  });

  it("murmurOf 遇到 text 为 null 的 thinking ⇒ 空串，不抛", () => {
    const dirty = [{ kind: "thinking", text: null, status: "done" }] as unknown as MessagePart[];
    expect(() => murmurOf(dirty)).not.toThrow();
    expect(murmurOf(dirty)).toBe("");
  });

  it("buildTrace 整条链路遇到脏 thinking ⇒ 正常返回，不抛", () => {
    const dirtyTurn = turn([
      iter(1, [
        { kind: "thinking", text: null, status: "done" } as unknown as MessagePart,
        tool("bash", '{"command":"ls"}'),
      ]),
    ]);
    expect(() => buildTrace(dirtyTurn)).not.toThrow();
    const m = buildTrace(dirtyTurn);
    expect(m.toolCount).toBe(1);
    // 脏 thinking 不产生 murmur（不编一句假的）
    expect(m.murmurs).toHaveLength(0);
  });
});

// ══════════════════════════════════════════════════════════════
//  ⭐⭐ 流式：汇报内容必须跟着增长（2026-11-08 真机 bug）
// ══════════════════════════════════════════════════════════════

/**
 * ## 事故现场
 *
 * 组件里为了「冻结判定」，把 `report` **字符串**存进了 memo：
 *
 * ```text
 * t=0.5s   report = "晚"          → memo.text = "晚"
 * t=3s     report = "晚上好。PR #247 已经合了…"
 *          reportText 仍然返回 "晚"      ← 页面只显示「晚上」两个字
 * ```
 *
 * 用户切走 agent 再切回来（组件重建、memo 清零）才刷出来。
 *
 * ⇒ 冻结的必须是**判定**（`reportIterIndex`），内容要实时读。
 *
 * 这个测试守「buildTrace 在最后一个 iter 增长时，report 跟着长」。
 */
describe("⭐⭐ 流式：最后一个 iter 的 text 增长时，report 跟着长", () => {
  it("iter 的 text 从「晚」长到「晚上好。PR 已合」⇒ report 同步变长", () => {
    const head = iter(1, [text("干活："), tool("bash", '{"command":"ls"}')]);

    // t=0.5s：流式刚开始，只来两个字
    const early = buildTrace(turn([head, iter(2, [text("晚")])]));
    expect(early.report).toBe("晚");

    // t=3s：同一轮继续说
    const later = buildTrace(turn([head, iter(2, [text("晚上好。PR 已经合了")])]));
    expect(later.report).toBe("晚上好。PR 已经合了");

    // ⭐ 关键：判定没变（还是 iter 2 是汇报），内容变了
    expect(early.reportIterIndex).toBe(2);
    expect(later.reportIterIndex).toBe(2);
  });

  it("reportIterIndex 指向最后一个 iter（给组件冻结用）", () => {
    const m = buildTrace(
      turn([
        iter(1, [text("a："), tool("bash", '{"command":"x"}')]),
        iter(7, [text("b："), tool("bash", '{"command":"y"}')]),
        iter(9, [text("汇报内容")]),
      ]),
    );
    expect(m.reportIterIndex).toBe(9);
    expect(m.report).toBe("汇报内容");
  });

  it("没有汇报时 reportIterIndex 是 undefined（不是 0 —— 0 会被当 falsy 误判）", () => {
    const m = buildTrace(turn([iter(1, [text("干活："), tool("bash", '{"command":"x"}')])]));
    expect(m.report).toBeUndefined();
    expect(m.reportIterIndex).toBeUndefined();
  });
});

// ══════════════════════════════════════════════════════════════
//  ⭐⭐ 流式序列回归（2026-11-08 真机，第二次踩）
// ══════════════════════════════════════════════════════════════

/**
 * ## 事故现场
 *
 * 用户看到：干完活报告没出来，**只有第一行文字**，切走切回来才刷出来。
 *
 * 根因是「冻结判定」冻得太早 —— 流式第一个瞬间：
 *
 * ```text
 * t=0.5s  iter1 = [text("晚上好。")]        ← 只有文字，没有 tool
 *         ⇒ 「最后一个 iter 无 tool ⇒ 它是汇报」← 这个判定当时是"对"的
 * t=1s    iter1 = [text("晚上好。"), tool]  ← tool 来了，它其实是过渡语
 * t=30s   iter2 = [text("完整报告")]        ← 真正的汇报在这
 * ```
 *
 * 冻结之后 memo 永远停在 iter1 ⇒ 正文永远显示 "晚上好。"。
 *
 * ## 这个测试守什么
 *
 * `buildTrace` 必须**每个时刻都说真话**：
 *   - 那一刻最后是纯 text ⇒ 它是 report
 *   - tool 来了 ⇒ report 变回 undefined（那段字改成 murmur）
 *   - 新 iter 有报告 ⇒ report 变成新内容
 *
 * 组件**不要**再冻结它（冻结就会永远停在第一步）。
 */
describe("⭐⭐ 流式：过程里没有「汇报」这个概念", () => {
  it("流式中（status=streaming）⇒ report 恒为 undefined，哪怕最后是纯文字", () => {
    // 这就是那个 bug 的现场：iter1 只有 text、没有 tool
    const m = buildTrace(streamingTurn([iter(1, [text("晚上好。")])]));
    expect(m.report).toBeUndefined();     // ⭐ 不能说「这是汇报」
    expect(m.murmurs).toEqual(["晚上好。"]);  // ⭐ 它是过程里的 murmur
  });

  it("流式中 tool 来了 ⇒ 那段文字一直是 murmur，不进正文", () => {
    const m = buildTrace(
      streamingTurn([iter(1, [text("晚上好。"), tool("bash", '{"command":"ls"}')])]),
    );
    expect(m.report).toBeUndefined();
    expect(m.murmurs).toEqual(["晚上好。"]);
  });

  it("流式中已经有 iter2（报告在长）⇒ report 仍然是 undefined", () => {
    // ⚠️ 关键：不能因为「看起来像最终形态」就提前判成汇报
    const m = buildTrace(
      streamingTurn([
        iter(1, [text("干活："), tool("bash", '{"command":"ls"}')]),
        iter(2, [text("PR #247 已经合了，我核完了。")]),
      ]),
    );
    expect(m.report).toBeUndefined();
  });

  it("⭐ 轮次结束（status=done）⇒ 判定一次，真报告出来", () => {
    const m = buildTrace(
      turn([
        iter(1, [text("干活："), tool("bash", '{"command":"ls"}')]),
        iter(2, [text("PR #247 已经合了，我核完了。")]),
      ]),
    );
    expect(m.report).toBe("PR #247 已经合了，我核完了。");
    expect(m.reportIterIndex).toBe(2);
  });

  it("⭐ 完整时间线：同一个 iter 从流式到结束，report 从 undefined 变成内容", () => {
    const itersAt = (finalText: string) => [
      iter(1, [text("晚上好。"), tool("bash", '{"command":"ls"}')]),
      iter(2, [text(finalText)]),
    ];

    // t=0.5s 流式中 —— 不能有 report
    expect(buildTrace(streamingTurn(itersAt("晚"))).report).toBeUndefined();
    // t=3s 还在流
    expect(buildTrace(streamingTurn(itersAt("晚上好。PR 已合"))).report).toBeUndefined();
    // t=5s 轮次结束 —— 这时才判，且内容是全的
    expect(buildTrace(turn(itersAt("晚上好。PR 已合"))).report).toBe("晚上好。PR 已合");
  });

  it("error 也是终态 ⇒ 照样能判（失败轮该显示的就显示）", () => {
    const m = buildTrace(turn([iter(1, [text("失败的说明")])], undefined, "error"));
    expect(m.report).toBe("失败的说明");
  });
});



// ══════════════════════════════════════════════════════════════
//  #583：running 的 tool 行要能算出「跑了多久」
// ══════════════════════════════════════════════════════════════

/**
 * `buildTrace` 是**纯函数**，所以这里能精确断言「哪个字段被搬过来了」。
 *
 * 分界线（很重要）：
 *
 * | 层 | 干什么 |
 * |---|---|
 * | `chatStore.enrich()` | 调 `performance.now()`，**产生** `startedAt` |
 * | `reducer` | 把它从事件搬到 `ToolPart` |
 * | `buildTrace`（本文件） | 把它从 `ToolPart` 搬到 `TraceTool` |
 * | `ChatMessage` | 拿它渲染 `<ElapsedTicker>` |
 *
 * 任何一层断链，界面上就只剩「运行中…」而没有秒数 —— 这正是 #583 报的那个现象。
 */
describe("#583 tool 的 startedAt 透传到 TraceTool", () => {
  it("running 的工具带着 startedAt ⇒ 出现在 trace.events 里", () => {
    const part: MessagePart = {
      kind: "tool",
      callId: "c1",
      name: "bash",
      args: '{"command":"sleep 60"}',
      status: "running",
      startedAt: 12345,
    };

    const m = buildTrace(streamingTurn([iter(1, [part])]));
    const ev = m.events.find((e) => e.kind === "tool");

    expect(ev).toBeDefined();
    expect(ev?.kind === "tool" && ev.startedAt).toBe(12345);
    // running 时还没有真耗时 —— 这两格是「同一件事的两个阶段」
    expect(ev?.kind === "tool" && ev.elapsedMs).toBeUndefined();
  });

  it("⚠️ 没有 startedAt（历史 / 重连）⇒ 字段缺席，不编 0", () => {
    const part: MessagePart = {
      kind: "tool",
      callId: "c1",
      name: "bash",
      args: "{}",
      status: "running",
    };

    const m = buildTrace(streamingTurn([iter(1, [part])]));
    const ev = m.events.find((e) => e.kind === "tool");

    // 缺席 ⇒ ChatMessage 那边不渲染 ticker ⇒ 用户看到「运行中…」而不是
    // 一个巨大的假数字（performance.now() - 0 = 页面加载至今的毫秒数）。
    expect(ev !== undefined && "startedAt" in ev).toBe(false);
  });

  it("跑完之后 elapsedMs 是真值，界面切到终值", () => {
    const part: MessagePart = {
      kind: "tool",
      callId: "c1",
      name: "bash",
      args: "{}",
      status: "done",
      elapsedMs: 60000,
      startedAt: 1000,
    };

    const m = buildTrace(turn([iter(1, [part])]));
    const ev = m.events.find((e) => e.kind === "tool");

    expect(ev?.kind === "tool" && ev.elapsedMs).toBe(60000);
  });
});
