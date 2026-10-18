/**
 * Todo 的 store —— **薄薄一层**：调 IPC + 把结果接到 `$state`。
 *
 * ## ⚠️ 判据（AGENTS.md §5）：业务逻辑放纯函数，组件只管渲染
 *
 * 这里**不做任何推导** —— 分组、排序、文案全在 `./model.ts`（有单测）。
 * 这个文件只做三件事：
 * 1. 调 `ipc.call`
 * 2. 把结果塞进 `$state`
 * 3. 记住「当前选中的是谁」（**组件卸载会丢 `$state`，所以必须在 store 里** —— v9 规范）
 */

import { ipc } from "$lib/ipc";
import type { TodoGroup, TodoItem, TodoItemInput, TodoItemPatch, TodoList, TodoSmartView } from "./model";

/**
 * 左树的选中项。
 *
 * ⚠️ **一个状态表达三种视图**（v9 规范第③条）：
 * `smart` → 智能视图；`list` → 列表视图；`group` → 看板视图。
 * 不要做成两个 store（`selectedList` + `selectedGroup`）—— 那样一定会同时有值。
 */
export type TodoSelection =
  | { kind: "smart"; view: TodoSmartView }
  | { kind: "list"; id: string }
  | { kind: "group"; id: string };

/** 读数据的状态 —— ⚠️ `error` 和 `empty` **不是一回事**。 */
export type LoadState = "idle" | "loading" | "ready" | "error";

function createTodoStore() {
  // ── 左树 ──
  let groups = $state<TodoGroup[]>([]);
  let lists = $state<TodoList[]>([]);

  // ── 当前选中（v9：切走再切回要回到原处）──
  let selection = $state<TodoSelection>({ kind: "smart", view: "all" });

  // ── 当前内容 ──
  let items = $state<TodoItem[]>([]);
  let state = $state<LoadState>("idle");
  /** 读失败的原因 —— **如实显示**，不假装成空 */
  let error = $state<string | null>(null);

  // ── 列表视图的筛选（也是界面状态，要留在 store 里）──
  let includeDone = $state(false);

  /** 载入左树（组 + 列表）。每次改动后都要刷 —— 计数会变。 */
  async function loadTree() {
    const tree = await ipc.call("listTodoTree", {});
    groups = tree.groups;
    lists = tree.lists;
  }

  /** 载入当前选中项的内容。 */
  async function loadContent() {
    state = "loading";
    error = null;
    try {
      const sel = selection;
      if (sel.kind === "smart") {
        items = await ipc.call("listTodoSmart", { view: sel.view });
      } else if (sel.kind === "list") {
        items = await ipc.call("listTodoItems", { listId: sel.id, includeDone });
      } else {
        items = await ipc.call("listTodoBoard", { groupId: sel.id });
      }
      state = "ready";
    } catch (e) {
      // ⚠️ 不把 items 清空 —— 清空就等于"你还没有待办"，
      //    而事实是"这次没读到"。留着旧数据 + 显示错误横幅更诚实。
      error = e instanceof Error ? e.message : String(e);
      state = "error";
    }
  }

  /** 一起刷（改动后调它）。 */
  async function refresh() {
    await Promise.all([loadTree(), loadContent()]);
  }

  async function select(next: TodoSelection) {
    selection = next;
    await loadContent();
  }

  async function setIncludeDone(v: boolean) {
    includeDone = v;
    await loadContent();
  }

  // ── 写操作 ──
  //
  // ⚠️ 每个写操作之后都 `refresh()`：计数和当前列表都要跟着变。
  //    不做乐观更新 —— 那是性能优化，现在没必要，而且错了很难查。

  async function createItem(input: TodoItemInput) {
    await ipc.call("createTodoItem", { input });
    await refresh();
  }

  async function patchItem(id: string, patch: TodoItemPatch) {
    await ipc.call("updateTodoItem", { id, patch });
    await refresh();
  }

  /** 勾选/取消勾选（最常用的一个动作，单独给个语义化的名字）。 */
  async function toggleDone(item: TodoItem) {
    await patchItem(item.id, { status: item.status === "done" ? "pending" : "done" });
  }

  async function deleteItem(id: string) {
    await ipc.call("deleteTodoItem", { id });
    await refresh();
  }

  return {
    get groups() {
      return groups;
    },
    get lists() {
      return lists;
    },
    get selection() {
      return selection;
    },
    get items() {
      return items;
    },
    get state() {
      return state;
    },
    get error() {
      return error;
    },
    get includeDone() {
      return includeDone;
    },
    loadTree,
    loadContent,
    refresh,
    select,
    setIncludeDone,
    createItem,
    patchItem,
    toggleDone,
    deleteItem,
  };
}

export const todoStore = createTodoStore();
