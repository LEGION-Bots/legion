/**
 * `lib/processes/model.ts` 的单测（issue #571）。
 *
 * ## 每条都在守一个**会真的坑到人**的行为
 *
 * 不是凑覆盖率 —— 下面每个 `describe` 开头都写了「不这么写会怎样」。
 */

import { describe, expect, it } from "vitest";
import {
  groupRows,
  hasExpandableOutput,
  isCompactFloatBar,
  mergeTaskRows,
  outputAgeMs,
  processActivitySignal,
  statusKey,
  takeLastLines,
  watchdogId,
  watchdogTagFromId,
  type LiveProcess,
  type ProcessRow,
  type WatchdogRow,
} from "./model";
import type { ChatMessage, MessagePart } from "$lib/ipc";

function row(over: Partial<ProcessRow> = {}): ProcessRow {
  return {
    id: "proc_00000001",
    agent: "adai",
    kind: "bash",
    name: "npm run dev",
    title: null,
    command: "npm run dev",
    cwd: "/tmp",
    pid: 1234,
    startedAt: "2026-11-16T02:00:00Z",
    endedAt: null,
    status: { state: "running" },
    lastOutputAt: null,
    ...over,
  };
}

describe("takeLastLines", () => {
  /**
   * ⚠️ 这一组是**最容易写错的地方**。
   *
   * 命令输出几乎总是以 `\n` 结尾。直接 `split("\n").slice(-3)` 会得到
   * `["b", "c", ""]` —— 第三个是**假的空行**，界面上看起来像
   * 「最后一行是空的」，而实际上是完整的。
   */
  it("末尾的换行不产生一个假空行", () => {
    expect(takeLastLines("a\nb\nc\n", 3)).toEqual({ text: "a\nb\nc", shown: 3 });
  });

  it("不足 n 行就全给，shown 说实话", () => {
    // ⚠️ `shown` 必须是真的给了几行 —— 界面要用它说「最后 2 行 · 共 2 行」，
    //    永远说 3 行就是谎报。
    expect(takeLastLines("a\nb\n", 3)).toEqual({ text: "a\nb", shown: 2 });
    expect(takeLastLines("only\n", 3)).toEqual({ text: "only", shown: 1 });
  });

  it("超过 n 行只留末尾", () => {
    expect(takeLastLines("1\n2\n3\n4\n5\n", 2)).toEqual({ text: "4\n5", shown: 2 });
  });

  it("空串 / 全是换行 ⇒ 0 行", () => {
    expect(takeLastLines("", 3)).toEqual({ text: "", shown: 0 });
    expect(takeLastLines("\n\n\n", 3)).toEqual({ text: "", shown: 0 });
  });

  it("n <= 0 不炸", () => {
    expect(takeLastLines("a\nb", 0)).toEqual({ text: "", shown: 0 });
  });

  it("中间的空行**要留着**（它是真的一行）", () => {
    // ⚠️ 只剥**末尾**的空行。中间的空白行是输出的一部分（比如 cargo 的分段）。
    expect(takeLastLines("a\n\nb\n", 3)).toEqual({ text: "a\n\nb", shown: 3 });
  });
});

describe("outputAgeMs", () => {
  /**
   * ⚠️⚠️ 这个函数的重点不是「算对不对」，是**两种 `null` 不能混**。
   *
   * - 参数是 `null` ⇒ **从没输出过** ⇒ 界面说「还没出过输出」
   * - 算出来是数字 ⇒ 确实输出过 ⇒ 界面说「最后输出 N 前」
   *
   * 合并成「很久以前」的话，一个**刚起 2 秒、还没吐字**的命令
   * 会看起来像个僵了一小时的僵尸进程。
   */
  it("null 就是 null（不是 0，不是 Infinity）", () => {
    expect(outputAgeMs(null, Date.now())).toBeNull();
  });

  it("算得出毫秒差", () => {
    const now = Date.parse("2026-11-16T02:00:10Z");
    expect(outputAgeMs("2026-11-16T02:00:07Z", now)).toBe(3000);
  });

  it("⚠️ 墙上时钟被调回去时**不返回负数**", () => {
    // 用户改时区 / NTP 校正 ⇒ 时间戳在未来。界面显示「-3 秒前」比不显示更糟。
    const now = Date.parse("2026-11-16T02:00:00Z");
    expect(outputAgeMs("2026-11-16T02:00:07Z", now)).toBe(0);
  });

  it("时间戳解析不了 ⇒ null（宁可不说，也不编一个数）", () => {
    expect(outputAgeMs("not-a-date", Date.now())).toBeNull();
  });
});

