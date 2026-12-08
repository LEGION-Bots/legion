/**
 * `agent-names.svelte.ts` —— 闹钟分组表头的 `id → 显示名`。
 *
 * ## 为什么值得单测
 *
 * | 性质 | 坏了会怎样 | 肉眼能不能看出来 |
 * |---|---|---|
 * | 用 `instance.name`（不是 `id`） | 表头永远显示 `t2`，跟没做一样 | **看不出来** —— 显示 id 本来就是上一版的行为 |
 * | roster 里没有 ⇒ 回落 `id` | 表头显示空串 ⇒ 「 5 个」 | 看得出来 |
 * | 失败时不炸、`failed` 置位 | 悄悄全退化成 id，跟「都叫 id」长得一样 | **看不出来**（#1366 那个病） |
 * | `load()` 幂等 | 多个面板同时挂载 ⇒ 发两次请求 | 看不出来 |
 *
 * ⚠️ **最后一条最阴**：`agent-names` 的第一版有个真 bug，是**夹具**让它看出来的 ——
 * 见文件末尾「夹具盲区」那段。
 */

import { beforeEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 todo/panel-shadcn.test.ts）
import { readFileSync } from "node:fs";

/** ⚠️ `vi.mock` 会提升到文件顶部，所以共享状态必须用 `vi.hoisted` 造。 */
const h = vi.hoisted(() => ({
  calls: 0,
  behavior: "ok" as "ok" | "fail",
  rows: [] as { instance: { id: string; name: string } }[],
}));

vi.mock("$lib/managers/managers.svelte", () => ({
  getManagers: () => ({
    agents: {
      list: async () => {
        h.calls += 1;
        if (h.behavior === "fail") throw new Error("boom");
        return h.rows;
      },
    },
  }),
}));

import { __resetAgentNamesForTest, agentNameOf, agentNames } from "./agent-names.svelte";

/** 等 load() 里那一串 await 落定（不引入假定时器的复杂度）。 */
const settle = () => new Promise((r) => setTimeout(r, 0));

describe("agentNames —— 分组表头的名字来源", () => {
  beforeEach(() => {
    __resetAgentNamesForTest();
    h.calls = 0;
    h.behavior = "ok";
    // ⚠️ `name` 是 `nickname || id`（Rust 算好），**故意让一个没有昵称**：
    //    er 的 name 就是 "er"，验「没有昵称也照搬，不编」。
    h.rows = [
      { instance: { id: "adai", name: "阿呆" } },
      { instance: { id: "er", name: "er" } },
    ];
  });

  it("⭐ 用 `instance.name` 而不是 `instance.id`（这条坏了界面跟没做一样）", async () => {
    await agentNames.load();
    expect(agentNameOf("adai"), "有昵称就该显示昵称").toBe("阿呆");
    // 没有昵称的 agent：name 已经退化成 id，**照搬**，别在这儿再编一次
    expect(agentNameOf("er")).toBe("er");
  });

  it("roster 里没有 ⇒ 回落 `id`（「agent 已删」这个真实状态）", async () => {
    await agentNames.load();
    // 闹钟的 agentId 指向一个已经删掉的 agent：显示 id + 闹钟还在 = 事实，不是 bug
    expect(agentNameOf("t1"), "找不到就显示 id，不能返回空串").toBe("t1");
    expect(agentNameOf("t1")).not.toBe("");
  });

  it("⚠️ 还没 load 时也是 id（不是空串、不是 undefined）", () => {
    // 面板刚挂载那一帧名字表还是空的 —— 这时表头必须是 id，不能是「 5 个」
    expect(agentNameOf("adai")).toBe("adai");
  });

  it("`load()` 幂等 —— 多挂载几次只发一次请求", async () => {
    await Promise.all([agentNames.load(), agentNames.load(), agentNames.load()]);
    await settle();
    expect(h.calls, "三次并发 load 只该发一次").toBe(1);
    // 成功之后再调也不再发
    await agentNames.load();
    expect(h.calls).toBe(1);
  });

  it("⚠️ 拉失败：不抛、回落 id、`failed` 置位、**允许重试**", async () => {
    h.behavior = "fail";
    await expect(agentNames.load()).resolves.toBeUndefined(); // 不炸掉界面
    expect(agentNameOf("adai"), "失败就退回 id").toBe("adai");
    expect(agentNames.failed, "静默半成功比明确失败贵").toBe(true);

    // ⚠️ 失败**不置 loaded** —— 否则一次网络抖动 ⇒ 整个会话都只有 id
    h.behavior = "ok";
    await agentNames.load();
    expect(h.calls, "失败后必须允许重试").toBe(2);
    expect(agentNameOf("adai"), "重试成功就该拿到昵称").toBe("阿呆");
    expect(agentNames.failed).toBe(false);
  });
});

/**
 * ## 源码级判据 —— 模板真的用了这张表
 *
 * 纯函数测不到「模板里调的是谁」。上一版模板写的是 `{agentLabel(g.agentId)}`，
 * 而 `agentLabel` 默认是 `(id) => id` —— 名字表接好了也没人用（静默失效）。
 */
describe("SchedulePanel 模板：分组表头走 `labelOf`", () => {
  /**
   * ⚠️ `readFileSync` 那行挂了 `@ts-expect-error`（仓里没装 `@types/node`，`tsc` 报 TS2307）。
   * 这不是我在偷懒 —— `todo/panel-shadcn.test.ts:29` 同一个写法。
   * 顺带一个免费护栏：**哪天仓里装上 `@types/node`，**
   * `@ts-expect-error` 会变成「未使用」，typecheck 反而红 —— 正好提醒来把它去掉。
   */
  const read = () => readFileSync(new URL("./SchedulePanel.svelte", import.meta.url), "utf8");

  it("表头用 `labelOf(`，且 `agentLabel` 的默认值不再是 `(id) => id`", () => {
    const src = read();
    expect(src, "表头必须调 labelOf（不是裸 agentLabel）").toMatch(/class="gid">\{labelOf\(/);
    // ⭐ 这条防回退：如果谁把默认改回 `(id) => id`，名字表就白做了
    expect(src, "`agentLabel` 不该有 `= (id) => id` 那种默认").not.toMatch(/agentLabel\s*=\s*\(id(?::\s*string)?\)\s*=>\s*id/);
    expect(src, "默认必须落到 agentNames.nameOf").toMatch(/agentLabel\s*\?\?\s*agentNames\.nameOf/);
  });
});
