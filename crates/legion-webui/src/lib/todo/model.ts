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

export type TodoItem = {
  id: string;
  /** ⚠️ 可空 —— 孤儿 item（列表被删了）落在「任务」视图 */
  listId: string | null;
  content: string;
  note: string | null;
  status: TodoStatus;
  starred: boolean;
  /** `'user'` / `'agent:<name>'` / `null`（未分配） */
  assignee: string | null;
  dueAt: string | null;
  myDayAt: string | null;
  completedAt: string | null;
  createdBy: string;
  createdAt: string;
  updatedAt: string;
  sortOrder: number;
};

/** 新建入参 —— ⚠️ 没有 id / 时间戳（那些由 Rust 独占赋值）。 */
export type TodoItemInput = {
  content: string;
  listId?: string;
  note?: string;
  starred?: boolean;
  assignee?: string;
  dueAt?: string;
  createdBy?: string;
};

/** 更新入参 —— **只带要改的**（`undefined` = 不改）。 */
export type TodoItemPatch = {
  content?: string;
  note?: string;
  status?: TodoStatus;
  starred?: boolean;
  assignee?: string;
  dueAt?: string;
  listId?: string;
};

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
} {
  return {
    doing: items.filter((i) => i.status === "doing"),
    pending: items.filter((i) => i.status === "pending"),
    done: items.filter((i) => i.status === "done"),
  };
}

/**
 * 条目**在该不该显示在列表里**。
 *
 * ⚠️ 注意「空列表」和「筛选后为空」是两件事 —— 调用方要能分开：
 * 空 = 真的没有；筛选后空 = 有但被藏了。
 */
export function isVisible(item: TodoItem, includeDone: boolean): boolean {
  if (item.status === "cancelled") return false;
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

  const dayOf = (ms: number) => {
    const d = new Date(ms);
    return Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate());
  };
  const diffDays = Math.round((dayOf(t) - dayOf(nowMs)) / 86_400_000);

  if (diffDays === 0) return labels.today;
  if (diffDays === 1) return labels.tomorrow;
  if (diffDays === -1) return labels.yesterday;
  if (diffDays < 0) return labels.overdue(-diffDays);
  if (diffDays < 7) return labels.inDays(diffDays);

  const d = new Date(t);
  const sameYear = d.getUTCFullYear() === new Date(nowMs).getUTCFullYear();
  const mm = String(d.getUTCMonth() + 1).padStart(2, "0");
  const dd = String(d.getUTCDate()).padStart(2, "0");
  return sameYear ? `${mm}-${dd}` : `${d.getUTCFullYear()}-${mm}-${dd}`;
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
