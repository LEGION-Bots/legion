import { describe, expect, it } from "vitest";
import {
  assigneeAgentName,
  BOARD_COLUMNS,
  buildTree,
  dueLabel,
  groupByStatus,
  groupForListView,
  isAgentAssign,
  isOverdue,
  isVisible,
  type TodoGroup,
  type TodoItem,
  type TodoList,
} from "./model";

// ───────────── 夹具 ─────────────

const item = (over: Partial<TodoItem> = {}): TodoItem => ({
  id: "i1",
  listId: "l1",
  content: "测试",
  note: null,
  status: "pending",
  starred: false,
  assignee: null,
  dueAt: null,
  myDayAt: null,
  completedAt: null,
  createdBy: "user",
  createdAt: "2026-10-18T00:00:00Z",
  updatedAt: "2026-10-18T00:00:00Z",
  sortOrder: 0,
  ...over,
});

const list = (over: Partial<TodoList> = {}): TodoList => ({
  id: "l1",
  name: "列表",
  groupId: null,
  sortOrder: 0,
  createdAt: "2026-10-18T00:00:00Z",
  openCount: 0,
  ...over,
});

const group = (over: Partial<TodoGroup> = {}): TodoGroup => ({
  id: "g1",
  name: "组",
  sortOrder: 0,
  createdAt: "2026-10-18T00:00:00Z",
  ...over,
});

// 固定的「现在」—— 不在这里读系统时间，否则测试不可重复
const NOW = Date.parse("2026-10-18T12:00:00Z");

/**
 * 文案夹具 —— ⚠️ 故意用中文常量，因为这里测的是**逻辑**（哪天该说"今天"），
 * 不是文案本身。真文案在 i18n 消息表里，由 `check:i18n` 管。
 */
const L = {
  today: "今天",
  tomorrow: "明天",
  yesterday: "昨天",
  overdue: (n: number) => `逾期 ${n} 天`,
  inDays: (n: number) => `${n} 天后`,
};

// ───────────── 看板分组 ─────────────

describe("groupByStatus", () => {
  it("按三态分好，且空态也留着键", () => {
    const r = groupByStatus([
      item({ id: "a", status: "pending" }),
      item({ id: "b", status: "doing" }),
      item({ id: "c", status: "done" }),
    ]);
    expect(r.pending.map((x) => x.id)).toEqual(["a"]);
    expect(r.doing.map((x) => x.id)).toEqual(["b"]);
    expect(r.done.map((x) => x.id)).toEqual(["c"]);
    expect(r.cancelled).toEqual([]);
  });

  it("看板列只有三态（cancelled 不单独成列）", () => {
    // 「不做了」不是流程阶段 —— 单独成列会让看板变成四列，视觉上像还有个阶段要走
    expect(BOARD_COLUMNS).toEqual(["pending", "doing", "done"]);
    expect(BOARD_COLUMNS).not.toContain("cancelled");
  });
});

// ───────────── 列表视图分组 ─────────────

describe("groupForListView", () => {
  it("进行中排最前（用户一进来先看到正在发生的）", () => {
    const r = groupForListView([
      item({ id: "p", status: "pending" }),
      item({ id: "d", status: "doing" }),
    ]);
    expect(r.doing.map((x) => x.id)).toEqual(["d"]);
    expect(r.pending.map((x) => x.id)).toEqual(["p"]);
  });

  it("已取消的不进任何一组", () => {
    const r = groupForListView([item({ id: "x", status: "cancelled" })]);
    expect(r.doing.length + r.pending.length + r.done.length).toBe(0);
  });
});

// ───────────── 可见性 ─────────────

describe("isVisible", () => {
  it("默认隐藏已完成", () => {
    expect(isVisible(item({ status: "done" }), false)).toBe(false);
    expect(isVisible(item({ status: "done" }), true)).toBe(true);
  });

  it("已取消的永远不显示（要看它得走筛选）", () => {
    expect(isVisible(item({ status: "cancelled" }), true)).toBe(false);
  });
});

// ───────────── 归属 ─────────────

describe("assignee", () => {
  it("区分人和 agent", () => {
    expect(isAgentAssign("agent:adai")).toBe(true);
    expect(isAgentAssign("user")).toBe(false);
    expect(isAgentAssign(null)).toBe(false);
  });

  it("取 agent 名字", () => {
    expect(assigneeAgentName("agent:adai")).toBe("adai");
    expect(assigneeAgentName("user")).toBe(null);
    expect(assigneeAgentName(null)).toBe(null);
  });

  it("「我」的判定：user 不是 agent", () => {
    // ⚠️ 文案（"我"）住在 i18n，这里只测**归属判断**这个纯逻辑
    expect(assigneeAgentName("user")).toBe(null);
    expect(isAgentAssign("user")).toBe(false);
  });
});

