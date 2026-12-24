/**
 * Todo 的 mock 后端 —— **快通道的假实现**。
 *
 * ## 为什么不只是静态夹具
 *
 * 静态夹具验不了「点了新建出现一条」。所以这里是一个**有内存状态的假实现**。
 *
 * ⚠️ 但它**不是模拟器**（AGENTS.md §2.1 明令禁止的那种）：
 * | 模拟器（禁止） | 这个（允许） |
 * |---|---|
 * | 靠 timer / 随机自己长 | **只在你操作时变** |
 * | 同样的输入，结果看运气 | **确定性**：同样的操作序列 ⇒ 同样结果 |
 * | 想看某个状态得碰运气 | 直接 `?todo=empty|filled|error` 切场景 |
 *
 * ## 跟 Rust 的一致性
 *
 * ⚠️ 这里的规则必须跟 `legion-core/src/todo.rs` 一致：
 * - `done` 时填 `completedAt`，改回来清掉
 * - 删 list **不删 item**（item 变孤儿，`listId = null`）
 * - 删 group 不删 list（`groupId = null`）
 * - `openCount` 是算的，不是存的
 *
 * 跨语言没法共享字面量，只能靠注释纪律 + review。
 *
 * ⚠️ 本文件已登记在 `scripts/check-i18n.mjs` 的 `EXEMPT_FILES` 里 ——
 * 这是**夹具数据**（假的任务内容），跟 `fixtures.ts` 里的对话内容同性质。
 * 真 UI 文案在消息表里（`TodoPanel.svelte` 没有豁免，走 `t()`）。
 */

import type {
  DeleteTodoOutcome,
  TodoGroup,
  TodoItem,
  TodoItemInput,
  TodoItemPatch,
  TodoList,
  TodoQuery,
  TodoTrashBucket,
} from "../todo/model";
// ⭐ 宣传片演示夹具（`?promo=1`，2026-12-19）—— 见 `../ipc/promo-fixture.ts` 的 `promoTodo()`。
import { promoActive, promoTodo } from "../ipc/promo-fixture";

/** 场景：空 / 有内容 / 读不到。`?todo=empty` 等。 */
export type TodoScenario = "filled" | "empty" | "error";

function readScenario(): TodoScenario {
  if (typeof location === "undefined") return "filled";
  const q = new URLSearchParams(location.search).get("todo");
  return q === "empty" || q === "error" || q === "filled" ? q : "filled";
}

let seq = 0;
const nid = (p: string) => `${p}-${++seq}`;

/** 现在（RFC3339，UTC —— 跟 Rust 侧一致）。 */
const nowIso = () => new Date().toISOString().replace(/\.\d{3}Z$/, "Z");

type State = {
  groups: TodoGroup[];
  lists: TodoList[];
  items: TodoItem[];
  /**
   * 被「清空废纸篓」软删除的列表 id。
   *
   * ⚠️ **list 对象本身留在 `lists` 里不动** —— 这才是"软删除"的意思：
   * 数据还在，只是谁都不显示。跟 core 的 `deleted_at` 对齐。
   */
  deletedListIds: Set<string>;
  /**
   * ⭐ v7：**条目单独**进废纸篓（`trashed_at`）的 id。
   *
   * ⚠️ 跟 `deletedListIds` 同一条纪律：条目对象本身留在 `items` 里不动 ——
   * 数据还在，只是谁都不显示。
   */
  trashedItemIds: Set<string>;
  /** 被「清空废纸篓」软删除的条目 id（`deleted_at`）。 */
  deletedItemIds: Set<string>;
  /** todo 自动通知总开关（省 token）。mock 里默认开，跟 core 的 fail-open 一致。 */
  notifyEnabled: boolean;
};

/**
 * 废纸篓组的固定 id —— ⚠️ 跟 `legion-core` 的 `TRASH_GROUP_ID` **必须一致**。
 *
 * 它是 well-known 组：不靠名字匹配（名字会翻译/改名），靠 id。
 */
export const TRASH_GROUP_ID = "trash";

