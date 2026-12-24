/**
 * 部门白板右栏（P7）的**夹具对齐** —— `board_section.todo_list_id` 得真指向待办 mock 里那张列表。
 *
 * ## 为什么值得一条判据
 *
 * 右栏是「把部门那张 todo 列表投到板面右边」。两边各自有 mock：
 *
 * - `lib/board/mock.ts` 的 section 带着 `todoListId`
 * - `lib/todo/mock.ts` 的列表 / 条目
 *
 * 这两个文件改一个忘一个时**不会报错**：右栏只是空空的「这个部门还没有待办」，
 * 看着像「功能没做」，不像「夹具没对上」—— 快通道的验收证据当场贬值。
 * 真壳里是 `create_section` 同事务建列表并挂上（P1.1），这里锁住 mock 也这么做。
 */

import { beforeEach, describe, expect, it } from "vitest";
import { boardMockHandlers, resetBoardMock } from "./mock";
import { resetTodoMock, todoMockHandlers } from "$lib/todo/mock";
import type { TodoItem } from "$lib/todo/model";

beforeEach(() => {
  resetBoardMock();
  resetTodoMock();
});

describe("部门白板右栏的夹具对齐", () => {
  it("种子里那个部门挂的 todoListId 在待办 mock 里真有这张列表", async () => {
    const sections = await boardMockHandlers.boardListSections({});
    const sec = sections.find((s) => s.id === "sec_rd");
    expect(sec, "board mock 的种子部门").toBeTruthy();
    expect(sec!.todoListId, "种子部门必须挂一张 todo 列表（右栏投射的就是它）").toBe("list_rd");

    const tree = await todoMockHandlers.listTodoTree();
    const list = tree.lists.find((l) => l.id === sec!.todoListId);
    expect(list, "todo mock 里查不到部门那张列表").toBeTruthy();
    expect(list!.name, "那张列表跟部门同名（P1.1：建部门同事务建同名列表）").toBe(sec!.name);
  });

  it("那张列表的夹具覆盖四态（doing / pending / done / cancelled）", async () => {
    const items: TodoItem[] = await todoMockHandlers.queryTodoItems({
      query: { listId: "list_rd", includeDone: true },
    });
    const statuses = new Set(items.map((i) => i.status));
    for (const s of ["doing", "pending", "done", "cancelled"] as const) {
      expect(statuses.has(s), `夹具缺 ${s} 状态（快通道就看不到这一组）`).toBe(true);
    }
  });

  it("新建部门时同事务建一张同名 todo 列表（跟 core 的 P1.1 一致）", async () => {
    const s = await boardMockHandlers.boardCreateSection({ name: "测试部", members: [] });
    expect(s.todoListId, "新建部门没挂上 todoListId").toBeTruthy();
    const tree = await todoMockHandlers.listTodoTree();
    const list = tree.lists.find((l) => l.id === s.todoListId);
    expect(list?.name).toBe("测试部");
  });
});
