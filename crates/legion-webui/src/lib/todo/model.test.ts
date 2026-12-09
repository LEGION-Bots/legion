import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 drawer-shadcn.test.ts）
import { readFileSync } from "node:fs";
import {
  assigneeAgentName,
  assigneeMenuValue,
  BOARD_COLUMNS,
  buildTree,
  dueLabel,
  groupByStatus,
  groupForListView,
  assigneeCandidates,
  dateInputToIso,
  isAgentAssign,
  isApproved,
  isPendingApproval,
  isoToDateInput,
  noteTimeLabel,
  ownerMarks,
  reviewPatch,
  isOverdue,
  isVisible,
  smartViewQuery,
  type TodoGroup,
  type TodoItem,
  type TodoList,
  type TodoItemPatch,
} from "./model";

// ───────────── 夹具 ─────────────

const item = (over: Partial<TodoItem> = {}): TodoItem => ({
  id: "i1",
  listId: "l1",
  content: "测试",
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

  it("已取消的单独成一组（查到了就得画，不许静默丢弃）", () => {
    const r = groupForListView([item({ id: "x", status: "cancelled" })]);
    expect(r.doing.length + r.pending.length + r.done.length).toBe(0);
    // ⭐ 2026-10-19 改：以前 cancelled 不进任何组 = 查到了却画不出来。
    //    现在有独立一组，`includeDone=true` 时能看到它。
    expect(r.cancelled.map((x) => x.id)).toEqual(["x"]);
  });
});

// ───────────── 可见性 ─────────────