function seed(scenario: TodoScenario): State {
  // ⭐ 宣传片夹具（`?promo=1`）：默认的「有内容」换成那套演示数据（带 `?todo=empty/error` 时照旧）。
  if (scenario === "filled" && promoActive()) return promoSeed();

  if (scenario === "empty")
    return {
      groups: [],
      lists: [],
      items: [],
      deletedListIds: new Set(),
      trashedItemIds: new Set(),
      deletedItemIds: new Set(),
      notifyEnabled: true,
    };

  const t = (d: number) => {
    const dt = new Date(Date.now() + d * 86_400_000);
    return dt.toISOString().replace(/\.\d{3}Z$/, "Z");
  };

  const gWork: TodoGroup = { id: "g-work", name: "工作", sortOrder: 0, createdAt: t(-30) };
  const gLife: TodoGroup = { id: "g-life", name: "生活", sortOrder: 1, createdAt: t(-20) };

  const lDesign: TodoList = {
    id: "l-design",
    name: "产品设计",
    groupId: gWork.id,
    sortOrder: 0,
    createdAt: t(-30),
    openCount: 0,
  };
  const lDev: TodoList = {
    id: "l-dev",
    name: "开发",
    groupId: gWork.id,
    sortOrder: 1,
    createdAt: t(-28),
    openCount: 0,
  };
  const lHome: TodoList = {
    id: "l-home",
    name: "家里",
    groupId: gLife.id,
    sortOrder: 0,
    createdAt: t(-12),
    openCount: 0,
  };

  // ⭐ 部门白板右栏（P7）投射的那张列表 —— id 必须跟 `board/mock.ts` 的
  //    `section.todoListId` 对上（真壳里是建部门时同事务建的那张同名列表）
  const lRd: TodoList = {
    id: "list_rd",
    name: "研发部",
    groupId: gWork.id,
    sortOrder: 2,
    createdAt: t(-1),
    openCount: 0,
  };

  const it = (
    id: string,
    content: string,
    listId: string | null,
    extra: Partial<TodoItem> = {},
  ): TodoItem => ({
    id,
    listId,
    content,
    notes: [],
    tags: [],
    status: "pending",
    starred: false,
    assignee: null,
    dueAt: null,
    myDayAt: null,
    completedAt: null,
    approvedAt: null,
    createdBy: "user",
    createdAt: t(-3),
    updatedAt: t(-3),
    sortOrder: 0,
    ...extra,
  });

  const items: TodoItem[] = [
    it("i1", "把 v10 待办设计稿过一遍", lDesign.id, {
      status: "doing",
      assignee: "agent:adai",
    }),
    // ⭐ 夹具要带 tags —— 否则「标签换行」「标签和日期抢位」这些在快通道里看不见
    it("i2", "持久化层文档补 SQLite 选型理由", lDesign.id, {
      assignee: "agent:adai",
      createdBy: "agent:adai",
      tags: ["文档", "sqlite", "选型"],
      // ⚠️ 夹具要同时有「agent 写的」和「我写的」笔记 ——
      //    否则竖条的颜色区分在快通道里根本看不见（只能看到一种颜色）
      notes: [
        {
          id: "n1",
          itemId: "i2",
          body: "查了 SQLite 官方文档，WAL 模式下读写不互斥，适合我们的场景。",
          author: "agent:adai",
          createdAt: t(-26),
          sortOrder: 0,
        },
        {
          id: "n2",
          itemId: "i2",
          body: "补一条：**迁移永不删列**，老版本 SQLite 迁不动就是用户库打不开。",
          author: "user",
          createdAt: t(-20),
          sortOrder: 1,
        },
      ],
    }),
    it("i3", "检查 todo 表的外键级联会不会误删", lDesign.id, {
      starred: true,
      dueAt: t(2),
      tags: ["危险操作", "外键"],
    }),
    it("i4", "把 v9 平台模块设计稿落 webui", lDesign.id, {
      status: "done",
      completedAt: t(-1),
    }),
    it("i5", "给 ten 回邮件说埋点端点的事", lDev.id, { dueAt: t(-1) }),
    it("i6", "整理 v6 架构图的四个待定项", lDev.id, {
      assignee: "agent:adai",
      // ⚠️ 故意打很多 —— 验「标签换行时日期还留在右上」
      tags: ["架构", "待定项", "架构图", "滚动责任", "左树", "对齐", "规范", "回归", "像素级", "实测"],
    }),
    // ⭐ 两条 done —— 一条待审批、一条已通过，好让快通道同时看到两种 badge
    it("i7", "持久化层 paths + db 实现", lDev.id, {
      status: "done",
      completedAt: t(-2),
      approvedAt: t(-1),
    }),
    it("i8", "买猫粮", lHome.id),
    // ⭐ 孤儿 item：没有列表 —— 必须能在「任务」视图里找到
    it("i9", "这条没有列表（孤儿）", null, { starred: true }),
    // ⭐ 已取消的 —— **夹具必须带这个状态**，否则「看全部时画不出 cancelled」这个 bug
    //    在快通道里永远看不见（好看的假数据会把问题藏起来，2026-10-19 补）
    it("i10", "这条被取消了（软删除）", lHome.id, { status: "cancelled" }),
    // ⭐ 部门白板右栏（P7）的夹具 —— 四态各一条，快通道里能把分组 / 勾选 / 淡色都看见
    it("ir1", "把部门白板右栏的 todo 投射接上", lRd.id, {
      status: "doing",
      assignee: "agent:er",
      dueAt: t(1),
    }),
    it("ir2", "给右栏补一条快通道夹具", lRd.id, {
      assignee: "user",
      notes: [
        {
          id: "nr1",
          itemId: "ir2",
          body: "带一条笔记，验右栏的笔记计数。",
          author: "user",
          createdAt: t(-1),
          sortOrder: 0,
        },
      ],
    }),
    it("ir3", "核对部门列表的 openCount 对不对", lRd.id, {
      status: "done",
      completedAt: t(-1),
      approvedAt: t(-1),
    }),
    it("ir4", "这条不做了（取消）", lRd.id, { status: "cancelled" }),
  ];

  const state: State = {
    groups: [gWork, gLife],
    lists: [lDesign, lDev, lHome, lRd],
    items,
    deletedListIds: new Set(),
    trashedItemIds: new Set(),
    deletedItemIds: new Set(),
    notifyEnabled: true,
  };
  recomputeCounts(state);
  return state;
}

