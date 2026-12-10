/**
 * `agent-names.svelte.ts` 单测 —— 它现在是薄委托层：
 * `nameOf(id)` 必须把活转给 `managers.agents.labelOf(id)`。
 *
 * ## 为什么值得单测
 *
 * | 性质 | 坏了会怎样 | 肉眼能不能看出来 |
 * |---|---|---|
 * | `nameOf` 委托 `labelOf`（不是自己算） | 格式又漂回「小拓」或「t3」 | **看不出来** —— 都像个名字 |
 * | 委托时传的是 id（不是别的） | 表头显示错名字 | 看得出来 |
 * | `load()` 是 no-op、不抛 | SchedulePanel onMount 调它崩掉 | 看得出来 |
 *
 * ⚠️ 格式规则本身（`Nickname(ID)`）在 `agent/label.test.ts` 单测，
 * 真装配（`labelOf` 从 nickname 渲）在 `managers/wiring.test.ts` 单测。
 * 这里只钉「委托」这一跳。
 */

import { beforeEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 todo/panel-shadcn.test.ts）
import { readFileSync } from "node:fs";

/** `vi.mock` 提升到文件顶部，共享状态用 `vi.hoisted`。 */
const h = vi.hoisted(() => ({
  labelOfCalls: [] as string[],
  labelOf: (id: string) => `${id}-LABEL`,
  roster: ["adai", "t3"] as string[],
}));

vi.mock("$lib/managers/managers.svelte", () => ({
  getManagers: () => ({
    agents: {
      labelOf: (id: string) => {
        h.labelOfCalls.push(id);
        return h.labelOf(id);
      },
      list: async () =>
        h.roster.map((id) => ({
          instance: { id, profileId: id, name: id, avatar: "", online: false },
          preview: "",
          openTabs: [],
        })),
    },
  }),
}));

import { agentNames, agentNamesOf } from "./agent-names.svelte";

describe("agentNames —— 分组表头名字走统一出口", () => {
  beforeEach(() => {
    h.labelOfCalls = [];
    h.labelOf = (id: string) => `${id}-LABEL`;
  });

  it("⭐ `nameOf(id)` 委托 `labelOf(id)`，且传的是原样 id", async () => {
    expect(agentNamesOf("t3")).toBe("t3-LABEL");
    expect(h.labelOfCalls).toEqual(["t3"]);
  });

  it("`agentNames.nameOf` 就是那个委托函数（不是另一份实现）", () => {
    expect(agentNames.nameOf).toBe(agentNamesOf);
    expect(agentNames.nameOf("adai")).toBe("adai-LABEL");
  });

  it("⚠️ `load()` 是幂等 no-op，不抛（SchedulePanel onMount 会调）", async () => {
    await expect(agentNames.load()).resolves.toBeUndefined();
    await expect(agentNames.load()).resolves.toBeUndefined();
    expect(h.labelOfCalls).toEqual([]); // load 不碰 roster
  });

  it("`failed` 恒 false —— 真源读不到是裸 id，没有「拉取失败」态", () => {
    expect(agentNames.failed).toBe(false);
  });

  it("⭐ `allIds()` 走 `agents.list()` 拿全量 roster 裸 id（面板 union 空组用）", async () => {
    h.roster = ["adai", "t3", "t1"];
    expect(await agentNames.allIds()).toEqual(["adai", "t3", "t1"]);
  });
});

/**
 * ## 源码级判据 —— 模板真的用了这张表
 *
 * 纯函数测不到「模板里调的是谁」。上一版曾有模板写 `{agentLabel(g.agentId)}`
 * 而默认 `(id)=>id`，名字表接好了也没人用（静默失效）。这条守着不回退。
 */
describe("SchedulePanel 模板：分组表头走 `labelOf`", () => {
  const read = () => readFileSync(new URL("./SchedulePanel.svelte", import.meta.url), "utf8");

  it("表头用 `labelOf(`，且默认落到 agentNames.nameOf", () => {
    const src = read();
    expect(src, "表头必须调 labelOf（不是裸 agentLabel）").toMatch(/class="gid">\{labelOf\(/);
    expect(src, "`agentLabel` 不该有 `= (id) => id` 那种默认").not.toMatch(/agentLabel\s*=\s*\(id(?::\s*string)?\)\s*=>\s*id/);
    expect(src, "默认必须落到 agentNames.nameOf").toMatch(/agentLabel\s*\?\?\s*agentNames\.nameOf/);
  });
});
