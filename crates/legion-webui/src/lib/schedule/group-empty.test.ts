/**
 * `groupsWithEmpty` 判据 —— 空 agent 组也要出现在面板上。
 *
 * ## 为什么这是纯函数
 *
 * 面板的「哪些分组」以前是 `groupByAgent(visibleAlarms)`：只从**有闹钟**的 agent 建组。
 * 于是一个 0 闹钟的 agent 根本不出现 —— 想给它建一条，连入口都找不到（要先有闹钟
 * 才有组，要先有组才能建闹钟，成环）。煊 2026-12-10 拍板：空组也显示折叠头。
 *
 * 修法不是改 `groupByAgent`（它还有别的消费者、语义是「按已有闹钟分组」），而是
 * 加一个 union 全量 roster 的纯函数，让面板改用它。
 *
 * ## 判据要挡的
 *
 * - 有闹钟的 agent：照 `groupByAgent` 出组，组内顺序不变（不破坏既有行为）
 * - 0 闹钟但在 roster 里的 agent：出一个 `alarms: []` 的空组
 * - 有闹钟但**不在** roster 里的（agent 已删）：不能丢 —— union 不是替换
 * - agentIds 重复 / 乱序：去重、按 id 排序（跟 groupByAgent 的排序一致）
 */
import { describe, expect, it } from "vitest";
import type { Alarm } from "./model";
import { groupsWithEmpty } from "./model";

/** 造一条最小 Alarm —— 分组只看 agentId 和 name，其余给合法占位。 */
function alarm(id: string, agentId: string, name: string): Alarm {
  return {
    id,
    agentId,
    createdBy: "user",
    name,
    prompt: "test",
    enabled: true,
    trigger: { kind: "once", at: 1800000000 },
    window: { startAt: 0, endAt: null },
    createdAt: 1700000000,
    lastFiredAt: null,
    lastFiredKey: null,
  };
}

describe("groupsWithEmpty —— 空 agent 组也出组头", () => {
  it("有闹钟的组照常出，组内顺序不变", () => {
    const a = alarm("s1", "t3", "B");
    const b = alarm("s2", "t3", "A"); // 名字 A 排在 B 前
    const g = groupsWithEmpty([a, b], ["t3"]);
    expect(g.map((x) => x.agentId)).toEqual(["t3"]);
    expect(g[0]!.alarms.map((x) => x.name)).toEqual(["A", "B"]);
  });

  it("⭐ 0 闹钟但在 roster 里的 agent 出一个空组", () => {
    const g = groupsWithEmpty([alarm("s1", "t3", "X")], ["t3", "t1", "adai"]);
    expect(g.map((x) => x.agentId)).toEqual(["adai", "t1", "t3"]);
    expect(g.find((x) => x.agentId === "t1")!.alarms).toEqual([]);
    expect(g.find((x) => x.agentId === "adai")!.alarms).toEqual([]);
    expect(g.find((x) => x.agentId === "t3")!.alarms).toHaveLength(1);
  });

  it("⚠️ 有闹钟但不在 roster 里的 agent 不能丢（union 不是替换）", () => {
    const g = groupsWithEmpty([alarm("s1", "ghost", "老闹钟")], ["t3"]);
    expect(g.map((x) => x.agentId)).toEqual(["ghost", "t3"]);
    expect(g.find((x) => x.agentId === "ghost")!.alarms).toHaveLength(1);
    expect(g.find((x) => x.agentId === "t3")!.alarms).toEqual([]);
  });

  it("roster 重复 / 乱序 → 去重、排序", () => {
    const g = groupsWithEmpty([], ["t3", "t1", "t3", "adai"]);
    expect(g.map((x) => x.agentId)).toEqual(["adai", "t1", "t3"]);
    expect(g.every((x) => x.alarms.length === 0)).toBe(true);
  });

  it("两边都空 → 空数组（不是一节空组头）", () => {
    expect(groupsWithEmpty([], [])).toEqual([]);
  });
});
