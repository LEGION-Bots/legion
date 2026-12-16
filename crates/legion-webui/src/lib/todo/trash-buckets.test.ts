/**
 * 条目级废纸篓（v7）—— **mock 跟 core 同形**的判据。
 *
 * ## 为什么给「假数据」写判据
 *
 * 条目进废纸篓这件事，core 那边是 `trashed_at` + `query_items` 两条过滤 + `trash_buckets`
 * 归桶（`cargo test -p legion-core todo::` 里有 6 条）。
 * mock 是另一份实现 —— 它一偏离，快通道里看到的废纸篓就不是真机上的废纸篓，
 * 验收证据整份贬值（同 `mock-join.test.ts` 那条判据）。
 *
 * ⚠️ 这里调真实现（`todoMockHandlers`），不是读源码 —— 这些是行为。
 */

import { beforeEach, describe, expect, it } from "vitest";
import { resetTodoMock, todoMockHandlers, todoMockState } from "./mock";
import type { TodoItem } from "./model";

const query = async (q: Record<string, unknown> = {}) =>
  (await todoMockHandlers.queryTodoItems({
    query: { includeDone: true, ...q },
  })) as TodoItem[];

describe("mock 的条目级废纸篓（v7）", () => {
  beforeEach(() => {
    resetTodoMock("filled");
  });

  it("done 条目扔进废纸篓：正常视图查不到，但 status 还是 done（不是 cancelled）", async () => {
    expect((await query()).map((i) => i.id)).toContain("i4");

    expect(await todoMockHandlers.trashTodoItem({ id: "i4" })).toBe(true);
    expect((await query()).map((i) => i.id)).not.toContain("i4");

    const raw = todoMockState().items.find((i) => i.id === "i4")!;
    expect(raw.status, "扔进废纸篓不动 status —— done 还是 done").toBe("done");

    // 已经扔过 ⇒ 再扔一次返回 false（跟 core 一致）
    expect(await todoMockHandlers.trashTodoItem({ id: "i4" })).toBe(false);
  });

  it("有条目的桶：按列表名成桶（listInTrash = false）", async () => {
    await todoMockHandlers.trashTodoItem({ id: "i4" });
    const bs = await todoMockHandlers.trashTodoBuckets();
    expect(bs.length).toBe(1);
    expect(bs[0].listId).toBe("l-design");
    expect(bs[0].name).toBe("产品设计");
    expect(bs[0].listInTrash).toBe(false);
    expect(bs[0].items.map((i) => i.id)).toEqual(["i4"]);
    // ⚠️ 读时 join 也得补上（抽屉/列表上要显示「所属列表」）
    expect(bs[0].items[0].listName).toBe("产品设计");
  });

  it("孤儿条目落「未归类」桶（listId = null、name = null）", async () => {
    await todoMockHandlers.trashTodoItem({ id: "i9" });
    const bs = await todoMockHandlers.trashTodoBuckets();
    expect(bs.length).toBe(1);
    expect(bs[0].listId).toBe(null);
    expect(bs[0].name).toBe(null);
    expect(bs[0].items.map((i) => i.id)).toEqual(["i9"]);
  });

  it("列表桶与条目桶并存：列表桶在前", async () => {
    await todoMockHandlers.deleteTodoList({ id: "l-home" });
    await todoMockHandlers.trashTodoItem({ id: "i4" });

    const bs = await todoMockHandlers.trashTodoBuckets();
    expect(bs.length).toBe(2);
    expect(bs[0].listInTrash).toBe(true);
    expect(bs[0].listId).toBe("l-home");
    expect(bs[1].listInTrash).toBe(false);
    expect(bs[1].listId).toBe("l-design");
  });

  it("恢复条目桶 ⇒ 条目回到正常视图", async () => {
    await todoMockHandlers.trashTodoItem({ id: "i4" });
    const n = await todoMockHandlers.restoreTodoItems({ listId: "l-design" });
    expect(n).toBe(1);

    expect((await query()).map((i) => i.id)).toContain("i4");
    expect(await todoMockHandlers.trashTodoBuckets()).toEqual([]);
  });

  it("清空废纸篓 ⇒ 条目也不再显示（软删除），数据还在 state 里", async () => {
    await todoMockHandlers.trashTodoItem({ id: "i4" });
    const n = await todoMockHandlers.emptyTodoTrash();
    expect(n).toBe(1);

    expect((await query()).map((i) => i.id)).not.toContain("i4");
    expect(await todoMockHandlers.trashTodoBuckets()).toEqual([]);
    // ⚠️ 软删除：行还在（`deletedItemIds`，不是从 items 里抹掉）
    expect(todoMockState().items.some((i) => i.id === "i4")).toBe(true);
  });
});
