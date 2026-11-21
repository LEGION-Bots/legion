import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import LiveAgentAvatar from "./LiveAgentAvatar.svelte";
import type { AssistantTurn, Iter, MessagePart } from "$lib/chat/reducer";
import type { AvatarSpec } from "$lib/ipc/contract";

/**
 * ⭐ **接线测试**：`turn` → 组件 → `data-state`。
 *
 * ## 为什么这个文件存在（跟 `phase.test.ts` 不是重复）
 *
 * `phase.ts` 测的是**判据本身**（纯函数，37 条）。但判据对不代表
 * **组件真的用了它** —— 这正是 #98 那次回归的教训：
 * 「测了零件不等于测了接线」。
 *
 * 这里盯三件纯函数管不到的事：
 *
 * 1. `turn` → `livePhaseOf` → `AgentAvatar` 的 `state` 这一条链有没有断
 * 2. `place` / `selected` 有没有真的传下去（降级、位置层）
 * 3. **`data-state` 这个属性还在不在** —— 快通道里的自动化判据全靠它
 *
 * ## 为什么用 SSR（`svelte/server`）而不是起浏览器
 *
 * 走真的组件编译产物，零新依赖，秒级。代价是**测不了计时**：
 * `done` 演 4 秒 / `blocked` 6 秒那部分要靠真浏览器（或"刚结束"那一刻）。
 * 但「给定 turn 输出什么 state」是这条链上最容易接错的一段。
 */

const SPEC: AvatarSpec = {
  id: "mug",
  path: "M20 20 L80 20 L80 80 L20 80 Z",
  eyes: { x: 50, y: 45, spacing: 20, scale: 1 },
  color: "#ff6a1a",
};

function turn(status: AssistantTurn["status"], iters: Iter[] = []): AssistantTurn {
  return { kind: "assistant", id: "t1", status, iters };
}

const iter = (parts: MessagePart[]): Iter => ({ index: 1, parts });
const text = (status: "streaming" | "done"): MessagePart => ({ kind: "text", text: "x", status });
const thinking = (status: "streaming" | "done"): MessagePart => ({
  kind: "thinking",
  text: "x",
  status,
});

/** 渲染出来那个 `data-state` */
function stateOf(props: {
  turn?: AssistantTurn | null;
  place?: "sidebar" | "inline";
  selected?: boolean;
}): string {
  const body = render(LiveAgentAvatar, {
    props: {
      avatar: SPEC,
      fallback: "阿",
      ...props,
    } as never,
  }).body;
  const m = /data-state="([^"]+)"/.exec(body);
  if (!m) throw new Error(`渲染结果里没有 data-state：\n${body.slice(0, 600)}`);
  return m[1];
}

describe("LiveAgentAvatar —— turn 接到 state 上（接线）", () => {
  it("没有 turn ⇒ idle", () => {
    expect(stateOf({ turn: null })).toBe("idle");
  });

  it("streaming + 空 iters ⇒ thinking（inline 不降级）", () => {
    expect(stateOf({ turn: turn("streaming") })).toBe("thinking");
  });

  it("streaming + 正文在吐 ⇒ working", () => {
    expect(stateOf({ turn: turn("streaming", [iter([text("streaming")])]) })).toBe("working");
  });

  it("streaming + 只有思维链 ⇒ thinking", () => {
    expect(stateOf({ turn: turn("streaming", [iter([thinking("streaming")])]) })).toBe("thinking");
  });

  it("⚠️ 已经 done 的 turn ⇒ idle（历史消息不能一直庆祝）", () => {
    expect(stateOf({ turn: turn("done", [iter([text("done")])]) })).toBe("idle");
  });

  it("⚠️ 已经 error 的 turn ⇒ idle（失败是事件，不是持续状态）", () => {
    // 这条挡的是「打开一个上次失败过的会话，那 agent 永远闪感叹号」
    expect(stateOf({ turn: turn("error", [iter([text("done")])]) })).toBe("idle");
  });
});

describe("LiveAgentAvatar —— place / selected 真的传下去了", () => {
  it("⭐ 侧栏 + 未选中 + 闲着 ⇒ waiting", () => {
    expect(stateOf({ turn: null, place: "sidebar", selected: false })).toBe("waiting");
  });

  it("侧栏 + 选中 + 闲着 ⇒ idle", () => {
    expect(stateOf({ turn: null, place: "sidebar", selected: true })).toBe("idle");
  });

  it("⭐ 侧栏 + 在思考 ⇒ working（32px 下 thinking 会把身体缩没）", () => {
    expect(stateOf({ turn: turn("streaming"), place: "sidebar", selected: true })).toBe("working");
  });

  it("⚠️ 消息流 + 在思考 ⇒ thinking（有名字在旁边，保留真信号）", () => {
    expect(stateOf({ turn: turn("streaming"), place: "inline" })).toBe("thinking");
  });

  it("⭐ 侧栏 + 未选中 + **在干活** ⇒ working，不是 waiting（忙压过没选中）", () => {
    expect(
      stateOf({
        turn: turn("streaming", [iter([text("streaming")])]),
        place: "sidebar",
        selected: false,
      }),
    ).toBe("working");
  });
});

describe("LiveAgentAvatar —— 没有 avatar spec 时不该编状态", () => {
  it("退回首字母路径 ⇒ 没有任何 data-state（那里不演戏）", () => {
    const body = render(LiveAgentAvatar, {
      props: { avatar: null, fallback: "阿", turn: turn("streaming") } as never,
    }).body;
    // 首字母分支是 Avatar.Fallback，没有 data-state 属性
    expect(/data-state=/.test(body)).toBe(false);
    expect(body).toContain("阿");
  });
});
