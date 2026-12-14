import { describe, expect, it } from "vitest";
import type { AssistantTurn, Iter, MessagePart } from "$lib/chat/reducer";
import type {
  LiveProcess,
  ProcessKind,
  ProcessStatus,
  WatchdogRow,
} from "$lib/processes/model";
import {
  BACKGROUND_KINDS,
  endedWith,
  forSidebar,
  hasActiveWatchdog,
  hasLiveBackground,
  isBusy,
  isRingBusy,
  livePhaseOf,
  withPosition,
} from "./phase";

/**
 * 判据测试 —— 每条对应 `phase.ts` 里的一个分支或一个**已经被咬过**的边界。
 *
 * ⚠️ 这些断言刻意写「输入 → 输出」而不是「调用没崩」：
 * 状态机的错法是**静默的**（显示错的表情没人报错），只有断言才抓得住。
 */

function turn(status: AssistantTurn["status"], iters: Iter[] = []): AssistantTurn {
  return { kind: "assistant", id: "t1", status, iters };
}

function iter(index: number, parts: MessagePart[]): Iter {
  return { index, parts };
}

const text = (status: "streaming" | "done"): MessagePart => ({
  kind: "text",
  text: "x",
  status,
});
const thinking = (status: "streaming" | "done"): MessagePart => ({
  kind: "thinking",
  text: "x",
  status,
});
const tool = (status: "running" | "done" | "error", callId = `c-${status}`): MessagePart => ({
  kind: "tool",
  callId,
  name: "read_file",
  args: "{}",
  status,
});

describe("livePhaseOf：没有 turn", () => {
  it("null ⇒ idle（历史消息、从没跑过）", () => {
    expect(livePhaseOf(null)).toBe("idle");
  });

  it("undefined ⇒ idle（还没加载出来，不该演戏）", () => {
    expect(livePhaseOf(undefined)).toBe("idle");
  });
});

describe("livePhaseOf：⚠️ 结束了的 turn 一律 idle（成功失败都是）", () => {
  it("status=error ⇒ idle —— 失败是**事件**不是持续状态", () => {
    // ⚠️ 这条是本设计最要命的一处：
    //    失败的 turn 会**永远留在 messages 里**。要是这里返回 blocked，
    //    打开一个「最后一轮失败过」的会话，那个 agent 会几十年后还在闪感叹号。
    expect(livePhaseOf(turn("error", [iter(1, [tool("running")])]))).toBe("idle");
  });

  it("status=done ⇒ idle —— 不然历史里最后一轮会一直庆祝", () => {
    expect(livePhaseOf(turn("done", [iter(1, [text("done")])]))).toBe("idle");
  });

  it("空 iters 的 error 也是 idle（别让「刚开始就挂」永久报警）", () => {
    expect(livePhaseOf(turn("error"))).toBe("idle");
  });
});

describe("endedWith：结没结束、成没成", () => {
  it("没有 turn ⇒ null（不知道，别编成 ok）", () => {
    expect(endedWith(null)).toBeNull();
    expect(endedWith(undefined)).toBeNull();
  });

  it("还在跑 ⇒ null（没结束就是没结束）", () => {
    expect(endedWith(turn("streaming", [iter(1, [text("streaming")])]))).toBeNull();
  });

  it("正常结束 ⇒ ok", () => {
    expect(endedWith(turn("done", [iter(1, [text("done")])]))).toBe("ok");
  });

  it("失败结束 ⇒ failed", () => {
    expect(endedWith(turn("error", [iter(1, [text("done")])]))).toBe("failed");
  });

  it("⚠️ 只看 turn.status，不看工具成败 —— 工具挂了但这一轮活下来了 ⇒ ok", () => {
    // 「工具失败不演 blocked」这条判据的另一面：
    // 一轮里工具全挂、但模型最后正常收尾了，这一轮就是成功的
    expect(endedWith(turn("done", [iter(1, [tool("error")])]))).toBe("ok");
  });
});

describe("livePhaseOf：刚开始", () => {
  it("streaming 但一个 iter 都没有 ⇒ thinking（还没吐字）", () => {
    expect(livePhaseOf(turn("streaming"))).toBe("thinking");
  });

  it("iter 起了但 parts 空 ⇒ thinking", () => {
    expect(livePhaseOf(turn("streaming", [iter(1, [])]))).toBe("thinking");
  });
});

