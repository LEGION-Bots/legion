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
import { t } from "../i18n/index.svelte";
import { itemMenuValue, reviewPatch, smartViewQuery } from "./model";
import { todoToast } from "./toast.svelte";
import {
  COLLAPSED_STORAGE_KEY,
  parseCollapsed,
  serializeCollapsed,
  toggleCollapsed,
} from "./collapsed";
import type {
  TodoGroup,
  TodoItem,
  TodoItemInput,
  TodoItemPatch,
  TodoList,
  TodoQuery,
  TodoSmartView,
  TodoStatus,
  TodoTrashBucket,
} from "./model";

/**
 * 左树的选中项 —— **只有两种**：智能视图 / 列表。
 *
 * ⚠️ **没有 `group`**（2026-10-18 定）：**组不是可进入的实体**，
 * 它只是「一堆列表的容器」，点它只做展开/收起。
 *
 * 这个是踩过坑才定下来的：我原来让「点组 = 看板视图」，
 * 结果跟「点组 = 展开」抢同一个点击。
 * 业界（Carbon / Todoist）的答案是一致的：
 * **折叠是 accordion（同一个流里展开），视图切换是 tabs（换角度看同一批内容）——
 * 两件事不该塞进同一个元素。**
 */
export type TodoSelection =
  | { kind: "smart"; view: TodoSmartView }
  | { kind: "list"; id: string }
  /**
   * ⭐ 废纸篓是**第三种选中态**（不是列表）。
   *
   * ⚠️ 它跟「智能视图」的区别：智能视图查的是**活条目**，
   * 废纸篓查的是**桶**（另一个数据源 `trashTodoBuckets`：列表桶 + 条目桶）。
   * 所以它不能塞进 `TodoQuery` —— 那套 query 明确排除废纸篓。
   */
  | { kind: "trash" };

/**
 * ⭐ **同一个列表的两种呈现方式**。
 *
 * 判据（煊 2026-10-18）：「board 不过是 todo-list 的 board 呈现 / list 呈现，
 * 两个 view 而已」—— 所以它是**视图状态**，不是实体的一个维度。
 *
 * - `list`：按状态分段的清单（进行中 / 待办 / 已完成），适合「一条条做完」
 * - `board`：按状态分列，适合「看卡在哪」
 *
 * ⚠️ 两者吃的是**同一批 items**，不需要多一次查询。
 */
export type TodoViewMode = "list" | "board";

/** 读数据的状态 —— ⚠️ `error` 和 `empty` **不是一回事**。 */
export type LoadState = "idle" | "loading" | "ready" | "error";

