/**
 * Todo 的领域模型 —— **纯数据 + 纯函数，无 IO**。
 *
 * ⚠️ 跟 `legion-core` 的 `domain/todo.rs` **形状一一对应**，
 * 但这里是**前端的那一份**：只带界面需要的推导函数（分组、计数、日期显示）。
 *
 * 判据：能写成纯函数的（分组 / 排序 / 文案），就**别放进组件** —— 那样只能点着看。
 */

// ---------- 实体（跟 Rust 对齐）----------

export type TodoStatus = "pending" | "doing" | "done" | "cancelled";

/** 智能视图 —— **四个全是查询，不是字段**。 */
export type TodoSmartView = "all" | "starred" | "planned" | "assigned";

/**
 * ⭐ **对 `todo_item` 的唯一查询** —— 跟 Rust 的 `TodoQuery` 一一对应。
 *
 * ## 核心判据（2026-10-19，Redmine 模型）
 *
 * **`todo_item` 是唯一实体，视图只是「一次 query 的结果」。**
 *
 * - 「任务 / 重要 / 计划内 / 已分配」= 一组预置条件（[`smartViewQuery`]）
 * - 「某个列表」= 条件 `listId = X`
 *
 * 两者**结构上完全等价** ⇒ 界面逻辑一套通吃，**没有第二种视图**。
 *
 * ## 字段语义
 *
 * - `undefined` = 不限制；`true` / `false` = 要求等于该值
 * - `includeDone = false` ⇒ 只含 `pending` / `doing`
 * - `includeDone = true` ⇒ **`done` 和 `cancelled` 都返回**（前端负责显示）
 */
export type TodoQuery = {
  /** 限定某个列表；不填 = 不限（**孤儿 item 也在结果里**） */
  listId?: string;
  /** 只看星标（`true`）/ 只看没星标的（`false`）/ 不限 */
  starred?: boolean;
  /** 只看有截止日期的 */
  hasDue?: boolean;
  /** 只看已分配的 */
  assigned?: boolean;
  /** 是否包含已结束（`done` + `cancelled`） */
  includeDone: boolean;
};

/**
 * 把「智能视图」翻译成一个预置 query —— **这就是智能视图的全部实现**。
 *
 * ⚠️ 加一个「今天到期」视图 = 在这里加一条 + 加个 i18n 文案，
 * **core / IPC / 组件一行都不用动**。
 */
export function smartViewQuery(view: TodoSmartView, includeDone: boolean): TodoQuery {
  switch (view) {
    case "all":
      return { includeDone };
    case "starred":
      return { starred: true, includeDone };
    case "planned":
      return { hasDue: true, includeDone };
    case "assigned":
      return { assigned: true, includeDone };
  }
}

export type TodoGroup = {
  id: string;
  name: string;
  sortOrder: number;
  createdAt: string;
};

export type TodoList = {
  id: string;
  name: string;
  /** ⚠️ 可空 —— 列表可以不属于任何组 */
  groupId: string | null;
  sortOrder: number;
  createdAt: string;
  /** 未完成条目数 —— **查询时算的，不是字段** */
  openCount: number;
};

/**
 * ⭐ 废纸篓里的一个**桶** —— 废纸篓界面上的一个可折叠块（v7）。
 *
 * 跟 Rust 的 `TodoTrashBucket` 一一对应。两种来源：
 * - `listInTrash = true`：整个列表被扔进废纸篓，桶里是它的条目 —— 恢复走 `restoreTodoList`
 * - `listInTrash = false`：列表还活着，其中有几条被单独扔掉（`listId = null` 则是「未归类」的孤儿条目）
 *   —— 恢复走 `restoreTodoItems`
 */
export type TodoTrashBucket = {
  listId: string | null;
  /** 桶名；`null` = 未归类（无列表的孤儿条目），文案由界面翻 */
  name: string | null;
  listInTrash: boolean;
  items: TodoItem[];
};

/**
 * 一条笔记 —— 挂在条目下面的正文片段（**独立表 `todo_note`**）。
 *
 * ⚠️ 2026-10-21 从 `note: string | null` 改成对象数组：
 * 独立表带了 `createdAt` / `sortOrder`，所以「谁写的、什么时候写的、排第几」
 * 才拿得到 —— 详情侧栏要显示这些。
 */