/**
 * 标签规范化：去空白、去空串、去重（保留输入顺序）。
 *
 * ⚠️ 跟 Rust 的 `normalize_tags` **必须一致** —— 否则快通道里看着对、
 * 慢通道里变成另一个样子（这是跨语言共享不了的代价，只能靠注释纪律）。
 *
 * 不做大小写归一：`Rust` 和 `rust` 要不要合并是用户的语义，平台猜错更烦人。
 */
function normalizeTags(raw: string[]): string[] {
  const out: string[] = [];
  for (const t of raw) {
    const s = t.trim();
    if (s === "" || out.includes(s)) continue;
    out.push(s);
  }
  return out;
}

/**
 * `openCount` 是**算出来的**（跟 Rust 一致：不是字段）。
 *
 * ⚠️ 「未完成」= `pending` + `doing` —— 有 agent 在做的那条也是没做完的。
 * 只算 pending 会让左树数字比实际少（跟 Rust 侧同一个 bug，两边一起改）。
 */
function recomputeCounts(s: State) {
  for (const l of s.lists) {
    l.openCount = s.items.filter(
      (i) =>
        i.listId === l.id &&
        (i.status === "pending" || i.status === "doing") &&
        // ⚠️ v7：被单独扔进废纸篓 / 被清空的条目不算未完成（跟 core 一致）
        !s.trashedItemIds.has(i.id) &&
        !s.deletedItemIds.has(i.id),
    ).length;
  }
}

