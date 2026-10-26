import { describe, expect, it } from "vitest";
import {
  allParts,
  applyEvent,
  emptyState,
  textOf,
  type AssistantTurn,
  type ChatState,
  type ToolPart,
} from "./reducer";
import { createPlayer, scenes, spell, spellThinking } from "./fixtures";

const run = (events: Parameters<typeof applyEvent>[1][]) =>
  events.reduce<ChatState>(applyEvent, emptyState);

function turnOf(s: ChatState): AssistantTurn {
  const m = s.messages[s.messages.length - 1];
  if (m.kind !== "assistant") throw new Error("最后一条不是 assistant");
  return m;
}

describe("场景夹具 + 播放器", () => {
  it("播放器逐帧推进，推完 done，reset 回 0", () => {
    const p = createPlayer(scenes.plain);
    expect(p.index).toBe(0);
    expect(p.done).toBe(false);
    while (!p.done) p.step();
    expect(p.index).toBe(p.total);
    expect(p.step()).toBeNull();
    p.reset();
    expect(p.index).toBe(0);
  });

  it("spell / spellThinking 切字（帧数与字符数一致）", () => {
    expect(spell("abc")).toHaveLength(3);
    expect(spellThinking("ab")).toHaveLength(2);
  });

  it("场景跑完能被 reducer 吃到预期终态", () => {
    const plain = run(scenes.plain.frames);
    expect(plain.messages).toHaveLength(1);
    expect(turnOf(plain).status).toBe("done");
    expect(textOf(turnOf(plain))).toContain("legion");

    const err = run(scenes.error.frames);
    expect(turnOf(err).status).toBe("error");

    const tool = allParts(turnOf(run(scenes.tool.frames)));
    const t = tool.find((p): p is ToolPart => p.kind === "tool");
    expect(t?.status).toBe("done");
  });

  it("⭐ interleaved 场景真的产生了交错顺序（parts[] 的验收用例）", () => {
    const parts = allParts(turnOf(run(scenes.interleaved.frames)));
    expect(parts.map((p) => p.kind)).toEqual(["text", "tool", "text", "tool", "text"]);
    const tools = parts.filter((p): p is ToolPart => p.kind === "tool");
    expect(tools.map((t) => t.name)).toEqual(["read", "bash"]);
    // 真耗时来自上游，不是编的
    expect(tools.map((t) => t.elapsedMs)).toEqual([180, 1284]);
  });

  it("⭐⭐ multiIter 场景：3 个 iter 各自成段（时间线的验收用例）", () => {
    const t = turnOf(run(scenes.multiIter.frames));
    expect(t.iters).toHaveLength(3);
    expect(t.iters.map((i) => i.index)).toEqual([1, 2, 3]);

    // iter 1：thinking + tool + text（同一 iter 内交错）
    expect(t.iters[0].parts.map((p) => p.kind)).toEqual(["thinking", "tool", "text"]);
    // iter 2：thinking + tool + text
    expect(t.iters[1].parts.map((p) => p.kind)).toEqual(["thinking", "tool", "text"]);
    // iter 3：只有 thinking（没吐正文 —— 常态，不是故障）
    expect(t.iters[2].parts.map((p) => p.kind)).toEqual(["thinking"]);
    expect(textOf(t)).not.toContain("别多嘴"); // 心里话不进纯文本

    // 4分38秒 ⇒ ≥60s ⇒ 会显示总耗时
    expect(t.elapsedMs).toBe(278000);
    expect(t.elapsedMs! >= 60_000).toBe(true);
  });

  it("⭐ thinkingOnly 场景：有 thinking part、没有 text part", () => {
    const t = turnOf(run(scenes.thinkingOnly.frames));
    expect(t.iters[0].parts.map((p) => p.kind)).toEqual(["thinking"]);
    expect(textOf(t)).toBe("");
  });

  it("⭐ 三种异常结束：只有非 Normal 的才带 endReason", () => {
    const aborted = turnOf(run(scenes.aborted.frames));
    expect(aborted.iters[0].endReason).toBe("aborted");

    const max = turnOf(run(scenes.maxIterations.frames));
    expect(max.iters[0].endReason).toBeUndefined(); // 第一轮正常
    expect(max.iters[1].endReason).toBe("max_iterations"); // ⚠️ 必须显式提示的那档
  });

  it("short 场景（plain）耗时 < 60s ⇒ 渲染层不该显示总耗时", () => {
    const t = turnOf(run(scenes.plain.frames));
    expect(t.elapsedMs).toBe(3200);
    expect(t.elapsedMs! >= 60_000).toBe(false);
  });
});