export type TodoNote = {
  id: string;
  /** 属于哪条 item */
  itemId: string;
  /** md 正文（⚠️ 不是 html —— 渲染在读的时候做） */
  body: string;
  /**
   * ⭐ **谁写的**（v4 加）—— `"user"` / `"agent:<name>"`
   *
   * ⚠️ 编码跟 `TodoItem.createdBy` 同一套。
   * 详情抽屉里每条笔记的卡片头要显示「谁写的 + 时间」——
   * 没有这个字段就只能显示时间，看不出「这是 agent 说的」。
   */
  author: string;
  createdAt: string;
  sortOrder: number;
};

/** 追加一条笔记的入参。 */
export type TodoNoteInput = {
  /** md 正文 */
  body: string;
  /**
   * 谁写的。
   *
   * ⚠️ **前端不用操心这个值**：Tauri 命令 `update_todo_item` 会强制覆盖成
   * `"user"`（webview 的调用方只可能是人类）。这里留着是因为契约要完整，
   * 但传什么都一样。
   */
  author: string;
};

export type TodoItem = {
  id: string;
  /** ⚠️ 可空 —— 孤儿 item（列表被删了）落在「任务」视图 */
  listId: string | null;
  content: string;
  /** 正文片段（已按 sortOrder 排好） */
  notes: TodoNote[];
  /** 自由标签（⚠️ 没有定义表 —— 不用先建就能打） */
  tags: string[];
  status: TodoStatus;
  starred: boolean;
  /** `'user'` / `'agent:<name>'` / `null`（未分配） */
  assignee: string | null;
  dueAt: string | null;
  myDayAt: string | null;
  completedAt: string | null;
  /** 审批通过时刻；null = 待审批（done 条目才有意义） */
  approvedAt: string | null;
  createdBy: string;
  createdAt: string;
  updatedAt: string;
  sortOrder: number;
  /**
   * 所在列表 / 分组的**名字** —— 由后端**读时 join**，不落库。
   *
   * ⭐ 为什么放在条目上而不是「嵌套的分组树」：
   * `listId` 是 `l2a1b3c4d5` 这种随机串，拿到一串 id 等于拿到无法解读的信息 ——
   * 没法说「『产品设计』里有 3 条」，只能说「l2a1b3c4d5 里有 3 条」。
   *
   * 分组树（`buildTree`）是**给人看的画法**；agent 一目十行，
   * 嵌套结构只是多一层要走的路，它要的是**每条自解释**。
   */
  listName?: string | null;
  /** 所属分组名。列表没归组 / 孤儿条目 ⇒ `null` */
  groupName?: string | null;
};

/** 新建入参 —— ⚠️ 没有 id / 时间戳（那些由 Rust 独占赋值）。 */
export type TodoItemInput = {
  content: string;
  listId?: string;
  /** 初始正文 —— 有值就落成**第一条**笔记 */
  note?: string;
  /** 初始标签 */
  tags?: string[];
  starred?: boolean;
  assignee?: string;
  dueAt?: string;
  createdBy?: string;
};

/** 改某一条笔记（`updateNote` 动作的入参）。 */
export type TodoNoteUpdate = {
  id: string;
  body: string;
};

/**
 * 更新入参 —— **只带要改的**（`undefined` = 不改）。
 *
 * ## ⚠️ 笔记为什么是三个动作，不是一个 `note?: string`
 *
 * 笔记是独立表，一行一条。于是「改」天生有三个语义，**参数形状都不一样**：
 *
 * | 动作 | 参数 | 语义 |
 * |---|---|---|
 * | `addNote` | `string` | 追加一条（id / 时间戳由 Rust 生成） |
 * | `updateNote` | `{ id, body }` | 改指定那条 |
 * | `deleteNote` | `string`（id） | 删指定那条 |
 *
 * 塞进一个字段就得靠约定（空串=删？），那是隐式协议 —— 迟早错。
 */
export type TodoItemPatch = {
  content?: string;
  /** 追加一条笔记（正文 + 作者） */
  addNote?: TodoNoteInput;
  /** 改某一条笔记 */
  updateNote?: TodoNoteUpdate;
  /** 删某一条笔记（id） */
  deleteNote?: string;
  /**
   * 标签**全量替换**（`[]` = 清空，`undefined` = 不动）。
   *
   * ⚠️ 为什么是全量不是增删单个：标签是「现在有哪些」的**快照**。
   * 增量操作会让调用方必须先知道当前状态才能算对 —— 多一个会漂的真相。
   */
  tags?: string[];
  status?: TodoStatus;
  /** 审批：true = 通过（后端填 approvedAt），false = 清除 */
  approved?: boolean;
  starred?: boolean;
  /**
   * 归属。⚠️ **空串 `""` = 清空（未指派）**，不是 `null`/`undefined`。
   *
   * 为什么：`undefined` / `null` 在 serde 里都变成 `None` = **不改**。
   * 要「清空」必须给一个"有值但无意义"的值 —— 空串是这个契约的约定
   * （见 `legion-core/src/todo.rs` 的 `if v.is_empty() { None }`）。
   */
  assignee?: string;
  /** 截止时间。⚠️ 空串 `""` = 清空（同上）。 */
  dueAt?: string;
  /** 所属列表。⚠️ 空串 `""` = 清空（同上）。 */
  listId?: string;
};

