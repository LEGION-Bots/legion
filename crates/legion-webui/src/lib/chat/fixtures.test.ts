import { describe, expect, it } from "vitest";
import { applyEvent, emptyState, type ChatState } from "./reducer";
import { createPlayer, scenes, spell } from "./fixtures";

const run = (events: Parameters<typeof applyEvent>[1][]) =>
  events.reduce<ChatState>(applyEvent, emptyState);

describe("fixtures（帧序列夹具）", () => {
  it("spell 把文本切成逐字帧", () => {
    expect(spell("ab")).toEqual([
      { type: "delta", messageId: "m-fixture", text: "a" },
      { type: "delta", messageId: "m-fixture", text: "b" },
    ]);
  });

  it("player 逐帧推；推完返回 null（确定性，无 timer）", () => {
    const p = createPlayer(scenes.plain);
    const total = scenes.plain.frames.length;
    for (let i = 0; i < total; i++) {
      expect(p.step()).not.toBeNull();
    }
    expect(p.step()).toBeNull(); // 越界给 null，不抛
    expect(p.done).toBe(true);
  });

  it("player.reset 回到起点", () => {
    const p = createPlayer(scenes.plain);
    p.step();
    p.step();
    p.reset();
    expect(p.index).toBe(0);
    expect(p.step()).toEqual(scenes.plain.frames[0]);
  });

  it("每个场景的最后一帧都是终态（done / error）", () => {
    for (const [key, scene] of Object.entries(scenes)) {
      const last = scene.frames[scene.frames.length - 1];
      expect(["done", "error"], `场景 ${key} 应以终态收尾`).toContain(last.type);
    }
  });

  it("场景跑完能被 reducer 吃到预期终态", () => {
    const plain = run(scenes.plain.frames);
    expect(plain.messages).toHaveLength(1);
    expect(plain.messages[0].status).toBe("done");
    expect(plain.messages[0].content).toContain("legion");

    const err = run(scenes.error.frames);
    expect(err.messages[0].status).toBe("error");

    const tool = run(scenes.tool.frames);
    expect(tool.messages[0].toolCalls[0].status).toBe("done");
  });
});
