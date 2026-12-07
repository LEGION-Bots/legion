/**
 * `agent-ids.svelte.ts` —— 抽屉的「归属」下拉和右键菜单的「派给」**共用**的那份候选。
 *
 * ## 为什么要单测一个「拉列表」的小模块
 *
 * 它身上有两条**看不出来**的性质，都不是「拉到了没」那么简单：
 *
 * | 性质 | 坏了会怎样 | 肉眼能不能看出来 |
 * |---|---|---|
 * | `load()` 幂等 | 两个视图同时挂载 ⇒ 发两次请求 | 看不出来（接口本来就快） |
 * | 失败时 `failed` 置位 | 候选悄悄少一半，跟「真没别人」长得一样 | **看不出来**，正是 #1366 那个病 |
 * | 失败后**允许重试** | 一次网络抖动 ⇒ 整个会话都只有两项候选 | 看不出来，用户只会觉得「怎么选不到人」 |
 *
 * 后两条是同一个教训的两面：**静默半成功比明确失败贵**。
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

/** ⚠️ `vi.mock` 会提升到文件顶部，所以共享状态必须用 `vi.hoisted` 造。 */
const h = vi.hoisted(() => ({
  calls: 0,
  behavior: "ok" as "ok" | "fail",
  rows: [] as { instance: { id: string } }[],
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

import { __resetAgentIdsForTest, agentIds } from "./agent-ids.svelte";

/** 等 load() 里那一串 await 落定（不引入假定时器的复杂度）。 */
const settle = () => new Promise((r) => setTimeout(r, 0));

describe("agentIds —— 两个视图共用的候选来源", () => {
  beforeEach(() => {
    __resetAgentIdsForTest();
    h.calls = 0;
    h.behavior = "ok";
    h.rows = [{ instance: { id: "adai" } }, { instance: { id: "t4" } }];
  });

  it("成功：把 agent **id** 收进来（不是显示名）", async () => {
    await agentIds.load();
    expect(agentIds.ids).toEqual(["adai", "t4"]);
    expect(agentIds.failed).toBe(false);
  });

  it("`load()` 幂等 —— 抽屉和面板同时挂载也只发一次请求", async () => {
    // ⚠️ 两个视图各自 `$effect(() => void agentIds.load())`，挂载顺序不保证。
    //    没有这个保证的话，每次开抽屉都是一次多余的 IPC。
    await Promise.all([agentIds.load(), agentIds.load()]);
    await agentIds.load();
    expect(h.calls, "重复 load 不许再发请求").toBe(1);
  });

  it("并发首拉：两个 load 同时在飞时只发一次", async () => {
    // ⚠️ 这条锁的是 `inflight` 那一半 —— 只看 `loaded` 的话，两个同时进来的
    //    load 都会看到 loaded=false，各发一次（幂等只覆盖「串行」）。
    await Promise.all([agentIds.load(), agentIds.load(), agentIds.load()]);
    expect(h.calls).toBe(1);
  });

  it("失败：置 `failed` 让界面说出来，而且**不抛**（不炸掉抽屉）", async () => {
    h.behavior = "fail";
    await expect(agentIds.load()).resolves.toBeUndefined();
    expect(agentIds.failed, "失败必须能被界面读到 —— 只 console.error 就是静默半成功").toBe(true);
    expect(agentIds.ids).toEqual([]);
  });

  it("失败之后**允许重试**（一次抖动不该锁死整个会话）", async () => {
    // ⚠️ 这条是「失败时别把 loaded 置位」的判据。置了位就再也拉不起来了，
    //    而现象是「这台机器怎么只有我一个 agent」—— 没人会怀疑到加载器头上。
    h.behavior = "fail";
    await agentIds.load();
    expect(agentIds.failed).toBe(true);

    h.behavior = "ok";
    await agentIds.load();
    expect(h.calls, "第二次必须真的再发一次").toBe(2);
    expect(agentIds.ids).toEqual(["adai", "t4"]);
    expect(agentIds.failed, "成功后要把失败标志清掉（否则界面一直挂着那行红字）").toBe(false);
  });
});