/**
 * 菜单里的「所属列表」单选框值 ⇄ `TodoItem.listId` —— 一对互逆转换。
 *
 * ## 为什么要有这两个函数，而不是各处 `?? ""` / `=== "" ? null : v` 随手写
 *
 * 因为**空串在这个契约里有特殊含义**（见上面 `TodoItemPatch.listId`：
 * 空串 = 清空，`null` / `undefined` = 不改）。而菜单那边需要一个「能表示无列表」
 * 的 radio 值 —— DOM 属性放不下 `null`，只能借空串。
 *
 * 于是同一个概念（「无列表」）在两边的写法相反：
 *
 * | 世界 | 值 |
 * |---|---|
 * | `TodoItem.listId`（真相） | `null` |
 * | `TodoItemPatch.listId`（写入口） | `""` |
 * | 菜单 `RadioGroup` 的 value | `""` |
 *
 * 各写各的 ⇒ 某天只改一边，**没有任何报错**：要么菜单的勾永远点不中当前那项，
 * 要么点「无列表」发出去的是 `null`（= 不改）—— 用户只看到点了没反应。
 * 抽成一对互逆函数后，`itemMenuValue(listIdFromMenuValue(v)) === v` 由单测钉住。
 */
export const itemMenuValue = (listId: string | null): string => listId ?? "";

export const listIdFromMenuValue = (value: string): string | null =>
  value === "" ? null : value;

/**
 * 菜单里的「派给谁」单选框值 ⇄ `TodoItem.assignee`（`null` ↔ `""`）。
 *
 * ⚠️ 跟 `listId` 那一对**只差一个方向** —— 这里只需要「真相 → 菜单值」：
 *
 * | 世界 | 值 |
 * |---|---|
 * | `TodoItem.assignee`（真相） | `null` = 未指派 |
 * | 菜单 `RadioGroup` 的 value | `""` = 未指派（DOM 属性放不下 `null`） |
 * | `TodoItemPatch.assignee`（写入口） | `""` = **清空** |
 *
 * 菜单值和 patch 值**恰好同形**（空串都表示「未指派」），所以反向不需要转换，
 * 菜单的 value 可以原样喂给 `patchItem`。真正要转的只有 `null → ""` 这一步。
 *
 * ⚠️ 因此**故意不写** `assigneeFromMenuValue` —— 它得返回 `null`，而 patch 要 `""`，
 *    中间再转一道就多一个会漂的真相。`listId` 那边需要一对，是因为 `moveItemTo`
 *    收的是可读路径（`null` 有意义）而不是直接喂 patch。
 */
export const assigneeMenuValue = (assignee: string | null): string => assignee ?? "";

/**
 * 删一条待办的结果 —— **三态**，不是 `boolean`。
 *
 * 形状由 Rust 的 `legion_core::domain::todo::DeleteOutcome` 决定
 * （`#[serde(tag = "kind", rename_all = "camelCase")]`）。
 *
 * ## 为什么不是 `boolean`
 *
 * `false` 会把两种完全不同的事合成一个读数：
 *
 * | 什么情况 | 该说什么 |
 * |---|---|
 * | 这条本来就不存在 | 「没找到」 |
 * | 这条存在，是 `<谁>` 建的，你删不了 | 「是 `<谁>` 的」 |
 *
 * 界面这边（人碰）几乎只会看到 `deleted` / `notFound`；`notOwner` 是给
 * agent 工具那条路径准备的 —— 人删东西是全权的。
 */
export type DeleteTodoOutcome =
  | { kind: "deleted" }
  | { kind: "notFound" }
  | { kind: "notOwner"; createdBy: string };

// ---------- 纯函数（可单测）----------

/** 用户自己（跟 Rust 的 `ASSIGNEE_USER` 一致）。 */
export const ASSIGNEE_USER = "user";