describe("livePhaseOf：在想 vs 在干活", () => {
  it("尾巴是 streaming 的 thinking ⇒ thinking", () => {
    expect(livePhaseOf(turn("streaming", [iter(1, [thinking("streaming")])]))).toBe("thinking");
  });

  it("尾巴是 streaming 的 text ⇒ working（在吐字＝在干活）", () => {
    expect(livePhaseOf(turn("streaming", [iter(1, [text("streaming")])]))).toBe("working");
  });

  it("尾巴是 running 的 tool ⇒ working", () => {
    expect(livePhaseOf(turn("streaming", [iter(1, [tool("running")])]))).toBe("working");
  });

  it("thinking 完了还没出正文 ⇒ thinking（在等模型下一句）", () => {
    expect(livePhaseOf(turn("streaming", [iter(1, [thinking("done")])]))).toBe("thinking");
  });

  it("text 说完了但轮次没完 ⇒ thinking（等下一次迭代）", () => {
    expect(livePhaseOf(turn("streaming", [iter(1, [text("done")])]))).toBe("thinking");
  });

  it("工具跑完了还没出下一句 ⇒ thinking", () => {
    expect(livePhaseOf(turn("streaming", [iter(1, [tool("done")])]))).toBe("thinking");
  });
});

describe("livePhaseOf：工具优先于尾巴", () => {
  it("tool(running) 后面又来了 thinking(streaming) ⇒ 仍然是 working", () => {
    // ⚠️ 这是「先扫一遍有没有 running」这条的理由：
    //    只读尾巴会读成 thinking，可工具实实在在在跑
    expect(
      livePhaseOf(turn("streaming", [iter(1, [tool("running"), thinking("streaming")])])),
    ).toBe("working");
  });

  it("跨迭代：上一个 iter 说完，这个 iter 在跑工具 ⇒ working", () => {
    expect(
      livePhaseOf(
        turn("streaming", [iter(1, [text("done"), tool("done")]), iter(2, [tool("running")])]),
      ),
    ).toBe("working");
  });
});

describe("livePhaseOf：⚠️ 工具失败不演 blocked（煊 2026-11-21 拍板）", () => {
  it("尾巴是 error 的工具 ⇒ thinking（agent 会重试，不该闪感叹号）", () => {
    expect(livePhaseOf(turn("streaming", [iter(1, [tool("error")])]))).toBe("thinking");
  });

  it("一死一活 ⇒ working（还在干活就别报警）", () => {
    expect(
      livePhaseOf(turn("streaming", [iter(1, [tool("error"), tool("running")])])),
    ).toBe("working");
  });

  it("工具全失败但这一轮还活着 ⇒ thinking（在等重试），不是 idle", () => {
    const phase = livePhaseOf(turn("streaming", [iter(1, [tool("error"), tool("error")])]));
    expect(phase).toBe("thinking");
  });
});

describe("withPosition：位置层", () => {
  it("idle + 被选中 ⇒ idle（睁眼看着你）", () => {
    expect(withPosition("idle", true)).toBe("idle");
  });

  it("idle + 没选中 ⇒ waiting（歪头靠着墙）", () => {
    expect(withPosition("idle", false)).toBe("waiting");
  });

  it.each(["thinking", "working", "blocked", "done"] as const)(
    "%s 不受位置影响（没选中的那个也在干活）",
    (phase) => {
      expect(withPosition(phase, false)).toBe(phase);
      expect(withPosition(phase, true)).toBe(phase);
    },
  );

  it("⚠️ waiting 不会被再套一层（幂等）", () => {
    // 防止「已经算成 waiting 又传给 withPosition」时变成别的
    expect(withPosition("waiting", false)).toBe("waiting");
    expect(withPosition("waiting", true)).toBe("waiting");
  });
});

describe("forSidebar：thinking 降级", () => {
  it("thinking ⇒ working（32px 下 bodyScale=0，侧栏会变成空白）", () => {
    expect(forSidebar("thinking")).toBe("working");
  });

  it.each(["idle", "working", "waiting", "blocked", "done"] as const)(
    "%s 原样返回",
    (phase) => {
      expect(forSidebar(phase)).toBe(phase);
    },
  );

  it("⚠️ 没被选中的那个在思考 ⇒ working，**不是** waiting（它没闲着）", () => {
    // 两条判据叠起来的顺序：
    //   ① 位置层只在 idle 上生效 —— 在思考 ⇒ 不是 idle ⇒ 不进 waiting
    //   ② 降级把 thinking 换成 working（侧栏 32px 下 thinking 身体消失）
    // ⇒ 结果是「在忙」，不是「在等」。这条钉住「忙压过没选中」。
    const live = livePhaseOf(turn("streaming", [iter(1, [])]));
    expect(live).toBe("thinking");
    expect(withPosition(live, false)).toBe("thinking");
    expect(forSidebar(withPosition(live, false))).toBe("working");
  });
});

