/**
 * mock 的**读时 join** —— `listName` / `groupName`（2026-12-07 补）。
 *
 * ## 为什么给「假数据」写判据
 *
 * 这两个字段是 core 在 `attach_children` 里 join 出来的，mock 从来没做过。
 * 后果不是「假数据难看」，而是**快通道对一整类 bug 系统性失明**：
 *
 * 抽屉要显示「所属列表」时，mock 里恒 `undefined` ⇒ 快通道永远显示「无列表」，
 * 而真机上正常。验收的人看到「无列表」只会以为**功能没做**，不会怀疑是 mock 缺字段。
 *
 * ⇒ 这一层的判据锁的是「**mock 跟 core 同形**」，不是「假数据好看」。
 *    mock 一偏离，快通道的每一份验收证据都跟着贬值。
 *
 * ⚠️ 这里调真实现（`todoMockHandlers`），不是读源码 —— join 是行为，
 *    读字符串只能证明「有人写了 .map」。
 */

import { beforeEach, describe, expect, it } from "vitest";
import { resetTodoMock, todoMockState, todoMockHandlers } from "./mock";
import type { TodoItem, TodoQuery } from "./model";

/**
 * 查一次。
 *
 * ⚠️ `includeDone` 在 `TodoQuery` 里是**必填**（不是可选）—— 这是刻意的：
 *    「要不要看已结束的」没有合理默认值，漏填会让两种语义都猜错。
 *    ⚠️ 第一版这里写成 `Record<string, unknown>` 想图省事，tsc 当场拦下
 *    （`TS2741: Property 'includeDone' is missing`）—— 类型在这一处帮了忙。
 */
const query = async (q: Partial<TodoQuery> = {}) =>
  (await todoMockHandlers.queryTodoItems({
    query: { includeDone: false, ...q },
  })) as TodoItem[];

const byId = (rows: TodoItem[], id: string) => rows.find((r) => r.id === id)!;

describe("mock 的读时 join：listName / groupName", () => {
  beforeEach(() => {
    resetTodoMock("filled");
  });

  it("有条目的列表：补上列表名和分组名", async () => {
    // i4 在 lDesign（产品设计），那个列表在 gWork（工作）分组里
    const i4 = byId(await query({ includeDone: true }), "i4");
    expect(i4.listId, "夹具本身得先有 listId").toBe("l-design");
    expect(i4.listName, "列表名必须补上（否则抽屉显示「无列表」）").toBe("产品设计");
    expect(i4.groupName, "分组名也要补").toBe("工作");
  });

  it("孤儿条目（listId = null）：两个字段都是 null，不是 undefined", async () => {
    // ⚠️ 必须是 `null` 而不是「没这个键」：抽屉里是 `{#if item.listName}`，
    //    两者都能判假，但 `null` 是我们自己写下去的**显式空值**，
    //    而 `undefined` 会让人分不清「后端说没有」和「没人填过」。
    const i9 = byId(await query(), "i9");
    expect(i9.listId).toBe(null);
    expect(i9.listName).toBe(null);
    expect(i9.groupName).toBe(null);
  });

  it("列表进了废纸篓：那些条目查不出来，**别的列表的名字照旧补上**", async () => {
    // ⚠️ 先说我**验不到**的那一半：core 的 `attach_children` 对「列表在废纸篓里」
    //    的条目也照样补 list_name（注释原话：「查询已经把它们过滤掉了，这里的职责
    //    只是“能查到就补上”，不重复做权限判断」）。
    //    mock 里**验不了这一条** —— `isHiddenList` 会在查询阶段就把那些条目滤掉，
    //    我手上根本拿不到一行「在废纸篓列表里的条目」去检查它的名字。
    //    真值在 Rust 侧（`cargo test -p legion-core`），这里不假装验过。
    //
    // ⇒ 这条只锁**能观察到的下游事实**，外加一个对照组防「join 整个坏掉」。
    //
    // ⚠️ 必须用 handler 改状态：`todoMockState()` 返回的是**只读拷贝**，
    //    改它等于改一张纸 —— 第一版就这么写的，还靠
    //    `expect([null, "工作"]).toContain(...)` 这种弱断言混了过去（假绿）。
    const moved = await todoMockHandlers.moveTodoList({ id: "l-design", groupId: "trash" });
    expect(moved, "移动本身得先成功，否则下面验的是空气").toBe(true);

    const visible = await query({ includeDone: true });
    expect(
      visible.some((i) => i.id === "i4"),
      "废纸篓列表的条目不该出现在查询结果里（跟 core 的 query_items 一致）",
    ).toBe(false);

    // 对照组：另一条正常列表里的条目，名字必须照旧补上 ——
    // 否则这可能是「join 整体坏了」而不是「废纸篓那条语义」
    const i5 = byId(visible, "i5"); // lDev（开发）
    expect(i5.listName).toBe("开发");
    expect(i5.groupName).toBe("工作");
  });

  it("`listId` 指向一个查不到的列表：保持 null（不炸、不编名字）", async () => {
    // ⚠️ 同样不能改 `todoMockState()` 的拷贝 —— 走真写入口。
    await todoMockHandlers.updateTodoItem({ id: "i4", patch: { listId: "l-不存在" } });
    const row = byId(await query({ includeDone: true }), "i4");
    expect(row.listId, "写进去了（否则下面验的是空气）").toBe("l-不存在");
    expect(row.listName, "查不到的列表 ⇒ null，不许编一个名字出来").toBe(null);
    expect(row.groupName).toBe(null);
  });

  it("join 是**读时**的：不写回 state（假数据不能被读污染）", async () => {
    // ⚠️ 这条防的是「顺手给 state 里的对象补字段」——
    //    那样 query 一次就把 join 结果**固化**了，之后列表改名，条目上还是旧名字。
    await query({ includeDone: true });
    const raw = todoMockState().items.find((i) => i.id === "i4")!;
    expect(raw.listName, "state 里的条目不许被 query 写脏").toBeUndefined();
  });

  it("列表改名之后，再查一次拿到的是**新名字**（不是缓存的旧值）", async () => {
    await todoMockHandlers.renameTodoList({ id: "l-design", name: "产品设计 v2" });
    const i4 = byId(await query({ includeDone: true }), "i4");
    expect(i4.listName).toBe("产品设计 v2");
  });
});