/** 视图的中文名（i18n 的 key 留给组件那边映射，这里给纯逻辑用）。 */
export const SMART_VIEWS: TodoSmartView[] = ["all", "starred", "planned", "assigned"];

/**
 * 状态在**看板**里的三列。
 *
 * ⚠️ `cancelled` **不单独成列** —— 「不做了」不是流程阶段，不该进看板。
 * 它默认不显示，靠筛选才看得到。
 */
/**
 * ⚠️ **只留 status，不留 label** —— 文案归 i18n（组件用 `t().todo.boardColumns`）。
 * 这里写中文就绕过了 check:i18n，加一门语言时要满仓翻。
 */
/**
 * 审批动作 → 对一条 done 待办要写什么 patch（#1362）。
 *
 * ⚠️ **纯函数、无 IO** —— 判据钉在这里，组件/store 只管调用。
 *
 * 用户拍的语义：
 * - **通过**：`status` 不动（done 就是完成）。理由**可以不写**
 *   —— 2026-12-07 派单原文：「输入框是空的就直接发送 [通过]」。
 *   ⭐ **但通过必须留下一条审计 note**（2026-12-07 派单：「用户点击通过 也要
 *   发一个note [通过]记录 做审计」）：空理由 ⇒ 正文就是 `[通过]`；
 *   写了理由 ⇒ `[通过]理由`（标签紧贴正文，无空格，人话理由在后面）。
 *   即：**通过永远带一条 note**，不再有「只打 approved 不写 note」的分支。
 * - **打回**：`status → doing`，理由必须写（语义没变），正文就是人写的理由原话。
 *
 * ## 为什么打回是一次 patch，不是两次调用
 *
 * core 的 `update_item` 把 `addNote` 和字段更新放在**同一个事务**里提交
 * （`legion-core/src/todo.rs` 的 patch 段）。所以一条 patch 同时带 `status`
 * 和 `addNote` ⇒ 天然原子：不会出现「status 回 doing 了但理由没落」的半截状态。
 * 拆成「先 addNote 再改 status」两次 IPC 才会半成功 —— 这正是 #1362 (b) 要避开的。
 *
 * ## 审计标签为什么从参数传，不写死在函数里
 *
 * `[通过]` / `[打回]` 写进数据库是**审计数据**，但用哪种语言取决于**点的当下
 * 是什么界面语言**（中文界面写 `[通过]`、英文写 `[Approve]`）。纯函数不能碰
 * i18n，所以标签由 store 层从 `t()` 取了、作为 `labels` 传进来。
 *
 * ⭐ 统一模板：正文 = `[标签]` + 理由。理由为空 ⇒ 正文就是 `[标签]` 本身
 *    （`${tag}` 拼空串天然等于标签）—— 这正是煊要的「不输入点通过，发的就是 [通过]」。
 *
 * ⚠️ 判断空不空用 `trim()` —— 一串空格对用户就是空。**存进去的是 trim 过的**
 *   值，免得同一次输入的正文在别处又被原样写一遍。
 *
 * ⚠️ 这里**不校验「打回必须写理由」** —— 那是入口层策略，在 store 的 `review()`。
 *   本函数对任意输入都要给出该写什么 patch（判据钉在这里，组件/store 只管调用）。
 */
export function reviewPatch(
  kind: "approve" | "reject",
  body: string,
  labels: { approve: string; reject: string },
): TodoItemPatch {
  const trimmed = body.trim();
  const tag = `[${kind === "approve" ? labels.approve : labels.reject}]`;
  // ⭐ 统一 f-string 模板：[标签] + 理由；理由为空 ⇒ 正文就是 [标签] 本身
  const note: TodoItemPatch = { addNote: { body: `${tag}${trimmed}`, author: "user" } };
  return kind === "approve" ? { ...note, approved: true } : { status: "doing", ...note };
}

/** 一条 done 待办是不是还等着审批（badge 判据的唯一来源）。 */
export function isPendingApproval(item: TodoItem): boolean {
  return item.status === "done" && !item.approvedAt;
}

/** 一条 done 待办是不是已经通过。 */
export function isApproved(item: TodoItem): boolean {
  return item.status === "done" && !!item.approvedAt;
}

export const BOARD_COLUMNS: TodoStatus[] = ["pending", "doing", "done"];

/** 把一组条目按看板三列分组（**保持列的顺序固定**，空列也要在）。 */
export function groupByStatus(items: TodoItem[]): Record<TodoStatus, TodoItem[]> {
  const out: Record<TodoStatus, TodoItem[]> = {
    pending: [],
    doing: [],
    done: [],
    cancelled: [],
  };
  for (const item of items) {
    out[item.status].push(item);
  }
  return out;
}