describe("isBusy：侧栏那道忙碌环要不要转", () => {
  it("没有 turn ⇒ 不忙（历史消息一律静止）", () => {
    expect(isBusy(null)).toBe(false);
    expect(isBusy(undefined)).toBe(false);
  });

  it("正在推理 ⇒ 忙", () => {
    expect(isBusy(turn("streaming", [iter(1, [thinking("streaming")])]))).toBe(true);
  });

  it("工具在跑 ⇒ 忙", () => {
    expect(isBusy(turn("streaming", [iter(1, [tool("running")])]))).toBe(true);
  });

  it("刚开始（一个字都还没吐）⇒ 忙 —— 环在等的正是这一段", () => {
    // 这一段没有任何 part 可看。要是判成「不忙」，环会在**最该转的时候**停住。
    expect(isBusy(turn("streaming", [iter(1, [])]))).toBe(true);
    expect(isBusy(turn("streaming"))).toBe(true);
  });

  it.each(["done", "error"] as const)(
    "⚠️ turn 结束了（%s）⇒ 不忙 —— 环不能在庆祝/报警时还在转",
    (status) => {
      // 这两个 turn 会**永远留在 messages 里**。要是这里返回 true，
      // 打开一个「上次失败过」的会话，那个 agent 的环会几十年后还在转 ——
      // 跟 `livePhaseOf` 那条「失败是事件不是状态」是同一个判据。
      expect(isBusy(turn(status, [iter(1, [tool("done")])]))).toBe(false);
    },
  );

  it("⚠️ 跑完最后一轮 ⇒ 不忙（环不该跟着 done 一起演）", () => {
    // done 那条表情是**事件**（4 秒），环是**状态**。两件事不能混成一件。
    const finished = turn("done", [iter(1, [text("done"), tool("done")])]);
    expect(isBusy(finished)).toBe(false);
  });
});

// ══════════════════════════════════════════════════════════════════
// ⭐ 第二路输入：后台任务（issue #972）
// ══════════════════════════════════════════════════════════════════

/**
 * 造一条「活任务」—— 只改要验的那个字段，其余给最普通的真值。
 *
 * ⚠️ 默认值刻意选 `bash` + `running` + `agent: "t3"`：这是今天**唯一**
 * 真实存在的形态（`fs_tools.rs` 那个 spawn 点），拿它当基准才有意义。
 */
function live(
  over: {
    agent?: string;
    kind?: ProcessKind;
    status?: ProcessStatus;
    id?: string;
  } = {},
): LiveProcess {
  return {
    row: {
      id: over.id ?? "proc_0000002a",
      agent: over.agent ?? "t3",
      kind: over.kind ?? "bash",
      name: "npm run dev",
      title: null,
      command: "npm run dev",
      cwd: "/tmp",
      pid: 4242,
      startedAt: "2026-11-25T00:00:00Z",
      endedAt: null,
      status: over.status ?? { state: "running" },
      lastOutputAt: null,
    },
    elapsedSecs: 12,
  };
}