/**
 * 宣传片夹具（`?promo=1`）的待办种子 —— 数据在 `../ipc/promo-fixture.ts::promoTodo()`。
 *
 * ⚠️ `openCount` 不采用种子里的值（那里面全是 0）—— 统一过一遍 `recomputeCounts`，
 *    跟默认种子同一条路（「计数是算的」）。
 */
function promoSeed(): State {
  const p = promoTodo();
  const s: State = {
    groups: p.groups,
    lists: p.lists,
    items: p.items,
    deletedListIds: new Set(),
    trashedItemIds: new Set(),
    deletedItemIds: new Set(),
    notifyEnabled: true,
  };
  recomputeCounts(s);
  return s;
}

let state: State = seed(readScenario());

/** 测试 / 场景切换用：把状态重置回某个场景。 */
export function resetTodoMock(scenario: TodoScenario = "filled") {
  state = seed(scenario);
}

/** 断言用：拿到当前状态（只读拷贝）。 */
export function todoMockState(): State {
  return {
    groups: state.groups.map((g) => ({ ...g })),
    lists: state.lists.map((l) => ({ ...l })),
    items: state.items.map((i) => ({ ...i })),
    deletedListIds: new Set(state.deletedListIds),
    trashedItemIds: new Set(state.trashedItemIds),
    deletedItemIds: new Set(state.deletedItemIds),
    notifyEnabled: state.notifyEnabled,
  };
}

const assertReadable = () => {
  if (readScenario() === "error") {
    // ⚠️ 抛错而不是返回空 —— "读不到"和"空"是两件事
    throw new Error("unable to open database file（mock 错误态）");
  }
};

/**
 * ⭐ mock 的 query —— **照着 core 的 `query_items` 实现**，包括排序。
 *
 * ⚠️ 这里曾经按视图分别写（`all` 只取 pending、`includeDone` 时剔掉 cancelled）——
 * 跟真实现一起漂出了同样的两个 bug。现在一份逻辑，跟 Rust 那边一一对应。
 *
 * ⚠️ **mock 的职责是"形状对"，不是"行为永远对"** ——
 * 真实行为最终以 `cargo test -p legion-core` 为准（那边有 28 条测试）。
 */
/** 某个列表是不是"看不见"（进了废纸篓 or 被清空废纸篓软删除）。 */
function isHiddenList(listId: string | null): boolean {
  if (listId === null) return false; // 孤儿条目不是"被删的"，是"没归属的"
  const l = state.lists.find((x) => x.id === listId);
  if (!l) return false;
  return l.groupId === TRASH_GROUP_ID || state.deletedListIds.has(l.id);
}

function queryItems(q: TodoQuery): TodoItem[] {
  return state.items
    // ⭐ 跟 core 的 `query_items` 一致：废纸篓里的条目一律查不出来。
    //    ⚠️ 孤儿条目（listId = null）不受影响 —— `isHiddenList(null)` 返回 false。
    .filter((i) => !isHiddenList(i.listId))
    // ⭐ v7：条目自己被单独扔进废纸篓 / 被清空（`trashed_at` / `deleted_at`）
    .filter((i) => !state.trashedItemIds.has(i.id) && !state.deletedItemIds.has(i.id))
    .filter((i) => (q.listId === undefined ? true : i.listId === q.listId))
    .filter((i) => (q.starred === undefined ? true : i.starred === q.starred))
    .filter((i) => (q.hasDue === undefined ? true : (i.dueAt !== null) === q.hasDue))
    .filter((i) => (q.assigned === undefined ? true : (i.assignee !== null) === q.assigned))
    // 跟 core 一致：不 include_done 时只挡 done/cancelled，**doing 要留着**
    .filter((i) => (q.includeDone ? true : i.status === "pending" || i.status === "doing"))
    // 排序一律 created_at DESC（跟 core 一致）
    .sort((a, b) => b.createdAt.localeCompare(a.createdAt))
    // ⭐ 读时 join —— **放在过滤之后**，跟 core 一样（`attach_children` 也只处理已经选出来的）
    .map(withListNames);
}

