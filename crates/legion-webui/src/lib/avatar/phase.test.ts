import { describe, expect, it } from "vitest";
import type { AssistantTurn, Iter, MessagePart } from "$lib/chat/reducer";
import { endedWith, forSidebar, isBusy, livePhaseOf, withPosition } from "./phase";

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