describe("hasLiveBackground：这个 agent 还有没有后台任务在跑", () => {
  it("⭐ 有 bash 在跑 ⇒ true（本 issue 的那句话）", () => {
    expect(hasLiveBackground([live()], "t3")).toBe(true);
  });

  it("`starting` 也算在跑 —— 刚 spawn 出来还没进入 running 的那一瞬", () => {
    // 要是只认 running，拉任务到进入 running 之间环会**闪一下停**。
    expect(hasLiveBackground([live({ status: { state: "starting" } })], "t3")).toBe(true);
  });

  it.each([
    ["exited", { state: "exited", code: 0 }],
    ["failed", { state: "failed", reason: "boom" }],
    ["killed", { state: "killed" }],
  ] as [string, ProcessStatus][
  ])(
    "⚠️ 终态（%s）⇒ false —— **即使上游没滤掉，这里也不能算忙**",
    (_name, status) => {
      // 后端 `list_live` 确实滤了（`registry.rs:867`），但判据不能只靠
      // 「上游一定会滤」才成立 —— 那样的断言没法做负向注入。
      expect(hasLiveBackground([live({ status })], "t3")).toBe(false);
    },
  );

  it.each(["cron", "watchdog"] as const)(
    "⚠️ %s 活着 ⇒ false —— 常驻 ≠ 此刻在干",
    (kind) => {
      // 装了定时任务的 agent，环会**永远在转**。那是「它有个闹钟」，不是「它忙着」。
      // 这跟「`done`/`blocked` 不能由 `turn.status` 直推」是同一类假话。
      expect(hasLiveBackground([live({ kind })], "t3")).toBe(false);
    },
  );

  it("`subagent` ⇒ true —— 派出去的子 agent 是实打实在干活", () => {
    expect(hasLiveBackground([live({ kind: "subagent" })], "t3")).toBe(true);
  });

  it("⚠️ 别人的任务不点亮自己（侧栏是一排，判错一个字段就是全员假忙）", () => {
    const rows = [live({ agent: "t1" }), live({ agent: "t2" })];
    expect(hasLiveBackground(rows, "t3")).toBe(false);
    // 正对照 —— 证明上面的 false 不是「函数恒返回 false」
    expect(hasLiveBackground(rows, "t1")).toBe(true);
  });

  it("多个 agent 各自独立（验收 6）", () => {
    const rows = [live({ agent: "t1", id: "a" }), live({ agent: "t3", id: "b" })];
    expect(hasLiveBackground(rows, "t1")).toBe(true);
    expect(hasLiveBackground(rows, "t3")).toBe(true);
    expect(hasLiveBackground(rows, "t2")).toBe(false);
  });

  it("⚠️ `null` / `undefined` / 空表 ⇒ false，但**不是同一个意思**", () => {
    // `null` = 还没拉到（不知道）；`[]` = 拉到了，确实没有。
    // 两者都让环不转（不知道时转起来就是在编），但入参保留这个区别。
    expect(hasLiveBackground(null, "t3")).toBe(false);
    expect(hasLiveBackground(undefined, "t3")).toBe(false);
    expect(hasLiveBackground([], "t3")).toBe(false);
  });

  it("⚠️ agentId 大小写敏感 —— 不许做模糊匹配", () => {
    expect(hasLiveBackground([live({ agent: "T3" })], "t3")).toBe(false);
  });

  it("BACKGROUND_KINDS 就是那两类，不多不少", () => {
    // 钉死集合本身：将来有人手滑加个 `cron` 进来，这条会红。
    expect([...BACKGROUND_KINDS]).toEqual(["bash", "subagent"]);
  });
});

/** watchdog 行夹具 —— 只 agent 字段影响判据，其余给合法值 */
function wd(agent: string): WatchdogRow {
  return {
    tag: `wd-${agent}`,
    command: "echo never",
    intervalSecs: 30,
    runningForSecs: 10,
    agent,
  };
}

describe("hasActiveWatchdog：这个 agent 还有没有活跃的 watchdog 监听", () => {
  it("⭐ 自己的 watchdog 活着 ⇒ true（本 issue 的那句话）", () => {
    expect(hasActiveWatchdog([wd("t3")], "t3")).toBe(true);
  });

  it("⚠️ 别人的 watchdog 不点亮自己（负向注入：只判 agent 归属）", () => {
    const rows = [wd("t1"), wd("t2")];
    expect(hasActiveWatchdog(rows, "t3")).toBe(false);
    // 正对照 —— 证明上面的 false 不是「函数恒返回 false」
    expect(hasActiveWatchdog(rows, "t1")).toBe(true);
  });

  it("⚠️ 多个 agent 各自独立", () => {
    const rows = [wd("t1"), wd("t3")];
    expect(hasActiveWatchdog(rows, "t1")).toBe(true);
    expect(hasActiveWatchdog(rows, "t3")).toBe(true);
    expect(hasActiveWatchdog(rows, "t2")).toBe(false);
  });

  it("⚠️ `null` / `undefined` / 空表 ⇒ false（不知道时转起来就是在编）", () => {
    expect(hasActiveWatchdog(null, "t3")).toBe(false);
    expect(hasActiveWatchdog(undefined, "t3")).toBe(false);
    expect(hasActiveWatchdog([], "t3")).toBe(false);
  });

  it("⚠️ agentId 大小写敏感 —— 不许做模糊匹配", () => {
    expect(hasActiveWatchdog([wd("T3")], "t3")).toBe(false);
  });
});