describe("isVisible", () => {
  it("默认隐藏已完成", () => {
    expect(isVisible(item({ status: "done" }), false)).toBe(false);
    expect(isVisible(item({ status: "done" }), true)).toBe(true);
  });

  /**
   * ⭐ 2026-10-19 改：口径跟**查询层**（core 的 `include_done`）保持一致。
   *
   * 旧规则「cancelled 永远不显示」+ core「include_done=true 时查出来」=
   * **查了又丢掉**，用户看不到自己取消过的东西，而且没人报错。
   */
  it("看起来像空列表，其实是被藏了 —— 现在不藏了", () => {
    // 只看未结束 ⇒ 已取消的不显示
    expect(isVisible(item({ status: "cancelled" }), false)).toBe(false);
    // 看全部 ⇒ 已取消的也要显示（跟 core 返回的数据对齐）
    expect(isVisible(item({ status: "cancelled" }), true)).toBe(true);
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

// ───────────── 智能视图 = 预置 query ─────────────

/**
 * ⭐ 核心判据（2026-10-19，Redmine 模型）：
 * **「任务 / 重要 / …」不是另一种视图，只是一个填好的 `TodoQuery`。**
 *
 * ⇒ 这组测试钉住的是：智能视图除了「多一个条件」之外，
 *   **跟「某个列表」完全一样**（同样能带 includeDone、同样返回 TodoQuery）。
 */
describe("smartViewQuery", () => {
  it("任务 = 不加任何条件", () => {
    expect(smartViewQuery("all", false)).toEqual({ includeDone: false });
  });

  it("重要 / 计划内 / 已分配 = 各多一个条件", () => {
    expect(smartViewQuery("starred", false)).toEqual({ starred: true, includeDone: false });
    expect(smartViewQuery("planned", false)).toEqual({ hasDue: true, includeDone: false });
    expect(smartViewQuery("assigned", false)).toEqual({ assigned: true, includeDone: false });
  });

  it("includeDone 原样透传 —— 智能视图也能「看全部」", () => {
    // ⚠️ 旧实现做不到这点：listTodoSmart 根本没有 includeDone 参数
    for (const v of ["all", "starred", "planned", "assigned"] as const) {
      expect(smartViewQuery(v, true).includeDone).toBe(true);
    }
  });

  it("返回的形状跟「列表视图」的 query 是同一个类型（都有 includeDone、key 可共存）", () => {
    const smart = smartViewQuery("all", false);
    const list = { listId: "l1", includeDone: false };
    // 两者都能塞进同一个 TodoQuery（结构上等价，这才是"一套逻辑"的意思）
    expect({ ...smart, includeDone: false }).toEqual({ includeDone: false });
    expect({ ...list, includeDone: false }).toEqual({ listId: "l1", includeDone: false });
  });
});

/**
 * ⭐ v12：归属位 `#作者` `@归属`。
 *
 * 这套推导有两个必守的点：
 * ① 作者 == 归属时**只画 @**（否则每行都是 "#煊 @煊"）
 * ② 比较要**归一**，不拿原始字符串硬比
 */
describe("ownerMarks —— #作者 @归属", () => {
  it("我记的 + 我干 ⇒ 合并成一个 @", () => {
    const m = ownerMarks(item({ createdBy: "user", assignee: "user" }), "煊");
    expect(m.author).toBeNull(); // 不画 #煊
    expect(m.assignee).toBe("煊");
    expect(m.assigneeIsMe).toBe(true);
  });

  it("我记的 + 阿呆干 ⇒ 两个都画", () => {
    const m = ownerMarks(item({ createdBy: "user", assignee: "agent:阿呆" }), "煊");
    expect(m.author).toBe("煊");
    expect(m.assignee).toBe("阿呆");
    expect(m.assigneeIsMe).toBe(false);
  });

  it("阿呆记的 + 阿呆干 ⇒ 合并成一个 @阿呆", () => {
    const m = ownerMarks(item({ createdBy: "agent:阿呆", assignee: "agent:阿呆" }), "煊");
    expect(m.author).toBeNull();
    expect(m.assignee).toBe("阿呆");
  });

  it("阿呆记的 + 我干 ⇒ #阿呆 @煊（最该看清的一种）", () => {
    const m = ownerMarks(item({ createdBy: "agent:阿呆", assignee: "user" }), "煊");
    expect(m.author).toBe("阿呆");
    expect(m.assignee).toBe("煊");
    expect(m.assigneeIsMe).toBe(true);
  });

  it("没有归属 ⇒ 只画 #（不画 @）", () => {
    const m = ownerMarks(item({ createdBy: "agent:阿呆", assignee: null }), "煊");
    expect(m.author).toBe("阿呆");
    expect(m.assignee).toBeNull();
    expect(m.assigneeIsMe).toBe(false);
  });

  it("用户名没拿到时退回「我」，不显示空白", () => {
    const m = ownerMarks(item({ createdBy: "user", assignee: "user" }), "我");
    expect(m.assignee).toBe("我");
  });

  it("⭐ 注入 labeler ⇒ agent 归属显示统一名（user 仍显示 meLabel）", () => {
    const labeler = (id: string) => (id === "t3" ? "小拓(t3)" : id);
    const m = ownerMarks(
      item({ createdBy: "user", assignee: "agent:t3" }),
      "煊",
      labeler,
    );
    expect(m.author).toBe("煊");
    expect(m.assignee).toBe("小拓(t3)"); // agent 走 labeler
    expect(m.assigneeIsMe).toBe(false);
  });

  it("⭐ labeler 只作用于 agent:xxx；作者那侧也走同一个 labeler", () => {
    const labeler = (id: string) => `${id}(统一)`;
    const m = ownerMarks(
      item({ createdBy: "agent:t1", assignee: "agent:t3" }),
      "煊",
      labeler,
    );
    expect(m.author).toBe("t1(统一)");
    expect(m.assignee).toBe("t3(统一)");
  });

  it("⚠️ 不传 labeler ⇒ 退回裸 id（老行为，调用方没接时也别炸）", () => {
    const m = ownerMarks(item({ createdBy: "user", assignee: "agent:t3" }), "煊");
    expect(m.assignee).toBe("t3");
  });
});

/**
 * ⭐ 笔记卡片头的时间标签。
 *
 * 判据：**绝对时间，不是相对时间** —— 笔记是因果链事实，
 * 「3 分钟前」会随时间变化（截图/打印就对不上了）。
 */
describe("noteTimeLabel —— 笔记的时间戳", () => {
  // 2026-10-21 14:32 本地时间
  const now = new Date(2026, 9, 21, 16, 0, 0).getTime();

  it("今天 ⇒ 只显示时分", () => {
    const iso = new Date(2026, 9, 21, 14, 32).toISOString();
    expect(noteTimeLabel(iso, now)).toBe("14:32");
  });

  it("今年别的日子 ⇒ 月-日 + 时分", () => {
    const iso = new Date(2026, 9, 20, 8, 5).toISOString();
    expect(noteTimeLabel(iso, now)).toBe("10-20 08:05");
  });

  it("往年 ⇒ 只显示年月日（时间点不重要了）", () => {
    const iso = new Date(2025, 9, 20, 23, 59).toISOString();
    expect(noteTimeLabel(iso, now)).toBe("2025-10-20");
  });

  it("非法值 ⇒ 空串（不抛错，也不显示 'Invalid Date'）", () => {
    expect(noteTimeLabel("不是时间", now)).toBe("");
  });
});

/**
 * ⭐ 截止日期的双向转换：ISO ⇄ `<input type="date">`。
 *
 * ⚠️ 坑在时区：存的是 UTC，input 吃的是**本地**日期。
 * 用 `iso.slice(0,10)` 会在某些时刻差一天。
 */
describe("isoToDateInput / dateInputToIso —— 日期转换", () => {
  it("ISO → 本地日期串", () => {
    // 本地 2026-10-21 08:30
    const iso = new Date(2026, 9, 21, 8, 30).toISOString();
    expect(isoToDateInput(iso)).toBe("2026-10-21");
  });

  it("本地深夜不会掉到前一天（时区坑）", () => {
    // 本地 2026-10-22 04:00 —— UTC 还是 10-21（东八区）
    const iso = new Date(2026, 9, 22, 4, 0).toISOString();
    expect(isoToDateInput(iso)).toBe("2026-10-22");
  });

  it("日期串 → 当天本地 00:00", () => {
    const iso = dateInputToIso("2026-10-21");
    expect(iso).not.toBeNull();
    const d = new Date(iso!);
    expect(d.getFullYear()).toBe(2026);
    expect(d.getMonth()).toBe(9);
    expect(d.getDate()).toBe(21);
    expect(d.getHours()).toBe(0);
  });

  it("往返一致", () => {
    const iso = new Date(2026, 9, 21).toISOString();
    expect(dateInputToIso(isoToDateInput(iso))).toBe(iso);
  });

  it("空值 / 非法值 → 空串 / null（不抛错）", () => {
    expect(isoToDateInput(null)).toBe("");
    expect(isoToDateInput("乱码")).toBe("");
    expect(dateInputToIso("")).toBeNull();
    expect(dateInputToIso("2026-13-99")).toBeNull();
  });
});

describe("assigneeCandidates —— 归属候选", () => {
  it("从 createdBy / assignee 里收集 agent 名，去重排序", () => {
    const items = [
      item({ createdBy: "agent:阿呆", assignee: "agent:阿呆" }),
      item({ createdBy: "user", assignee: "agent:小月" }),
      item({ createdBy: "user", assignee: null }),
    ];
    expect(assigneeCandidates(items)).toEqual(["小月", "阿呆"]);
  });

  it("只有我自己时返回空（不把 user 当 agent）", () => {
    expect(assigneeCandidates([item({ createdBy: "user", assignee: "user" })])).toEqual([]);
  });

  it("空列表 → 空", () => {
    expect(assigneeCandidates([])).toEqual([]);
  });

  // ══════════════════════════════════════════════════════════
  //  ⭐ #354：真源优先 —— 「凭空指派」
  // ══════════════════════════════════════════════════════════
  //
  // 这些用例挡的是本 issue 的**核心收益**：
  // 以前只能选「已经碰过 todo 的 agent」，现在能选任何真实存在的 agent。
  //
  // ⚠️ 如果谁把 `agentNames` 参数删掉/忽略了，这几条会红 ——
  //    那正是「回到散落状态」的信号。

  it("⭐⭐ 能选到从没在 todo 里出现过的 agent（凭空指派）", () => {
    // todo 里只有 adai；但真源里还有 xiaoyue 和 er
    // ⚠️ 传的是 **id**（库里存 `agent:<id>`），不是显示名
    const items = [item({ createdBy: "agent:adai", assignee: "agent:adai" })];
    const got = assigneeCandidates(items, ["adai", "xiaoyue", "er"]);
    expect(got).toEqual(["adai", "er", "xiaoyue"]);
    expect(got).toContain("xiaoyue"); // ← 关键：它从没在 items 里出现过
    expect(got).toContain("er");
  });

  it("真源为空时，退回历史推导（不炸、不丢老数据）", () => {
    const items = [item({ createdBy: "user", assignee: "agent:小月" })];
    expect(assigneeCandidates(items, [])).toEqual(["小月"]);
  });

  it("⭐ 老 todo 指向已删除的 agent ⇒ 它仍要在候选里（否则用户改不掉）", () => {
    // adai 已经不在真源里了（被删），但老 todo 还指着它
    const items = [item({ createdBy: "agent:adai", assignee: "agent:adai" })];
    const got = assigneeCandidates(items, ["xiaoyue"]);
    expect(got).toContain("adai"); // ← 不丢老数据
    expect(got).toContain("xiaoyue"); // ← 新真源也在
  });

  it("真源和历史重叠时只出现一次（去重）", () => {
    const items = [item({ createdBy: "agent:adai", assignee: "agent:adai" })];
    const got = assigneeCandidates(items, ["adai"]);
    expect(got).toEqual(["adai"]);
    expect(got.filter((x) => x === "adai")).toHaveLength(1);
  });

  it("⚠️ id 和显示名混用会重复 —— 这里锁死「只认 id」", () => {
    // 实测踩过的坑：传 name（「阿呆」）而库里存 id（`agent:adai`）
    // ⇒ 同一个 agent 在下拉里出现两条。这条用例防止有人「顺手」改回 name。
    const items = [item({ createdBy: "agent:adai", assignee: "agent:adai" })];
    const byId = assigneeCandidates(items, ["adai"]);
    expect(byId).toEqual(["adai"]); // ✅ 不重复
  });

  it("顺序稳定：不随 items 顺序抖动（按名字排）", () => {
    const a = assigneeCandidates([item({ assignee: "agent:甲" })], ["乙", "丙"]);
    const b = assigneeCandidates([], ["丙", "乙", "甲"]);
    expect(a).toEqual(b);
  });

  it("真源里的空名字被忽略（防脏数据）", () => {
    expect(assigneeCandidates([], ["", "阿呆"])).toEqual(["阿呆"]);
  });
});

// ───────────── 审批 patch（#1362，2026-12-05 拍板）─────────────

describe("reviewPatch —— 通过/打回各写什么", () => {
  // 审计标签从 store 传（i18n）—— 测试用中文那组
  const L = { approve: "通过", reject: "打回" };

  const cases: Array<{
    kind: "approve" | "reject";
    want: TodoItemPatch;
    why: string;
  }> = [
    {
      kind: "approve",
      want: {
        addNote: { body: "[通过]干得漂亮", author: "user" },
        approved: true,
      },
      why: "通过：写 [通过]理由 审计 note + approved:true 打标记，status 不动",
    },
    {
      kind: "reject",
      want: {
        status: "doing",
        addNote: { body: "[打回]干得漂亮", author: "user" },
      },
      why: "打回：写 [打回]理由 note + status 回 doing，一次 patch 原子",
    },
  ];

  for (const c of cases) {
    it(`${c.kind} —— ${c.why}`, () => {
      expect(reviewPatch(c.kind, "干得漂亮", L)).toEqual(c.want);
    });
  }

  it("通过绝不写 status（防把 done 改掉）", () => {
    expect(reviewPatch("approve", "ok", L).status).toBeUndefined();
  });

  it("打回绝不回 pending（回 pending 会造出『有负责人的待办躺在待办栏』，破三栏判据）", () => {
    expect(reviewPatch("reject", "重做", L).status).toBe("doing");
  });

  /**
   * 统一 f-string 模板（煊 2026-12-07）：「[通过]{理由}」/「[打回]{理由}」。
   *
   * ⭐ 判据锁的是**精确正文**（含无空格的分隔）—— 不是「含 [通过] 前缀」这种宽匹配。
   *    将来谁改成「[通过] 理由」（加空格）或「通过：理由」，这里立刻红。
   */
  it("写了理由 —— 通过/打回都套同一模板 [标签]理由（标签紧贴正文）", () => {
    expect(reviewPatch("approve", "一句意见", L).addNote?.body).toBe("[通过]一句意见");
    expect(reviewPatch("reject", "一句意见", L).addNote?.body).toBe("[打回]一句意见");
  });

  /**
   * 通过 + 空理由（煊 2026-12-07 派单）：不写理由也要留审计 note。
   * 模板天然给出「[通过]」——不需要「空则特殊处理」的分支。
   */
  it("通过 + 空理由 ⇒ 审计 note 正文恰好是 [通过]（拼接天然退化为标签本身）", () => {
    const patch = reviewPatch("approve", "", L);
    expect(patch.addNote?.body).toBe("[通过]");
    expect(patch.addNote?.author).toBe("user");
    expect(patch.approved).toBe(true);
    expect(patch.status, "通过不该动 status").toBeUndefined();
  });

  it("通过 + 纯空白理由，也算空 ⇒ 同样是 [通过]（trim 语义）", () => {
    const patch = reviewPatch("approve", "   \n\t ", L);
    expect(patch.addNote?.body).toBe("[通过]");
    expect(patch.approved).toBe(true);
  });

  /**
   * ⭐ 模板统一，纯函数**不分通过还是打回**都有note：打回空理由也拼 `[打回]`。
   *
   * ⚠️ 但「打回必须写理由」的策略**不在这里**——在 store 的 `review()`（入口层）。
   *    空打回在那一层就被 return 了，根本到不了这个纯函数。这里锁的是
   *    「纯函数只看模板，不看策略」，所以它必须**统一行为**、不藏特殊分支。
   *    （旁证：drawer-shadcn.test.ts 有一条锁 store.review 对空打回守门。）
   */
  it("打回 + 空理由 ⇒ 模板统一拼出 [打回]（真正的拦截在 store 入口层，不在纯函数）", () => {
    const patch = reviewPatch("reject", "", L);
    expect(patch.status).toBe("doing");
    expect(patch.addNote?.body).toBe("[打回]");
  });

  it("理由前后空白被 trim 掉（同一次输入的正文不该在别处又被原样写一遍）", () => {
    expect(reviewPatch("approve", "  干得漂亮  ", L).addNote?.body).toBe("[通过]干得漂亮");
    expect(reviewPatch("reject", "  重做  ", L).addNote?.body).toBe("[打回]重做");
  });

  it("只有通过带 approved:true；打回不带（靠 status 离开 done 自动清）", () => {
    expect(reviewPatch("approve", "ok", L).approved).toBe(true);
    expect(reviewPatch("reject", "重做", L).approved).toBeUndefined();
  });

  /**
   * 标签是可注入的（i18n）—— 换一组英文标签，正文随之变，证明「标签不写死」。
   * ⚠️ 锁的是「标签整个被替换」，不是只换前缀一个字。
   */
  it("标签由参数注入（i18n）—— 传英文标签就出英文前缀", () => {
    const EN = { approve: "Approve", reject: "Send back" };
    expect(reviewPatch("approve", "nice", EN).addNote?.body).toBe("[Approve]nice");
    expect(reviewPatch("approve", "", EN).addNote?.body).toBe("[Approve]");
    expect(reviewPatch("reject", "redo", EN).addNote?.body).toBe("[Send back]redo");
  });
});

describe("审批 badge 判据（isPendingApproval / isApproved）", () => {
  it("done 无 approvedAt = 待审批", () => {
    const it = item({ status: "done", approvedAt: null });
    expect(isPendingApproval(it)).toBe(true);
    expect(isApproved(it)).toBe(false);
  });

  it("done 有 approvedAt = 已通过", () => {
    const it = item({ status: "done", approvedAt: "2026-12-05T00:00:00Z" });
    expect(isPendingApproval(it)).toBe(false);
    expect(isApproved(it)).toBe(true);
  });

  it("非 done 一律不显示审批 badge", () => {
    for (const status of ["pending", "doing", "cancelled"] as const) {
      const it = item({ status, approvedAt: "2026-12-05T00:00:00Z" });
      expect(isPendingApproval(it)).toBe(false);
      expect(isApproved(it)).toBe(false);
    }
  });
});

// ───────────── 日期口径：本地日历日（2026-12-07 修） ─────────────

/**
 * ⭐ **为什么这条要锁源码而不是只测行为**
 *
 * 这个 bug 在 `TZ=UTC` 的机器上**不显现**：
 * `dateInputToIso("2026-12-15")` 得到 `2026-12-15T00:00Z`，UTC 日期就是 15，
 * 行为判据照样绿 —— 而用户在**东八区**看到的是 `12-14`（存的是 `12-14T16:00Z`）。
 *
 * ⇒ 主锁必须是「函数体里不许出现 `getUTC*`」这条**跟时区无关**的判据。
 * 行为那条留着，是为了在本地（Asia/Shanghai）真能抓到回归。
 */
describe("dueLabel 的日期口径必须跟 isoToDateInput / dateInputToIso 一致", () => {
  // ⚠️ 这里**不需要** @ts-expect-error —— 模块在文件开头那行已经用指令挡过了，
  //    这一行的 readFileSync 因此是 any 类型，不会再报 TS2307。
  //    （2026-12-07 第一版多写了一条，typecheck 报 TS2578「未使用的指令」才发现。）
  const src = readFileSync(new URL("./model.ts", import.meta.url), "utf8");
  const body = src.match(/export function dueLabel[\s\S]*?\n}/)?.[0] ?? "";
  // ⚠️ 必须剥注释：函数体里那段 `⚠️ 原来用 d.getUTC*()` 的**说明文字**自己就含 "getUTC"，
  //    不剥的话判据被自己的注释喂饱 —— 真代码改回 getUTC 也照样绿。
  //    （2026-12-07 第一版就这么假红了：红的是注释，不是代码。）
  const code = body
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l: string) => l.replace(/\/\/.*$/, ""))
    .join("\n");

  it("dueLabel 的函数体抓得到（锚点失效不许静默绿）", () => {
    expect(body.length, "抓不到函数体 ⇒ 下面那条判据会永远绿").toBeGreaterThan(100);
  });

  it("函数体里不许出现 `getUTC*`（那会让东八区少一天）", () => {
    expect(
      code,
      "dueLabel 用了 UTC 分量 ⇒ 「选 15 号」显示成 12-14（2026-12-07 Asia/Shanghai 实测复现）",
    ).not.toMatch(/getUTC/);
    // 自检：剥注释之后还剩下真代码，且**确实含有** dayOf —— 避免「剥过头 → 什么都匹配不到 → 永远绿」
    expect(code, "剥注释后 body 不该空").toContain("dayOf");
  });

  /**
   * ⚠️ **必须两条分支各验一次**，只验一条会漏。
   *
   * 2026-12-07 实测：`dueLabel` 里有两段各自取日期分量 ——
   *   ① 算日差的 `dayOf()`（管「今天/明天/逾期 N 天/N 天后」）
   *   ② 末尾给绝对日期的分支（管「超过 7 天」）
   * 当时只验了 ②（74 天，走绝对分支），于是「只把 ① 改回 getUTC」的半截回退
   * **只有源码判据变红、行为判据全绿**（实测 `1 failed | 63 passed`）。
   * 补上 ① 的分支之后，半截回退红 2 条。
   */
  it("往返（>7 天，走绝对日期分支）：选哪一天就显示哪一天", () => {
    const iso = dateInputToIso("2026-12-15");
    expect(iso, "dateInputToIso 应该拿到 ISO").not.toBe(null);
    expect(dueLabel(iso as string, Date.parse("2026-10-01T12:00:00+08:00"), L)).toBe("12-15");
  });

  it("往返（≤7 天，走 dayOf 日差分支）：3 天后就是 3 天后", () => {
    // now 固定 10-01 12:00 (+08)；选 10-04 ⇒ 应为「3 天后」。
    // 只把 dayOf 改回 getUTC 时：本地 10-04 00:00 = 10-03T16:00Z ⇒ 取 UTC 分量得 10-03
    // ⇒ 差 2 天 ⇒ 显示「2 天后」（实测红）。
    const iso = dateInputToIso("2026-10-04");
    expect(iso, "dateInputToIso 应该拿到 ISO").not.toBe(null);
    expect(dueLabel(iso as string, Date.parse("2026-10-01T12:00:00+08:00"), L)).toBe("3 天后");
  });

  it("往返（今天）：选今天就是「今天」，不是「昨天」", () => {
    const iso = dateInputToIso("2026-10-01");
    expect(dueLabel(iso as string, Date.parse("2026-10-01T12:00:00+08:00"), L)).toBe("今天");
  });
});

// ════════════════════════════════════════════════════════════════
// 右键菜单「派给 ▸」的值转换（2026-12-07）
// ════════════════════════════════════════════════════════════════

describe("assigneeMenuValue —— 真相(null) ⇄ 菜单值(\"\")", () => {
  it("未指派 → 空串（DOM 属性放不下 null）", () => {
    expect(assigneeMenuValue(null)).toBe("");
  });

  it("已指派原样通过（不许把 `user` 当空、把 agent 前缀吃掉）", () => {
    expect(assigneeMenuValue("user")).toBe("user");
    expect(assigneeMenuValue("agent:adai")).toBe("agent:adai");
  });

  it("菜单值就是 patch 值 —— 空串在两边都是「未指派」", () => {
    // ⚠️ 这条钉的是**为什么不需要反向转换**：
    //    `TodoItemPatch.assignee` 的契约是「空串 = 清空」（见类型注释），
    //    菜单的空串项喂给 patchItem 正好就是「清空」。多写一个反向函数
    //    反而会引入 `null` vs `""` 的第二套真相。
    for (const v of ["", "user", "agent:adai", "agent:小肆"]) {
      expect(assigneeMenuValue(v === "" ? null : v)).toBe(v);
    }
  });
});