/**
 * 列表视图里把条目分成三组（进行中 / 待办 / 已完成）。
 *
 * ⚠️ 顺序是「进行中在最上」—— 用户一进来先看到「正在发生的」，
 * 而不是先翻过一堆待办才看到有人在干活。
 * 已取消的**不显示**（要看它得走筛选）。
 */
export function groupForListView(items: TodoItem[]): {
  doing: TodoItem[];
  pending: TodoItem[];
  done: TodoItem[];
  cancelled: TodoItem[];
} {
  return {
    doing: items.filter((i) => i.status === "doing"),
    pending: items.filter((i) => i.status === "pending"),
    done: items.filter((i) => i.status === "done"),
    // ⚠️ 必须有这一组：`includeDone=true` 时 core 会把 cancelled 一起查出来，
    // 前端若不分组就会「查到了却画不出来」= 静默丢弃（2026-10-19 修）。
    cancelled: items.filter((i) => i.status === "cancelled"),
  };
}

/**
 * 条目**该不该显示在列表里**。
 *
 * ⚠️ 注意「空列表」和「筛选后为空」是两件事 —— 调用方要能分开：
 * 空 = 真的没有；筛选后空 = 有但被藏了。
 *
 * ⭐ **判据跟查询层保持一致**（`query_items` 的 `include_done`）：
 * - `includeDone = false` ⇒ 只有 `pending` / `doing`
 * - `includeDone = true` ⇒ **全都要显示，包括 `cancelled`**
 *
 * ⚠️ 曾经这里写死 `cancelled → false`，导致 core 查出来了却被前端丢掉 ——
 * **查了不显示 = 对着数据撒谎**。现在两头口径一致。
 */
export function isVisible(item: TodoItem, includeDone: boolean): boolean {
  if (includeDone) return true;
  return item.status === "pending" || item.status === "doing";
}

/** assignee 是不是 agent（不是用户）。 */
export function isAgentAssign(assignee: string | null): boolean {
  return !!assignee && assignee.startsWith("agent:");
}

/** 从 `agent:<name>` 取名字（用户自己 / 未分配 → `null`）。 */
export function assigneeAgentName(assignee: string | null): string | null {
  if (!assignee) return null;
  const m = /^agent:(.+)$/.exec(assignee);
  return m ? m[1] : null;
}

/**
 * 归属位要画哪几个标记。
 *
 * ## ⭐ 设计（v12，煊 2026-10-21 拍板）：`#作者` `@归属`
 *
 * ⚠️ **完整规矩在 `~/.legion/skills/platform-module-dev/SKILL.md` §1.5**（单一事实源），这里只提要点：
 *
 * | 符号 | 语义 | 字段 |
 * |---|---|---|
 * | `#` | **作者** —— 谁记的 / 谁写的 | `createdBy` / `TodoNote.author` |
 * | `@` | **归属** —— 派给谁 / 谁负责 | `assignee` |
 *
 * 判据：**`#` 是来源，`@` 是指向。** 凡是"谁写的"都用 `#`（笔记卡片也一样）。
 *
 * 纯文本零装饰 —— 不画 pill、不上图标、不分配颜色。符号本身就是语义。
 *
 * ## ⚠️ 去重：作者 == 归属时**只画 `@`**
 *
 * 否则每条「自己记自己干」的待办都是 `#煊 @煊` —— 一屏十几行读起来像 bug。
 * 保留 `@` 是因为「**谁负责**」比「谁记的」更重要。
 *
 * ## ⚠️ 比较前必须**归一**
 *
 * `createdBy` 和 `assignee` 的编码都是 `"user"` / `"agent:xxx"`，
 * 但**不代表永远一致**（将来可能加人类 id）。所以走 {@link ownerKey} 统一取键再比，
 * 不拿原始字符串直接 `===`。
 */
export type OwnerMarks = {
  /** 作者显示名（没有 / 与归属重复 → null） */
  author: string | null;
  /** 归属显示名（没有 → null） */
  assignee: string | null;
  /** 归属是不是「当前用户」（决定要不要高亮成蓝） */
  assigneeIsMe: boolean;
};

/** 把 `user` / `agent:xxx` 归一成一个可比较的键。 */
export function ownerKey(raw: string | null | undefined): string | null {
  if (!raw) return null;
  return raw;
}