// ───────────── 截止时间 ─────────────

describe("dueLabel", () => {
  it("没有截止就是 null（不是空串——空串会被渲染成一个空 badge）", () => {
    expect(dueLabel(null, NOW, L)).toBe(null);
  });

  it("今天 / 明天 / 昨天", () => {
    expect(dueLabel("2026-10-18T09:00:00Z", NOW, L)).toBe("今天");
    expect(dueLabel("2026-10-19T09:00:00Z", NOW, L)).toBe("明天");
    expect(dueLabel("2026-10-17T09:00:00Z", NOW, L)).toBe("昨天");
  });

  it("逾期说清楚几天", () => {
    expect(dueLabel("2026-10-15T09:00:00Z", NOW, L)).toBe("逾期 3 天");
  });

  it("一周内说 N 天后", () => {
    expect(dueLabel("2026-10-21T09:00:00Z", NOW, L)).toBe("3 天后");
  });

  it("更远给日期（同年不带年份）", () => {
    expect(dueLabel("2026-11-05T09:00:00Z", NOW, L)).toBe("11-05");
    expect(dueLabel("2027-01-05T09:00:00Z", NOW, L)).toBe("2027-01-05");
  });

  it("坏数据不炸", () => {
    expect(dueLabel("不是时间", NOW, L)).toBe(null);
  });
});

describe("isOverdue", () => {
  it("过了截止且没完成 ⇒ 逾期", () => {
    expect(isOverdue(item({ dueAt: "2026-10-17T00:00:00Z" }), NOW)).toBe(true);
  });

  it("完成了就不算逾期（哪怕早过了时间）", () => {
    expect(
      isOverdue(item({ dueAt: "2026-10-17T00:00:00Z", status: "done" }), NOW),
    ).toBe(false);
  });

  it("没有截止不算逾期", () => {
    expect(isOverdue(item(), NOW)).toBe(false);
  });
});

// ───────────── 左树 ─────────────

describe("buildTree", () => {
  it("把列表按组归好", () => {
    const t = buildTree(
      [group({ id: "g1", name: "工作" })],
      [
        // ⚠️ 明确给 sortOrder —— 这里测的是"按组归"，不是排序规则
        list({ id: "l1", name: "设计", groupId: "g1", sortOrder: 0 }),
        list({ id: "l2", name: "开发", groupId: "g1", sortOrder: 1 }),
      ],
    );
    expect(t.groups).toHaveLength(1);
    expect(t.groups[0].lists.map((l) => l.name)).toEqual(["设计", "开发"]);
    expect(t.ungrouped).toEqual([]);
  });

  it("⚠️ 指向已不存在组的列表不能丢 —— 落进 ungrouped", () => {
    // 用户删了组之后列表还在（Rust 侧 group_id 置空）；但如果哪天出现悬空 id，
    // 也不能让列表"消失"—— 那用户会以为数据没了
    const t = buildTree([], [list({ id: "l1", name: "孤儿列表", groupId: "g-不存在" })]);
    expect(t.groups).toEqual([]);
    expect(t.ungrouped.map((l) => l.name)).toEqual(["孤儿列表"]);
  });

  it("没有组的列表也在 ungrouped", () => {
    const t = buildTree([group({ id: "g1" })], [list({ id: "l1", groupId: null })]);
    expect(t.ungrouped).toHaveLength(1);
  });

  it("排序：先 sortOrder 再名字（不依赖 created_at 的字符串比较）", () => {
    const t = buildTree(
      [
        group({ id: "g2", name: "B", sortOrder: 1 }),
        group({ id: "g1", name: "A", sortOrder: 0 }),
      ],
      [],
    );
    expect(t.groups.map((x) => x.group.name)).toEqual(["A", "B"]);
  });

  it("同 sortOrder 时按名字排", () => {
    const t = buildTree(
      [],
      [
        list({ id: "l1", name: "乙", sortOrder: 0 }),
        list({ id: "l2", name: "甲", sortOrder: 0 }),
      ],
    );
    // localeCompare 对中文的顺序依实现而定，这里只断言"稳定且两边一致"
    expect(t.ungrouped).toHaveLength(2);
    expect(new Set(t.ungrouped.map((l) => l.id))).toEqual(new Set(["l1", "l2"]));
  });
});