function createTodoStore() {
  // ── 左树 ──
  let groups = $state<TodoGroup[]>([]);
  let lists = $state<TodoList[]>([]);

  // ── 当前选中（v9：切走再切回要回到原处）──
  let selection = $state<TodoSelection>({ kind: "smart", view: "all" });

  // ── 视图模式（list / board）—— ⭐ **所有视图共用一份**（2026-10-19 统一）──
  //
  // 曾经智能视图被强制归位成 list，理由是「跨列表分列会让人困惑」。
  // 但那是**用视图类型做判断**，一旦「智能视图 = 一个预置 query」，
  // 这个区分就不存在了 —— 两者都是同一批 todo_item，凭什么一个能切一个不能。
  // ⇒ 现在的规矩：**选了看板就一直看板**，切视图不重置。
  let viewMode = $state<TodoViewMode>("list");

  /**
   * 自动通知总开关（省 token）。
   *
   * ⚠️ 默认 `true` 跟 core 的 fail-open 一致 —— 读失败 / 还没加载时按「会通知」画，
   * 不画成「已关闭」骗人（真关了才由库里的值盖掉）。
   */
  let notifyEnabled = $state(true);

  // ── 当前内容 ──
  let items = $state<TodoItem[]>([]);
  /**
   * 废纸篓里的**桶**（v7）—— 列表桶 + 被单独扔掉的条目桶（含「未归类」）。
   *
   * ⚠️ 跟 `lists` **分开存**，不是"在 lists 里加个标记"：
   * `lists` 是左树画的活数据（废纸篓里的已被 core 过滤掉），
   * 这里是"死数据"，只有选中废纸篓时才拉。
   */
  let trashBuckets = $state<TodoTrashBucket[]>([]);
  let state = $state<LoadState>("idle");
  /** 读失败的原因 —— **如实显示**，不假装成空 */
  let error = $state<string | null>(null);

  // ── 列表视图的筛选（也是界面状态，要留在 store 里）──
  // ⚠️ 恒 true（煊 2026-12-05）：去掉了「只看未完成/显示已完成」开关，一律显示全部。
  //    done 条目靠详情里的「待审批/已通过」badge 区分，不再靠藏起来。
  //    setIncludeDone 保留只为 API 兼容（快通道夹具/测试仍走这条查询），UI 不再调它设 false。
  let includeDone = $state(true);

  // ── 列表视图四个分组的折叠状态（2026-12-06：已完成 / 已取消 可收起）──
  //
  // ⚠️ 这是**界面状态**，并且要跨会话记着 —— 所以放 store（组件卸载会丢
  //    `$state`），并且落 localStorage。
  //
  // ⚠️ 读写都包了 try/catch：隐私模式 / 无存储环境（测试、外部 viewer）下
  //    `localStorage` 会抛异常。**存储挂了只该「记不住」，不该让收起功能跟着挂。**
  //
  // ⭐ 初始值走 `parseCollapsed`，别在这里写 `$state(["done","cancelled"])`：
  //    那样「用户把所有组都点开过」（存的是 `"[]"`）会被当成「没存过」。
  function readCollapsedRaw(): string | null {
    try {
      return globalThis.localStorage?.getItem(COLLAPSED_STORAGE_KEY) ?? null;
    } catch {
      return null;
    }
  }

  let collapsedGroups = $state<TodoStatus[]>(parseCollapsed(readCollapsedRaw()));

  /** 收起 / 展开一组 —— 顺手落盘。 */
  function toggleGroupCollapsed(key: TodoStatus): void {
    collapsedGroups = toggleCollapsed(collapsedGroups, key);
    try {
      globalThis.localStorage?.setItem(COLLAPSED_STORAGE_KEY, serializeCollapsed(collapsedGroups));
    } catch {
      /* 存不进去就存不进去 —— 这一次收起的动作照常生效 */
    }
  }

  /** 载入左树（组 + 列表）。每次改动后都要刷 —— 计数会变。 */
  async function loadTree() {
    const tree = await ipc.call("listTodoTree", {});
    groups = tree.groups;
    lists = tree.lists;
  }

  /**
   * 把「选中的是谁」翻译成 query —— ⭐ **唯一的翻译点**。
   *
   * 智能视图和列表视图在这里收敛成同一个 `TodoQuery`，
   * 之后走同一条 IPC、同一样的分组、同一样的呈现。
   */
  function currentQuery(): TodoQuery {
    const sel = selection;
    if (sel.kind === "smart") return smartViewQuery(sel.view, includeDone);
    // ⚠️ trash 走另一条数据源（见 `loadContent`），这个分支**不会被用到**。
    //    但类型上必须穷尽，否则 TS 不放过 `sel.id`。
    if (sel.kind === "trash") return { includeDone };
    return { listId: sel.id, includeDone };
  }

  /** 载入当前选中项的内容。 */
  async function loadContent() {
    state = "loading";
    error = null;
    try {
      // ⚠️ 废纸篓走**另一条数据源**：它要的是"被扔掉的列表"，
      //    不是"条目"。`queryTodoItems` 明确排除废纸篓里的东西，所以不能复用它。
      if (selection.kind === "trash") {
        trashBuckets = await ipc.call("trashTodoBuckets", {});
        items = [];
        state = "ready";
        return;
      }
      items = await ipc.call("queryTodoItems", { query: currentQuery() });
      state = "ready";
    } catch (e) {
      // ⚠️ 不把 items 清空 —— 清空就等于"你还没有待办"，
      //    而事实是"这次没读到"。留着旧数据 + 显示错误横幅更诚实。
      error = e instanceof Error ? e.message : String(e);
      state = "error";
    }
  }

  /**
   * 一起刷（改动后调它）。
   *
   * ## ⭐ 为什么要有 in-flight 合并（2026-10-21）
   *
   * 现在有**两条路**会触发刷新：
   *
   * | 触发源 | 时机 |
   * |---|---|
   * | 前端自己（写操作后手动调） | 人点了界面 |
   * | ⭐ `domain:changed` 事件 | agent 通过 tool 改的（**也可能包括自己刚触发的**） |
   *
   * 两条同时来 ⇒ **两个 `refresh()` 并发** ⇒ `loadContent()` 的
   * `state = "loading"` 被跑两遍、`items` 被设置两次。
   * 用户看到的是**闪一下** —— 而这正是要避免的。
   *
   * ## 合并规则
   *
   * - 正在刷 + 又来了 ⇒ **不打并发，记一个 pending**
   * - 刷完发现有 pending ⇒ **再刷一次**（不能直接丢掉：那次可能对应更新的数据）
   *
   * ⚠️ **为什么不能只丢掉后来的请求**：
   * 第一次已经在飞的查询读的是**那一刻**的数据；如果第二次请求对应的是
   * 更新的改动，丢掉它就等于**界面停在旧数据上**，而且不会自愈。
   */
  let refreshing = false;
  let refreshPending = false;
  async function refresh() {
    if (refreshing) {
      refreshPending = true;
      return;
    }
    refreshing = true;
    try {
      do {
        refreshPending = false;
        await Promise.all([loadTree(), loadContent()]);
      } while (refreshPending);
    } finally {
      refreshing = false;
    }
  }

  /**
   * 切换选中项。
   *
   * ⚠️ **不再重置 `viewMode` / `includeDone`**（2026-10-19 改）：
   * 它们描述的是「**我要怎么看这批条目**」，跟「看的是哪批」无关。
   * 切个列表就把看板切回列表 = 用户刚选好的视角被抢走。
   */
  async function select(next: TodoSelection) {
    selection = next;
    await loadContent();
  }

  /** 切换 list / board —— **不重新拉数据**，同一批 items 换个画法。 */
  function setViewMode(mode: TodoViewMode) {
    viewMode = mode;
  }

  async function setIncludeDone(v: boolean) {
    includeDone = v;
    await loadContent();
  }

  /** 读通知总开关（onMount 调一次）。 */
  async function loadNotify() {
    notifyEnabled = await ipc.call("getTodoNotifyEnabled", {});
  }

  /** 开 / 关自动通知。先乐观更新，失败回退，别让界面说谎。 */
  async function setNotify(enabled: boolean) {
    const before = notifyEnabled;
    notifyEnabled = enabled;
    try {
      await ipc.call("setTodoNotifyEnabled", { enabled });
    } catch (e) {
      notifyEnabled = before;
      throw e;
    }
  }

  /**
   * ⭐ 用户主动摇铃叫 assignee 来看（#1474）。
   *
   * 只发 command，不做乐观更新 —— 这是副作用不是数据变更，
   * 按钮的「已响铃」状态由调用方（抽屉）自己管几秒。失败如实抛出。
   */
  async function ringBell(id: string) {
    await ipc.call("ringTodoBell", { id });
  }

  // ── 写操作 ──
  //
  // ⚠️ 每个写操作之后都 `refresh()`：计数和当前列表都要跟着变。
  //    不做乐观更新 —— 那是性能优化，现在没必要，而且错了很难查。

  async function createItem(input: TodoItemInput) {
    await ipc.call("createTodoItem", { input });
    await refresh();
  }

  /**
   * 新建列表。
   *
   * ⚠️ `groupId` 不传 ⇒ 落到「未分组」。这是 MS To Do 的行为（新列表永远出现在
   * 底部未分组区，要归组得自己拖）—— 学它就学全，别自作聪明猜「用户大概想放进当前组」。
   */
  async function createList(name: string, groupId?: string) {
    const created = await ipc.call("createTodoList", { name, groupId });
    await refresh();
    return created;
  }

  async function createGroup(name: string) {
    const created = await ipc.call("createTodoGroup", { name });
    await refresh();
    return created;
  }

  /**
   * 改名。返回 `false` = 没改成（空名字 / id 不存在）。
   *
   * ⚠️ 空名字不该报错弹窗 —— 用户点确认时名字是空的，期望就是"算了"。
   * 但**也不能写进库**（左树会多一条空白行）。
   */
  async function renameList(id: string, name: string) {
    const ok = await ipc.call("renameTodoList", { id, name });
    if (ok) await refresh();
    return ok;
  }

  async function renameGroup(id: string, name: string) {
    const ok = await ipc.call("renameTodoGroup", { id, name });
    if (ok) await refresh();
    return ok;
  }

  /**
   * 把列表移进某个组；`groupId = null` ⇒ 变成孤儿列表。
   *
   * ⚠️ 这是**事后治理**：只做归属，不做组内排序、不做右键菜单（煊 2026-10-19）。
   */
  async function moveList(id: string, groupId: string | null) {
    const ok = await ipc.call("moveTodoList", { id, groupId });
    if (ok) await refresh();
    return ok;
  }

  // ── 废纸篓 ──────────────────────────────────────────────
  //
  // ⭐ 废纸篓**不是一张表**，是个 well-known 分组（跟「工作」「生活」一样的组）。
  // 所以"删列表"只是把它的 groupId 改成 trash —— 条目一条都不死。

  /**
   * 把列表扔进废纸篓。
   *
   * ⚠️ 如果当前选中的就是它 ⇒ 回到「任务」视图。
   * 否则用户会盯着一个已经删掉的列表看（它已经不在左树里了）。
   */
  async function deleteList(id: string) {
    const ok = await ipc.call("deleteTodoList", { id });
    if (!ok) return false;
    const sel = selection;
    if (sel.kind === "list" && sel.id === id) {
      selection = { kind: "smart", view: "all" };
    }
    await refresh();
    return true;
  }

  /** 删组 = 组里列表全部变「未分组」，组本身消失。 */
  async function deleteGroup(id: string) {
    const ok = await ipc.call("deleteTodoGroup", { id });
    if (ok) await refresh();
    return ok;
  }

  /** 从废纸篓恢复（回到「未分组」）—— 列表桶走这条（整桶：名下条目一起回来）。 */
  async function restoreList(id: string) {
    const ok = await ipc.call("restoreTodoList", { id });
    if (ok) await refresh();
    return ok;
  }

  /**
   * ⭐ v7：条目**单独**进废纸篓（打 `trashedAt`）。
   *
   * ⚠️ 跟 `deleteItem`（status 翻 `cancelled`）是两件事 —— 这里不动 status：
   * 一条 done 的待办被扔进废纸篓，它仍然是 done。
   */
  async function trashItem(id: string) {
    const ok = await ipc.call("trashTodoItem", { id });
    if (ok) await refresh();
    return ok;
  }

  /** ⭐ v7：把某个桶里单独进废纸篓的条目放出来（`listId = null` ⇒ 「未归类」）。 */
  async function restoreTrashedItems(listId: string | null) {
    const n = await ipc.call("restoreTodoItems", { listId });
    if (n > 0) await refresh();
    return n;
  }

  /** 清空废纸篓（软删除；列表 + 条目）。返回标了多少样。 */
  async function emptyTrash() {
    const n = await ipc.call("emptyTodoTrash", {});
    await refresh();
    return n;
  }

  async function patchItem(id: string, patch: TodoItemPatch) {
    await ipc.call("updateTodoItem", { id, patch });
    await refresh();
  }

  // ════════════ 详情抽屉（v13）════════════
  //
  // ⚠️ 打开的详情**记的是 id 不是对象**：写操作之后 `refresh()` 会换掉整个
  // `items` 数组，记对象就会拿到一份过期的快照（改完笔记，抽屉里还是旧的）。

  let openedId = $state<string | null>(null);

  /**
   * 当前打开的那条（从最新的 `items` 里查）。
   *
   * ⚠️ 查不到就返回 null —— 用户可能在抽屉开着时把这条删了 / 切走了。
   * 那种情况下抽屉应该自己关掉（用 `$effect` 收尾，别让界面停在半截状态）。
   */
  const openedItem = $derived(
    openedId === null ? null : (items.find((i) => i.id === openedId) ?? null),
  );

  function openItem(item: TodoItem) {
    openedId = item.id;
  }

  function closeItem() {
    openedId = null;
  }

  /**
   * 给抽屉里那条追加一条笔记。
   *
   * ⚠️ `author` 传什么都会被壳覆盖成 `"user"`（`todo_cmds.rs`）——
   * 这里传 `"user"` 只是为了让契约完整、也为了快通道的 mock 跟真壳一致。
   */
  async function addNote(itemId: string, body: string) {
    if (body.trim() === "") return;
    await patchItem(itemId, { addNote: { body, author: "user" } });
  }

  /** 勾选/取消勾选（最常用的一个动作，单独给个语义化的名字）。 */
  /**
   * 勾上「完成」。
   *
   * ⚠️ **单向的**（煊 2026-12-07 派单：「todo item 如果已完成 不允许用户通过 ui 修改状态，
   *    用户可能会误触 左边的圆圈改成了 pending」）。
   *
   * 原来这里叫 `toggleDone`，是一颗裸的双向开关：done 点一下立刻变 pending，
   * 而 `completedAt` / `approvedAt` 都还在 —— 界面上看就是「做好了的东西被悄悄扔回待办」，
   * 而且**一次误触**就够了。
   *
   * 退回的唯一入口是抽屉里的「打回」：要写理由、回 doing、留一条笔记 ——
   * 「误触」和「决定退回」的区别，正好就是「点一下」和「写一句为什么」的区别。
   *
   * ⚠️ 守门放在 store 而不是只靠按钮 `disabled`：组件那层只是提示，
   *    键盘 / 将来的别的调用点都绕得过去（入口层校验的老原则）。
   * ⚠️ 名字从 `toggleDone` 改成 `markDone` —— 叫 toggle 的东西让人以为还能双向，
   *    下一个人照着名字写调用就会撞上这个 no-op。
   */
  async function markDone(item: TodoItem) {
    if (item.status === "done") return;
    await patchItem(item.id, { status: "done" });
  }

  /**
   * 审批 done 条目：通过 / 打回（#1362）。
   *
   * ⚠️ **通过允许空理由**（煊 2026-12-07，派单原文「输入框是空的就直接发送 [通过]」）。
   *    空的时候 `reviewPatch` 不写 note，只打 `approved: true` —— 所以这里
   *    **只对打回**守门，不能继续拿 `trimmed === ""` 一刀切。
   * ⚠️ **打回必须写理由**：空打回 = 把条目静默扔回 doing，做的人不知道要改什么。
   *    这是**入口层校验**（组件里的 disabled 只是提示，可绕过）。
   * patch 形状由 `reviewPatch` 纯函数定，这里只做策略判断 + 调 IPC。
   */
  async function review(id: string, kind: "approve" | "reject", body: string) {
    const trimmed = body.trim();
    if (kind === "reject" && trimmed === "") return;
    // ⭐ 审计标签走 i18n：中文 `[通过]` / 英文 `[Approve]`，纯函数只负责拼
    const labels = { approve: t().todo.drawer.approve, reject: t().todo.drawer.reject };
    await patchItem(id, reviewPatch(kind, trimmed, labels));
  }

  /**
   * 打星 / 取消打星。
   *
   * ⚠️ 后端一直支持（`TodoItemPatch.starred`），缺的一直是**入口** ——
   * 之前 `starred` 只在界面上被读（画个 ★），从来没被写。
   * 所以「重要」那个智能视图在界面上等于空壳：没有一条能被标成重要。
   *
   * ⚠️ 用 `!item.starred` 而不是写死 `true` —— 同一个按钮管开也管关。
   */
  async function toggleStar(item: TodoItem) {
    await patchItem(item.id, { starred: !item.starred });
  }

  async function deleteItem(id: string) {
    await ipc.call("deleteTodoItem", { id });
    await refresh();
  }

  /**
   * 把**一条待办**挪到另一个列表 —— **唯一入口**：
   *   · 条目右键菜单的「移动到 ▸」（`TodoPanel.itemMenuTo`）
   *   · 详情抽屉里「列表」那一行的下拉（`TodoDrawer`，煊 2026-12-15 派单）
   *
   * ## 跟 `moveList` 不是同一件事
   *
   * | | 动的是 | 存进哪 |
   * |---|---|---|
   * | `moveList` | **列表**的归属分组 | `moveTodoList`（`group_id`） |
   * | `moveItemToList` | **条目**的归属列表 | `patchItem` → `listId`（`list_id`） |
   *
   * ## ⚠️ 空串不是 null
   *
   * `patchItem` 的契约是「`undefined` = 不改，空串 = 清空」（serde 把 null/undefined
   * 都当 `None`）。所以「移到无列表」必须传 `""`，传 `null` 会变成"什么都不发生"——
   * 而这种失效**没有任何报错**，只看到点了没反应。
   * 转换只走 `itemMenuValue` / `listIdFromMenuValue`（一对互逆函数，model.ts 里有单测）。
   *
   * ## ⚠️ 撤销必须存"原值"而不是"上一跳"
   *
   * `from` 在动手**之前**取。移完之后 `item` 对象可能已经被 `refresh()` 换掉
   * （而且它很可能已经不在当前视图里了）—— 拿它算回去就等于拿一份过期快照反推。
   *
   * ## ⚠️ 提示由这里弹，错误**抛回给调用方**
   *
   * 「已移到 X · 撤销」是同一个动作的同一句提示（`todoToast`，TodoPanel 渲染）——
   * 两个入口各写一句台词，迟早一边改了一边没改。
   * 写失败则**不吞**：面板写自己的 `writeError`，抽屉写自己的 `listError`。
   */
  async function moveItemToList(item: TodoItem, listId: string | null) {
    const from = item.listId ?? null;
    // 已经是这个列表了 ⇒ 不是错误，只是没事可做（菜单里那一项本来就带着勾）
    if (from === listId) {
      return;
    }
    const targetName = listId === null ? null : (lists.find((l) => l.id === listId)?.name ?? null);
    await patchItem(item.id, { listId: itemMenuValue(listId) });
    todoToast.show(
      targetName === null ? t().todo.move.out : t().todo.move.to(targetName),
      () => patchItem(item.id, { listId: itemMenuValue(from) }),
    );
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
    get trashBuckets() {
      return trashBuckets;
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
    get notifyEnabled() {
      return notifyEnabled;
    },
    loadNotify,
    setNotify,
    ringBell,
    get collapsedGroups() {
      return collapsedGroups;
    },
    /** 这一组现在收起了吗 —— 模板直接问，别各自 `includes` 一遍 */
    isGroupCollapsed(key: TodoStatus): boolean {
      return collapsedGroups.includes(key);
    },
    toggleGroupCollapsed,
    get viewMode() {
      return viewMode;
    },
    loadTree,
    loadContent,
    refresh,
    select,
    setViewMode,
    setIncludeDone,
    createItem,
    createList,
    createGroup,
    renameList,
    renameGroup,
    moveList,
    deleteList,
    deleteGroup,
    restoreList,
    trashItem,
    restoreTrashedItems,
    emptyTrash,
    patchItem,
    markDone,
    review,
    toggleStar,
    deleteItem,
    moveItemToList,
    // ── 详情抽屉 ──
    get openedItem() {
      return openedItem;
    },
    openItem,
    closeItem,
    addNote,
  };
}

export const todoStore = createTodoStore();