/**
 * 从 `user` / `agent:xxx` 取出**给人看的名字**。
 *
 * @param labeler 可选：把 agent 裸 id 渲成统一显示名（`Nickname(ID)`）。
 *   **纯函数不碰 store** —— 由调用方注入 `getManagers().agents.labelOf`。
 *   不传就退回裸 id（老行为，测试夹具也靠这条）。
 */
export function ownerName(
  raw: string | null | undefined,
  meLabel: string,
  fallback?: string | null,
  labeler?: (id: string) => string,
): string | null {
  if (!raw) return null;
  if (raw === "user") return meLabel;
  const agent = assigneeAgentName(raw);
  if (agent === null) return fallback ?? null;
  return labeler ? labeler(agent) : (fallback ?? agent);
}

/**
 * 算出这一行归属位要画什么。
 *
 * @param currentUserName 当前用户的显示名（**从 account 注入**，纯函数不碰 store）
 * @param labeler 可选：agent 裸 id → 统一显示名（同 {@link ownerName}）。
 */
export function ownerMarks(
  item: TodoItem,
  currentUserName: string,
  labeler?: (id: string) => string,
): OwnerMarks {
  // ⚠️ 先归一，再比较（别拿原始字符串直接 ===）
  const aKey = ownerKey(item.createdBy);
  const bKey = ownerKey(item.assignee);

  const assignee = ownerName(item.assignee, currentUserName, null, labeler);
  const same = aKey !== null && aKey === bKey;

  return {
    // 作者与归属同一人 ⇒ 不画作者（避免「#煊 @煊」）
    author: same ? null : ownerName(item.createdBy, currentUserName, null, labeler),
    assignee,
    assigneeIsMe: item.assignee === "user",
  };
}

/**
 * 截止时间文案要用的词 —— **从外面注入，纯函数不碰 i18n**。
 *
 * ⚠️ 为什么不直接在函数里写中文：`check:i18n` 会抓（那是纪律），
 * 而且纯函数一旦碰 i18n 就不能在测试里独立调用了。
 * 判据：**纯函数拿参数，不拿全局状态。**
 */
export type DueLabels = {
  today: string;
  tomorrow: string;
  yesterday: string;
  /** 逾期 N 天 */
  overdue: (days: number) => string;
  /** N 天后 */
  inDays: (days: number) => string;
};

/**
 * 截止时间的展示文案（相对今天的说法）。
 *
 * ⚠️ 只做到「天」的粒度 —— 待办的截止时间精确到分钟没有意义，
 * 反而让用户觉得要卡点。
 *
 * @param iso    RFC3339（UTC，`...Z`）
 * @param nowMs  「现在」的毫秒数（**参数传进来，不在这里取系统时间** —— 这样才能单测）
 * @param labels 文案（调用方传 `t().todo.due`）
 */
export function dueLabel(iso: string | null, nowMs: number, labels: DueLabels): string | null {
  if (!iso) return null;
  const t = Date.parse(iso);
  if (Number.isNaN(t)) return null;

  /**
   * ⚠️ **本地日历日** 的序号（用 `Date.UTC` 把「本地年月日」变成一个可比的数，
   * 这只是一个编码方式，不是在用 UTC 时区）。
   *
   * 2026-12-07 修：原来这里用 `d.getUTC*()`，而 `dateInputToIso()` 落点是
   * **本地当天 00:00** —— 东八区下它的 UTC 日期是**前一天**。
   * 所以「选 15 号」→ 存的 `2026-12-14T16:00Z` → 这里取 UTC 分量拿 14 → 界面显示 `12-14`。
   * 实测复现过（Asia/Shanghai，选 15 显示 12-14）。
   *
   * 口径必须跟 `isoToDateInput()` / `dateInputToIso()` 一致：**都认本地日历日**。
   */
  const dayOf = (ms: number) => {
    const d = new Date(ms);
    return Date.UTC(d.getFullYear(), d.getMonth(), d.getDate());
  };
  const diffDays = Math.round((dayOf(t) - dayOf(nowMs)) / 86_400_000);

  if (diffDays === 0) return labels.today;
  if (diffDays === 1) return labels.tomorrow;
  if (diffDays === -1) return labels.yesterday;
  if (diffDays < 0) return labels.overdue(-diffDays);
  if (diffDays < 7) return labels.inDays(diffDays);

  const d = new Date(t);
  const sameYear = d.getFullYear() === new Date(nowMs).getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  return sameYear ? `${mm}-${dd}` : `${d.getFullYear()}-${mm}-${dd}`;
}