describe("statusKey", () => {
  /**
   * ⚠️ 只有两个 key，因为 `list_live` **只返回活着的**。
   *
   * 而且**没有「疑似卡住」** —— 那是推测不是状态
   * （`processes/types.rs`：「用一个绿点同时表示『还在正常干活』和
   * 『没卡死』，那个绿点就在说谎」）。
   */
  it("starting → 启动中", () => {
    expect(statusKey({ state: "starting" })).toBe("statusStarting");
  });

  it("running → 运行中", () => {
    expect(statusKey({ state: "running" })).toBe("statusRunning");
  });

  it("终态也归到运行中（防御性：正常不会到这里）", () => {
    // list_live 滤掉了终态，所以这个分支理论上是死路。
    // 真漏进来时给一个中性词，而不是崩掉或显示空白。
    expect(statusKey({ state: "killed" })).toBe("statusRunning");
    expect(statusKey({ state: "exited", code: 0 })).toBe("statusRunning");
  });
});

describe("hasExpandableOutput", () => {
  /**
   * ⚠️ 判据是「**输出过没有**」，因为 `queue` 的规则是：
   * 「A todo without a description stays a `Trace.Line`」。
   *
   * 点开一个空的东西比不能点更糟 —— 用户会以为「点坏了」。
   */
  it("从没输出过 ⇒ 不给箭头", () => {
    expect(hasExpandableOutput(row({ lastOutputAt: null }))).toBe(false);
  });

  it("输出过 ⇒ 可展开", () => {
    expect(hasExpandableOutput(row({ lastOutputAt: "2026-11-16T02:00:00Z" }))).toBe(
      true,
    );
  });

  it("⚠️ 跟 status 无关 —— 启动中的也可能已经吐字了", () => {
    expect(
      hasExpandableOutput(
        row({ status: { state: "starting" }, lastOutputAt: "2026-11-16T02:00:00Z" }),
      ),
    ).toBe(true);
  });
});

describe("isCompactFloatBar", () => {
  /**
   * ⚠️ 阈值卡在 300 而不是 380 —— 有实测依据。
   *
   * 375px（`MIN_CHAT`，产品支持的最窄聊天区）的内容宽是 345，
   * 那里**明明放得下**三个元素。阈值写 380 会让最窄的正常宽度退化，
   * 那是「看着窄」而不是「真放不下」。
   */
  it("极窄才退化（< 300）", () => {
    expect(isCompactFloatBar(166)).toBe(true);
    expect(isCompactFloatBar(299)).toBe(true);
  });

  it("375px 聊天区（内容宽 345）**不**退化", () => {
    expect(isCompactFloatBar(345)).toBe(false);
  });

  it("窄但还能用（300）就开始完整显示", () => {
    expect(isCompactFloatBar(300)).toBe(false);
    expect(isCompactFloatBar(684)).toBe(false);
  });
});

/**
 * 聊天流 → 「该不该刷进程表」的信号（issue #636）。
 *
 * ## 不这么写会怎样
 *
 * 面板关着时 5 秒才轮询一次，agent 起了后台任务后胶囊最坏要等 5 秒才出现。
 * 补刷本身简单，**难的是别补过头** —— 一旦照着 `messages` 引用刷，
 * 流式回复时每来一个字就刷一次 `listProcesses`。
 *
 * 下面第三条测试就是守这个的。
 */