describe("isRingBusy：环转不转 —— 四路输入的或", () => {
  const busyTurn = turn("streaming", [iter(1, [thinking("streaming")])]);
  const idleTurn = turn("done", [iter(1, [text("done")])]);

  it("⭐ 验收 1：一轮空闲 + 有 bash 后台任务 ⇒ 转", () => {
    expect(isBusy(idleTurn)).toBe(false); // 老判据说它闲
    expect(isRingBusy(idleTurn, [live()], "t3")).toBe(true); // 新的说它还在干
  });

  it("⭐ 验收 2：任务结束了 ⇒ 不转（环转是承诺「还忙着」，转不完就是假话）", () => {
    const ended = [live({ status: { state: "exited", code: 0 } })];
    expect(isRingBusy(idleTurn, ended, "t3")).toBe(false);
    // 任务从表里消失（被 reap / 后端滤掉）也是同一个结果
    expect(isRingBusy(idleTurn, [], "t3")).toBe(false);
  });

  it("⭐⭐ 验收 3：一轮刚跑完、后台还在跑 ⇒ `isBusy` 必须是 false", () => {
    // ⚠️ 这条守的是「done 那 4 秒照演」。`LiveAgentAvatar` 的边沿读的是 `isBusy`：
    // 如果这里返回 true，边沿永远等不到 ⇒ 庆祝永远不演。
    expect(isBusy(idleTurn)).toBe(false);
    // 同时环要在转 —— 两件事同时成立，不矛盾
    expect(isRingBusy(idleTurn, [live()], "t3")).toBe(true);
  });

  it("⭐ 验收 4：没有任何后台任务 ⇒ 跟今天逐字一致（回归）", () => {
    // 这条是**回归护栏**：把第二路输入整个拿掉，结果必须一模一样。
    for (const t of [null, undefined, busyTurn, idleTurn, turn("error")]) {
      expect(isRingBusy(t, [], "t3")).toBe(isBusy(t));
      expect(isRingBusy(t, null, "t3")).toBe(isBusy(t));
    }
  });

  it("⭐ 验收 5：cron / watchdog 存活时环不动", () => {
    expect(isRingBusy(idleTurn, [live({ kind: "cron" })], "t3")).toBe(false);
    expect(isRingBusy(idleTurn, [live({ kind: "watchdog" })], "t3")).toBe(false);
  });

  it("两路都忙 / 都不忙 / 只有一路忙，四种组合", () => {
    // 或逻辑的四行真值表 —— 漏一行就是漏一种界面行为。
    expect(isRingBusy(busyTurn, [live()], "t3")).toBe(true);
    expect(isRingBusy(busyTurn, [], "t3")).toBe(true);
    expect(isRingBusy(idleTurn, [live()], "t3")).toBe(true);
    expect(isRingBusy(idleTurn, [], "t3")).toBe(false);
  });

  it("⚠️ 别人的后台任务不会让这一轮「忙起来」", () => {
    expect(isRingBusy(idleTurn, [live({ agent: "t1" })], "t3")).toBe(false);
    expect(isRingBusy(busyTurn, [live({ agent: "t1" })], "t3")).toBe(true);
  });

  // ── 第四路：watchdog 监听（省略时逐字兼容老行为）──
  it("⭐ watchdog 第四路：闲着 + 自己的 watchdog 活着 ⇒ 转", () => {
    expect(isRingBusy(idleTurn, [], "t3", null, [wd("t3")])).toBe(true);
  });

  it("⭐ 回归：省略第四路 ⇒ 跟三路版逐字一致", () => {
    // 老调用点（App 之外还有测试）不传 watchdogs，行为不能变
    for (const t of [null, undefined, busyTurn, idleTurn]) {
      expect(isRingBusy(t, [], "t3")).toBe(isBusy(t));
      expect(isRingBusy(t, [], "t3", null, null)).toBe(isBusy(t));
      expect(isRingBusy(t, [], "t3", null, undefined)).toBe(isBusy(t));
    }
  });

  it("⚠️ 别人的 watchdog 不点亮这一轮（负向注入）", () => {
    expect(isRingBusy(idleTurn, [], "t3", null, [wd("t1")])).toBe(false);
    // 正对照
    expect(isRingBusy(idleTurn, [], "t3", null, [wd("t1"), wd("t3")])).toBe(true);
  });

  it("⚠️ watchdog 活跃但轮次刚 done ⇒ isBusy 仍是 false（done 边沿照演）", () => {
    // 守的是 LiveAgentAvatar 的边沿：环转归环转，庆祝那 4 秒不能被 watchdog 顶掉
    expect(isBusy(idleTurn)).toBe(false);
    expect(isRingBusy(idleTurn, [], "t3", null, [wd("t3")])).toBe(true);
  });
});