/**
 * `dueAt`（ISO 时间戳）⇄ `<input type="date">` 的值（`YYYY-MM-DD`）。
 *
 * ## ⚠️ 为什么要这一对函数
 *
 * 存的是 **UTC RFC3339**（纪律定的），但 `<input type="date">` 吃的是
 * **本地日期** `YYYY-MM-DD`。直接用 `iso.slice(0,10)` 会拿 UTC 的日期 ——
 * 东八区晚上 8 点之后会**差一天**（比如本地 10-21 20:00 = UTC 10-21 12:00
 * 还行，但本地 10-22 04:00 = UTC 10-21 20:00 就差了）。
 *
 * ⇒ 走 `Date` 的本地日期分量，不用字符串切。
 */

/** ISO 时间戳 → `YYYY-MM-DD`（本地）。没有 / 非法 → 空串（date input 的空值）。 */
export function isoToDateInput(iso: string | null): string {
  if (!iso) return "";
  const t = Date.parse(iso);
  if (Number.isNaN(t)) return "";
  const d = new Date(t);
  const mm = String(d.getMonth() + 1).padStart(2, "0");
  const dd = String(d.getDate()).padStart(2, "0");
  return `${d.getFullYear()}-${mm}-${dd}`;
}

/**
 * `YYYY-MM-DD`（本地）→ ISO 时间戳。
 *
 * ⚠️ 落点是**当天本地 00:00**，不是"现在几点" ——
 * 用户选的是"哪一天"，不是"哪一刻"。用 `new Date("2026-10-21")` 会被
 * 当成 UTC 解析（规范如此），所以必须手动用本地分量构造。
 *
 * @returns 空串 → `null`（清空截止日期）
 */
export function dateInputToIso(v: string): string | null {
  if (!v) return null;
  const m = /^(\d{4})-(\d{2})-(\d{2})$/.exec(v);
  if (!m) return null;

  const y = Number(m[1]);
  const mo = Number(m[2]) - 1;
  const day = Number(m[3]);
  const d = new Date(y, mo, day);

  // ⚠️ **必须回读校验** —— `new Date(2026, 12, 99)` 不会抛错，
  //    它会**静默进位**成 2027-04-09（实测）。不校验的话，
  //    一个非法输入会悄悄变成一个合法的错日期。
  if (
    Number.isNaN(d.getTime()) ||
    d.getFullYear() !== y ||
    d.getMonth() !== mo ||
    d.getDate() !== day
  ) {
    return null;
  }
  return d.toISOString();
}

/**
 * 归属位的候选列表（「未指派 / 我 / 各 agent」）。
 *
 * ## ⭐ 2026-11-10 改（#354）：数据源从「反推」换成「真源」
 *
 * **以前**：从 `items` 里已经有过的 `assignee` / `createdBy` 反推。
 * 已知限制写在那段注释里：**选不到「从没在 todo 里出现过」的 agent**。
 *
 * **为什么当时那样**：`managers.agents` 是**局部实例**（只在 ManagersPanel 里
 * create），todo 模块拿不到。为了一个下拉去引跨模块依赖，当时觉得不值。
 *
 * **现在**：manager 成了平台级单例（#354 阶段 1/2），可以直接问它。
 * 煊的定性：
 * > todo 是我们 legion 内置模块，本身就会依赖 legion 的其他 service，是合理的。
 *
 * ⇒ 上面那个限制（「凭空指派」）**现在没有了**：
 *   任何真实存在的 agent 都能被指派，哪怕它从没碰过 todo。
 *
 * ## ⚠️ 仍然是**纯函数**（agent 列表从参数进来，不在这里调 manager）
 *
 * 判据（AGENTS.md §2.4）：状态不能只活在组件里，纯函数才测得了。
 * ⇒ 调用方（`TodoDrawer`）负责从 manager 取，这里只做**合并 + 去重 + 排序**。
 *
 * ## 三条合并规则
 *
 * 1. **真实 agent 全都要**（哪怕没在 todo 里出现过）—— 这是本 issue 的收益
 * 2. **历史数据里出现过、但 agent 已经不存在的** 也要留着 ——
 *    否则老 todo 的归属会变成「查无此人」，用户没法把它改掉
 * 3. 排序：按名字，保证下拉顺序稳定（不随 items 变化抖动）
 *
 * ## ⚠️ 装的是 **id** 不是显示名
 *
 * 库里存的是 `agent:<id>`（见 `assigneeAgentName` 只认 `agent:` 前缀）。
 * 混进显示名会让**同一个 agent 出现两条**（`@adai` 和 `@阿呆`）—— 实测踩过。
 *
 * @param items 现有 todo（**只为兜住历史数据**，不再是主要来源）
 * @param agentIds 真实存在的 agent **id**（来自 `managers.agents.list()`）
 */
