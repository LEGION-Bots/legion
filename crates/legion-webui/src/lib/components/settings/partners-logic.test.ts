import { describe, it, expect } from "vitest";
import { filterAndSortAgents, resolveSelected } from "./partners-logic";
import type { DiscoveredAgent } from "$lib/ipc/contract";

/** 造一个 agent（只填测试关心的字段） */
function ag(id: string, nickname?: string): DiscoveredAgent {
  return {
    id,
    name: nickname ?? id,
    home: `/tmp/${id}`,
    nickname,
  };
}

/**
 * ⚠️ **每次调用都造一份新数组** —— 不能共享一个常量。
 *
 * 踩过的坑：原来写 `const A = [...]` 全测试共用，而 `filterAndSortAgents`
 * 若被注入「原地排序」的 bug，**第一个测试就把 A 排好了**，
 * 后面「不改原数组」那条断言看到 before 已经是排好的 ⇒ **照样全绿**。
 * 测试之间共享可变状态 = 后面的测试失去判别力。
 */
function makeA(): DiscoveredAgent[] {
  return [ag("ten"), ag("adai", "阿呆"), ag("er"), ag("xiaoyue", "小月")];
}

describe("filterAndSortAgents", () => {
  it("无搜索词 ⇒ 全部返回，按 id 排序", () => {
    const got = filterAndSortAgents(makeA(), "").map((a) => a.id);
    expect(got).toEqual(["adai", "er", "ten", "xiaoyue"]);
  });

  it("⭐ 按 id 排不按昵称 —— 改昵称不会让位置跳", () => {
    // 「阿呆」的昵称排第一（拼音），但 id 是 adai —— 结果里它是第一个
    // 把昵称改成「zzz」，它依然在第一位（因为按 id）
    const renamed = [ag("adai", "zzz"), ag("er"), ag("ten")];
    expect(filterAndSortAgents(renamed, "").map((a) => a.id)).toEqual(["adai", "er", "ten"]);
  });

  it("按昵称能搜到", () => {
    expect(filterAndSortAgents(makeA(), "阿呆").map((a) => a.id)).toEqual(["adai"]);
  });

  it("按 id 也能搜到", () => {
    expect(filterAndSortAgents(makeA(), "adai").map((a) => a.id)).toEqual(["adai"]);
  });

  it("大小写不敏感", () => {
    expect(filterAndSortAgents(makeA(), "ADAI").map((a) => a.id)).toEqual(["adai"]);
  });

  it("前后空格忽略", () => {
    expect(filterAndSortAgents(makeA(), "  阿呆  ").map((a) => a.id)).toEqual(["adai"]);
  });

  it("搜不到 ⇒ 空数组（不是全部）", () => {
    expect(filterAndSortAgents(makeA(), "zzz")).toEqual([]);
  });

  it("⚠️ 不改原数组（store 是唯一事实源，不能被排序动了顺序）", () => {
    const arr = makeA();
    const before = arr.map((a) => a.id);
    // ⚠️ 确认这份数据**本来不是排好的** —— 否则原地排序也看不出来
    expect(before).not.toEqual(["adai", "er", "ten", "xiaoyue"]);
    filterAndSortAgents(arr, "");
    expect(arr.map((a) => a.id)).toEqual(before);
  });

  it("空列表 ⇒ 空数组", () => {
    expect(filterAndSortAgents([], "")).toEqual([]);
  });
});

describe("resolveSelected", () => {
  it("选中了存在的 ⇒ 返回它", () => {
    expect(resolveSelected(makeA(), "adai")?.id).toBe("adai");
  });

  it("没选 ⇒ null", () => {
    expect(resolveSelected(makeA(), null)).toBeNull();
  });

  it("⭐ 选中的人被移除了 ⇒ null（不留幽灵、不崩）", () => {
    // 用户选中 adai 之后把它移除了
    const afterRemove = makeA().filter((a) => a.id !== "adai");
    expect(resolveSelected(afterRemove, "adai")).toBeNull();
  });
});