/**
 * 给条目补上 `listName` / `groupName` —— 跟 core 的 `todo.rs` 里
 * 「list_name / group_name（读时 join，不落库）」同一条纪律。
 *
 * ## ⚠️ 为什么必须补（2026-12-07）
 *
 * 抽屉要显示「所属列表」时才发现：mock 从来没 join 过这两个字段，于是
 * **快通道里永远显示「无列表」**，而真机上正常。
 *
 * 这不是小坑：mock 与 core 不同形 ⇒ 快通道对**一整类 bug 系统性失明**，
 * 而且失明的方向是「看起来像坏了」（本该有名字的位置写着「无列表」），
 * 验收的人只会以为功能没做。
 *
 * ## 跟 core 逐条对齐的语义
 *
 * | 情况 | core | 这里 |
 * |---|---|---|
 * | 孤儿条目（`listId = null`） | 保持 `None` | `null` |
 * | `listId` 指向一个查不到的列表 | 保持 `None`（`list_name.get` 落到 None） | `null` |
 * | 列表在废纸篓里 | **照样补名字**（职责只是「能查到就补」） | 照样补 |
 * | 列表有 group | 补 `group_name` | 同样 |
 *
 * ⚠️ 只挂在 `queryTodoItems` 上，**不**挂 `updateTodoItem` 的返回值 —— 后者跟 core
 *    一样是「原始条目」（`todo.rs` 的 create/update 不 attach），前端写完会 `refresh()`
 *    重新查一次，名字自然就回来了。
 */
function withListNames(i: TodoItem): TodoItem {
  if (!i.listId) return { ...i, listName: null, groupName: null };
  const l = state.lists.find((x) => x.id === i.listId);
  if (!l) return { ...i, listName: null, groupName: null };
  const g = l.groupId ? state.groups.find((x) => x.id === l.groupId) : null;
  return { ...i, listName: l.name, groupName: g?.name ?? null };
}

// ───────────────────── 处理器 ─────────────────────