describe("processActivitySignal", () => {
  /** 造一轮 assistant（只填这个用例关心的字段）。 */
  function turn(parts: MessagePart[]): ChatMessage {
    return { kind: "assistant", id: "t1", iters: [{ index: 1, parts }], status: "done" };
  }

  function user(text: string): ChatMessage {
    return { kind: "user", id: "u1", text };
  }

  const tool = (callId: string): MessagePart => ({
    kind: "tool",
    callId,
    name: "bash",
    args: "{}",
    status: "done",
  });

  const say = (s: string, status: "streaming" | "done" = "done"): MessagePart => ({
    kind: "text",
    text: s,
    status,
  });

  it("空聊天 ⇒ 0", () => {
    expect(processActivitySignal([])).toBe(0);
  });

  it("用户消息也算一条（结束通知可能就排在它后面）", () => {
    expect(processActivitySignal([user("hi")])).toBe(1);
  });

  it("⭐⭐ 流式增长**不**改信号 —— 否则每来一个字就刷一次", () => {
    const short = processActivitySignal([turn([say("你")])]);
    const longer = processActivitySignal([turn([say("你好，这是很长一段回复")])]);
    expect(longer).toBe(short);
  });

  it("从 streaming 变 done 也不改信号（只换了 status）", () => {
    const streaming = processActivitySignal([turn([say("好的", "streaming")])]);
    const done = processActivitySignal([turn([say("好的", "done")])]);
    expect(done).toBe(streaming);
  });

  it("新增一个工具调用 ⇒ +1（对应「刚起了后台任务」）", () => {
    const before = processActivitySignal([turn([say("起个 dev server")])]);
    const after = processActivitySignal([
      turn([say("起个 dev server"), tool("c1")]),
    ]);
    expect(after).toBe(before + 1);
  });

  it("新增一条消息 ⇒ +1（对应「任务结束通知插回对话」）", () => {
    const before = processActivitySignal([turn([tool("c1")])]);
    const after = processActivitySignal([turn([tool("c1")]), user("【后台命令结束】…")]);
    expect(after).toBe(before + 1);
  });

  it("多个 iter 里的工具调用都算上", () => {
    const msg: ChatMessage = {
      kind: "assistant",
      id: "t2",
      status: "done",
      iters: [
        { index: 1, parts: [tool("c1")] },
        { index: 2, parts: [tool("c2")] },
      ],
    };
    // 1 条消息 + 2 个工具
    expect(processActivitySignal([msg])).toBe(3);
  });
});

// ─────────────────────────────────────────────────────────────
// 看门狗合流（issue #221）
// ─────────────────────────────────────────────────────────────

function wd(tag: string): WatchdogRow {
  return { tag, command: `check ${tag}`, intervalSecs: 30, runningForSecs: 42, agent: "t2" };
}

function live(id: string): LiveProcess {
  return { row: row({ id }), elapsedSecs: 12 };
}

describe("watchdogId / watchdogTagFromId", () => {
  it("⭐ 加 wdg: 前缀，跟 proc_ id 分到两个空间", () => {
    expect(watchdogId("盯 CI")).toBe("wdg:盯 CI");
    expect(watchdogId("盯 CI")).not.toBe("盯 CI");
  });

  it("取回 tag（只有 wdg: 前缀才行）", () => {
    expect(watchdogTagFromId("wdg:盯 CI")).toBe("盯 CI");
    expect(watchdogTagFromId("proc_00000001")).toBeNull();
    expect(watchdogTagFromId("盯 CI")).toBeNull(); // 没前缀 ⇒ 不当看门狗
  });

  it("⚠️ tag 即使长得像 proc_ id，也不会被误认成 bash", () => {
    const id = watchdogId("proc_00000001");
    expect(id).toBe("wdg:proc_00000001");
    expect(watchdogTagFromId(id)).toBe("proc_00000001");
  });
});

describe("mergeTaskRows", () => {
  it("两路合流：命令在前、看门狗在后", () => {
    const rows = mergeTaskRows([live("proc_a"), live("proc_b")], [wd("w1"), wd("w2")]);
    expect(rows.map((r) => r.id)).toEqual([
      "proc_a",
      "proc_b",
      "wdg:w1",
      "wdg:w2",
    ]);
  });

  it("看门狗行只带 watchdog 字段，不造 pid/cwd", () => {
    const rows = mergeTaskRows([], [wd("w1")]);
    expect(rows[0]).toEqual({
      kind: "watchdog",
      id: "wdg:w1",
      watchdog: wd("w1"),
    });
  });

  it("两路各为空也能合流", () => {
    expect(mergeTaskRows([], [])).toEqual([]);
  });
});

describe("groupRows", () => {
  it("按 kind 分两组，组内保序", () => {
    const rows = mergeTaskRows([live("proc_a"), live("proc_b")], [wd("w1"), wd("w2")]);
    const g = groupRows(rows);
    expect(g.bash.map((r) => r.id)).toEqual(["proc_a", "proc_b"]);
    expect(g.watchdog.map((r) => r.id)).toEqual(["wdg:w1", "wdg:w2"]);
  });

  it("只有一类时另一组为空（组件据此不显示空组）", () => {
    expect(groupRows(mergeTaskRows([], [wd("w1")])).bash).toEqual([]);
    expect(groupRows(mergeTaskRows([live("proc_a")], [])).watchdog).toEqual([]);
  });

  it("⚠️ 不丢行：两组合起来 = 合流行数", () => {
    const rows = mergeTaskRows([live("a"), live("b"), live("c")], [wd("w1")]);
    const g = groupRows(rows);
    expect(g.bash.length + g.watchdog.length).toBe(rows.length);
  });
});