export function assigneeCandidates(
  items: TodoItem[],
  agentIds: string[] = [],
): string[] {
  const seen = new Set<string>();

  // ① 真源优先：所有真实存在的 agent（按 id）
  for (const id of agentIds) {
    if (id) seen.add(id);
  }

  // ② 历史兜底：items 里出现过的名字（可能 agent 已被删）
  //
  // ⚠️ 这一条**不能省** —— 老 todo 的 assignee 如果指向一个已经删掉的 agent，
  //    下拉里没有它，用户就没法把它改成别人（选择器会把当前值当成「无效」）。
  for (const it of items) {
    for (const raw of [it.assignee, it.createdBy]) {
      const name = raw ? assigneeAgentName(raw) : null;
      if (name) seen.add(name);
    }
  }

  return [...seen].sort();
}

/**
 * 把时间戳格式化成**笔记卡片头**用的短标签。
 *
 * | 什么时候 | 显示 | 为什么 |
 * |---|---|---|
 * | 今天 | `14:32` | 今天的事，日子没意义 |
 * | 今年 | `10-20 14:32` | 日期比年份重要 |
 * | 往年 | `2025-10-20` | 时间点不重要了，年份才是关键 |
 *
 * ⚠️ **不显示"3 分钟前"** —— 相对时间会随时间变化（截图/打印就对不上了），
 * 而笔记是**因果链事实**，时间戳必须是**绝对的、不会变的**那个值。
 *
 * ⚠️ 用 `nowMs` 参数而不是内部取系统时间 —— 这样能单测。
 * ⚠️ 用本地时区显示（存的是 UTC，给人看要转本地）。
 */
export function noteTimeLabel(iso: string, nowMs: number): string {
  const t = Date.parse(iso);
  if (Number.isNaN(t)) return "";

  const d = new Date(t);
  const now = new Date(nowMs);
  const sameDay =
    d.getFullYear() === now.getFullYear() &&
    d.getMonth() === now.getMonth() &&
    d.getDate() === now.getDate();

  const hm = `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
  if (sameDay) return hm;

  const mmdd = `${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  if (d.getFullYear() === now.getFullYear()) return `${mmdd} ${hm}`;

  return `${d.getFullYear()}-${mmdd}`;
}

/** 是否逾期（有截止 + 已过 + 还没完成）。 */
export function isOverdue(item: TodoItem, nowMs: number): boolean {
  if (!item.dueAt) return false;
  if (item.status === "done" || item.status === "cancelled") return false;
  const t = Date.parse(item.dueAt);
  return !Number.isNaN(t) && t < nowMs;
}

/**
 * 左树的分组结构：把列表按 group 归好，**没组的单独一栏**。
 *
 * ⚠️ 返回的 `ungrouped` 不能丢 —— 用户删了组之后列表还在，
 * 得有个地方显示它们（否则"列表不见了"）。
 */
export type TodoTree = {
  groups: { group: TodoGroup; lists: TodoList[] }[];
  /** ⚠️ 不属于任何组的列表 —— 必须有地方显示它们 */
  ungrouped: TodoList[];
};

export function buildTree(groups: TodoGroup[], lists: TodoList[]): TodoTree {
  const known = new Set(groups.map((g) => g.id));
  const byGroup = new Map<string, TodoList[]>();
  const ungrouped: TodoList[] = [];

  for (const l of lists) {
    if (l.groupId && known.has(l.groupId)) {
      const arr = byGroup.get(l.groupId) ?? [];
      arr.push(l);
      byGroup.set(l.groupId, arr);
    } else {
      // groupId 为空，或指向一个已经不存在的组 ⇒ 都算"没组"
      ungrouped.push(l);
    }
  }

  // 排序：先按 sortOrder，再按名字（稳定的兜底，不依赖 created_at 的字符串比较）
  const cmp = (a: { sortOrder: number; name: string }, b: { sortOrder: number; name: string }) =>
    a.sortOrder - b.sortOrder || a.name.localeCompare(b.name);

  return {
    groups: [...groups]
      .sort(cmp)
      .map((group) => ({ group, lists: [...(byGroup.get(group.id) ?? [])].sort(cmp) })),
    ungrouped: [...ungrouped].sort(cmp),
  };
}