export const todoMockHandlers = {
  listTodoTree: async () => {
    assertReadable();
    recomputeCounts(state);
    return {
      // ⚠️ 两个条件跟 core 的 `lists()` 一致：
      //   进废纸篓的、被软删除的，**都不出现在左树里**
      groups: state.groups.filter((g) => g.id !== TRASH_GROUP_ID).map((g) => ({ ...g })),
      lists: state.lists
        .filter((l) => l.groupId !== TRASH_GROUP_ID && !state.deletedListIds.has(l.id))
        .map((l) => ({ ...l })),
    };
  },

  /** ⭐ 唯一的读入口 —— 智能视图和列表视图都走它。 */
  queryTodoItems: async ({ query }: { query: TodoQuery }) => {
    assertReadable();
    return queryItems(query).map((i) => ({ ...i }));
  },

  renameTodoList: async ({ id, name }: { id: string; name: string }) => {
    assertReadable();
    const trimmed = name.trim();
    // ⚠️ 跟 core 一致：空名字**不写库**（否则左树多一条认不出的空白行）
    if (!trimmed) return false;
    const l = state.lists.find((x) => x.id === id);
    if (!l) return false;
    l.name = trimmed;
    return true;
  },

  renameTodoGroup: async ({ id, name }: { id: string; name: string }) => {
    assertReadable();
    const trimmed = name.trim();
    if (!trimmed) return false;
    const g = state.groups.find((x) => x.id === id);
    if (!g) return false;
    g.name = trimmed;
    return true;
  },

  moveTodoList: async ({ id, groupId }: { id: string; groupId: string | null }) => {
    assertReadable();
    const l = state.lists.find((x) => x.id === id);
    if (!l) return false;
    l.groupId = groupId;
    // 跟 core 一致：移到目标组后取组内 max+1，避免 sortOrder 撞号
    const inTarget = state.lists.filter((x) => x.groupId === groupId && x.id !== id);
    l.sortOrder = inTarget.length;
    return true;
  },

  createTodoGroup: async ({ name }: { name: string }) => {
    // ⚠️ 写操作也要走 assertReadable：数据库坏了读写**都会失败**，
    //    只在读上模拟错误 ⇒ 界面的写失败路径永远测不到（2026-10-19 补）
    assertReadable();
    const g: TodoGroup = { id: nid("g"), name, sortOrder: state.groups.length, createdAt: nowIso() };
    state.groups.push(g);
    return { ...g };
  },

  createTodoList: async ({ name, groupId }: { name: string; groupId?: string }) => {
    assertReadable();
    const l: TodoList = {
      id: nid("l"),
      name,
      groupId: groupId && groupId.length > 0 ? groupId : null,
      sortOrder: state.lists.filter((x) => x.groupId === (groupId ?? null)).length,
      createdAt: nowIso(),
      openCount: 0,
    };
    state.lists.push(l);
    return { ...l };
  },

  createTodoItem: async ({ input }: { input: TodoItemInput }) => {
    assertReadable();
    const ts = nowIso();
    const it: TodoItem = {
      id: nid("i"),
      listId: input.listId && input.listId.length > 0 ? input.listId : null,
      content: input.content,
      notes: [],
      tags: normalizeTags(input.tags ?? []),
      status: "pending",
      starred: input.starred ?? false,
      assignee: input.assignee && input.assignee.length > 0 ? input.assignee : null,
      dueAt: input.dueAt && input.dueAt.length > 0 ? input.dueAt : null,
      myDayAt: null,
      completedAt: null,
      approvedAt: null,
      createdBy: input.createdBy && input.createdBy.length > 0 ? input.createdBy : "user",
      createdAt: ts,
      updatedAt: ts,
      sortOrder: 0,
    };

    // ⚠️ 跟 Rust 一致：初始正文落成**第一条**笔记，空串不落
    if (input.note && input.note.trim() !== "") {
      it.notes = [
        {
          id: nid("n"),
          itemId: it.id,
          body: input.note,
          // ⚠️ 跟 Rust 一致：首条正文的作者 = 创建者
          author: it.createdBy,
          createdAt: ts,
          sortOrder: 0,
        },
      ];
    }

    state.items.push(it);
    recomputeCounts(state);
    return { ...it, notes: it.notes.map((n) => ({ ...n })) };
  },

  updateTodoItem: async ({ id, patch }: { id: string; patch: TodoItemPatch }) => {
    const cur = state.items.find((i) => i.id === id);
    if (!cur) return null;

    if (patch.content !== undefined) cur.content = patch.content;

    // ── 笔记三个动作（⚠️ 跟 Rust 一致：空正文不写）──
    if (patch.addNote !== undefined && patch.addNote.body.trim() !== "") {
      const nextOrder = cur.notes.reduce((m, n) => Math.max(m, n.sortOrder), -1) + 1;
      cur.notes = [
        ...cur.notes,
        {
          id: nid("n"),
          itemId: cur.id,
          body: patch.addNote.body,
          // ⚠️ 跟壳一致：mock 里也强制 "user"（webview 的调用方只可能是人类）
          author: "user",
          createdAt: nowIso(),
          sortOrder: nextOrder,
        },
      ];
    }
    if (patch.updateNote !== undefined && patch.updateNote.body.trim() !== "") {
      const target = cur.notes.find((n) => n.id === patch.updateNote!.id);
      if (target) target.body = patch.updateNote.body;
    }
    if (patch.deleteNote !== undefined) {
      cur.notes = cur.notes.filter((n) => n.id !== patch.deleteNote);
    }

    // ── 标签全量替换 ──
    if (patch.tags !== undefined) cur.tags = normalizeTags(patch.tags);

    if (patch.starred !== undefined) cur.starred = patch.starred;
    if (patch.assignee !== undefined) cur.assignee = patch.assignee || null;
    if (patch.dueAt !== undefined) cur.dueAt = patch.dueAt || null;
    if (patch.listId !== undefined) cur.listId = patch.listId || null;
    if (patch.status !== undefined) {
      cur.status = patch.status;
      // ⚠️ 跟 Rust 一致：done 自动填，改回来清掉
      cur.completedAt =
        patch.status === "done" ? (cur.completedAt ?? nowIso()) : null;
      // ⚠️ 跟 Rust 一致：离开 done ⇒ 审批标记作废（打回一次 patch 就够）
      if (patch.status !== "done") cur.approvedAt = null;
    }
    // 审批：布尔 → 时间戳（跟 Rust 仓储同一纪律，模型不传时间戳）
    if (patch.approved !== undefined) {
      cur.approvedAt = patch.approved
        ? (cur.approvedAt ?? nowIso())
        : null;
    }
    cur.updatedAt = nowIso();
    recomputeCounts(state);
    // ⚠️ 深拷贝 notes —— 假数据也要守住「调用方拿到的是快照」
    return { ...cur, notes: cur.notes.map((n) => ({ ...n })), tags: [...cur.tags] };
  },

  /**
   * 删条目 = **软删**（跟 core 的 `delete_item` 一致）：把状态置 `cancelled`，
   * 条目**留在 items 里**。
   *
   * ## 2026-12-03 改的
   *
   * 之前这里是 `state.items.filter(...)` —— 真抹掉，跟当时 core 的
   * `DELETE FROM todo_item` 一致。现在 core 改软删了，这边**必须同步**，
   * 否则快通道里「删了就没了」、真环境里「删了还在已取消组」——
   * 两边看起来都对，只是不是同一件事。
   *
   * ⚠️ 返回**三态**：`notFound` 和 `notOwner` 必须分得开。
   * 这里永远给 `deleted` / `notFound` —— 快通道扮演的是**界面**（人），
   * 人是全权的；`notOwner` 只在 agent 工具那条路上才有。
   */
  deleteTodoItem: async ({ id }: { id: string }): Promise<DeleteTodoOutcome> => {
    const cur = state.items.find((i) => i.id === id);
    if (!cur) return { kind: "notFound" };
    cur.status = "cancelled";
    // ⚠️ 跟 Rust 一致：cancelled 不带完成时间 / 审批标记
    cur.completedAt = null;
    cur.approvedAt = null;
    cur.updatedAt = nowIso();
    recomputeCounts(state);
    return { kind: "deleted" };
  },

  /**
   * 删列表 = **扔进废纸篓组**（跟 core 的 `delete_list` 一致）。
   *
   * ⚠️ 条目不删、`listId` 也不改 —— 只是这个 list 现在归 trash 组，
   *    于是 `queryItems` 不再返回它的条目。
   */
  deleteTodoList: async ({ id }: { id: string }) => {
    const l = state.lists.find((x) => x.id === id);
    if (!l) return false;
    l.groupId = TRASH_GROUP_ID;
    recomputeCounts(state);
    return true;
  },

  restoreTodoList: async ({ id }: { id: string }) => {
    const l = state.lists.find((x) => x.id === id && x.groupId === TRASH_GROUP_ID);
    if (!l) return false;
    // 恢复到「未分组」（不猜原来的组 —— 那个组可能已经没了）
    l.groupId = null;
    // ⚠️ v7：跟 core 的 restore_list 一致 —— 名下被单独扔过（trashed）的条目一起放出来
    for (const i of state.items) {
      if (i.listId === id) state.trashedItemIds.delete(i.id);
    }
    recomputeCounts(state);
    return true;
  },

  deleteTodoGroup: async ({ id }: { id: string }) => {
    // ⚠️ 废纸篓组不许删（跟 core 一致）
    if (id === TRASH_GROUP_ID) return false;
    const before = state.groups.length;
    state.groups = state.groups.filter((g) => g.id !== id);
    if (state.groups.length === before) return false;
    // ⚠️ 列表不删，只变"没组"（MS To Do：删容器不该毁内容）
    for (const l of state.lists) if (l.groupId === id) l.groupId = null;
    return true;
  },

  /**
   * ⭐ v7：废纸篓里的**桶** —— 照着 core 的 `trash_buckets` 实现。
   *
   * 两种来源：列表桶（`listInTrash = true`）+ 活列表里被单独扔掉的条目（按 listId 分桶，
   * `listId = null` 是「未归类」）。顺序：列表桶 → 按名字的条目桶 → 未归类垫底。
   */
  trashTodoBuckets: async (): Promise<TodoTrashBucket[]> => {
    assertReadable();
    const out: TodoTrashBucket[] = [];

    // ① 列表桶
    for (const l of state.lists.filter(
      (l) => l.groupId === TRASH_GROUP_ID && !state.deletedListIds.has(l.id),
    )) {
      const items = state.items
        .filter((i) => i.listId === l.id && !state.deletedItemIds.has(i.id))
        .sort((a, b) => b.createdAt.localeCompare(a.createdAt))
        .map(withListNames);
      out.push({ listId: l.id, name: l.name, listInTrash: true, items });
    }

    // ② 条目桶
    const itemOnly = state.items
      .filter((i) => state.trashedItemIds.has(i.id) && !state.deletedItemIds.has(i.id))
      .filter((i) => !isHiddenList(i.listId))
      .sort((a, b) => b.createdAt.localeCompare(a.createdAt));
    const byList = new Map<string | null, TodoItem[]>();
    for (const i of itemOnly) {
      const k = i.listId;
      const arr = byList.get(k);
      if (arr) arr.push(i);
      else byList.set(k, [i]);
    }
    const nameOf = (k: string | null): string => {
      if (k === null) return "";
      return state.lists.find((l) => l.id === k)?.name ?? "";
    };
    const keys = [...byList.keys()].sort((a, b) => {
      if (a === null) return 1;
      if (b === null) return -1;
      return nameOf(a).localeCompare(nameOf(b)) || a.localeCompare(b);
    });
    for (const k of keys) {
      out.push({
        listId: k,
        name: k === null ? null : nameOf(k),
        listInTrash: false,
        items: (byList.get(k) ?? []).map(withListNames),
      });
    }
    return out;
  },

  /** ⭐ v7：条目**单独**进废纸篓 —— 不动 status（跟 core 的 `trash_item` 一致）。 */
  trashTodoItem: async ({ id }: { id: string }): Promise<boolean> => {
    const it = state.items.find((i) => i.id === id);
    if (!it) return false;
    if (state.trashedItemIds.has(id) || state.deletedItemIds.has(id)) return false;
    state.trashedItemIds.add(id);
    recomputeCounts(state);
    return true;
  },

  /** ⭐ v7：把某个桶里单独进废纸篓的条目放出来（清 `trashedAt`）。 */
  restoreTodoItems: async ({ listId }: { listId: string | null }): Promise<number> => {
    const targets = state.items.filter(
      (i) =>
        state.trashedItemIds.has(i.id) &&
        !state.deletedItemIds.has(i.id) &&
        i.listId === listId &&
        (listId === null || !isHiddenList(listId)),
    );
    for (const i of targets) state.trashedItemIds.delete(i.id);
    recomputeCounts(state);
    return targets.length;
  },

  /**
   * 清空废纸篓 = 软删除：只记 id，对象本身留在 state 里（模拟"数据还在"）。
   * ⚠️ v7：列表和条目都标 —— 跟 core 的 `empty_trash` 一致。
   */
  emptyTodoTrash: async () => {
    assertReadable();
    const lists = state.lists.filter(
      (l) => l.groupId === TRASH_GROUP_ID && !state.deletedListIds.has(l.id),
    );
    for (const l of lists) state.deletedListIds.add(l.id);
    const items = state.items.filter(
      (i) => state.trashedItemIds.has(i.id) && !state.deletedItemIds.has(i.id),
    );
    for (const i of items) state.deletedItemIds.add(i.id);
    return lists.length + items.length;
  },

  getTodoNotifyEnabled: async () => state.notifyEnabled,

  setTodoNotifyEnabled: async ({ enabled }: { enabled: boolean }) => {
    state.notifyEnabled = enabled;
  },
};
