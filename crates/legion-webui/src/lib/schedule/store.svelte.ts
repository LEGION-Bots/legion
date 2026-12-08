/**
 * 闹钟的 store —— **薄薄一层**：调 IPC + 把结果接到 `$state`。
 *
 * ## ⚠️ 判据（AGENTS.md §5）：业务逻辑放纯函数，组件只管渲染
 *
 * 这里**不做任何推导**：
 *
 * | 想知道 | 去哪 |
 * |---|---|
 * | 某个点落在哪一天 | **后端**（`scheduleBoard` 已经切好格子） |
 * | 按泳道分组、行内怎么排 | `./model.ts::groupByAgent`（有单测） |
 * | 「它现在还会响吗」 | `./model.ts::alarmState`（有单测） |
 *
 * 这个文件只做三件事：调 `ipc.call`、把结果塞进 `$state`、记住界面状态
 * （选了哪个范围 / 哪条被展开 —— **组件卸载会丢 `$state`**，所以必须在 store 里）。
 *
 * ## ⚠️ 「全量刷新」不等于「界面重来」
 *
 * 跟 todoStore 同一条纪律（煊 2026-10-21）：`refresh()` 只换**数据**，
 * 不动 `range` / `selectedId` 这些**界面状态**。
 * ⇒ agent 建了一个闹钟，面板就地多一行，而不是「刷一下、滚回顶部」。
 */

import { ipc } from "$lib/ipc";
import type { Alarm, AlarmInputPayload, AlarmPatchInput, ScheduleDay, ScheduleRange, WriteOutcome } from "./model";

/** 读数据的状态 —— ⚠️ `error` 和 `empty` **不是一回事**。 */
export type ScheduleLoadState = "idle" | "loading" | "ready" | "error";

function createScheduleStore() {
  /** 三个范围之一 —— **定死**，不做日/周/月/年四视图。 */
  let range = $state<ScheduleRange>("today");
  /** 只显示某条泳道；`null` = 全部。 */
  let agentFilter = $state<string | null>(null);

  let alarms = $state<Alarm[]>([]);
  /**
   * 按本地日切好的格子（**后端切**，这里只搬）—— 见 `model.ts::ScheduleDay`。
   *
   * ⚠️ **必须用 `ScheduleDay`，不许在这里内联手写一遍形状。**
   *
   * 这里曾经内联过 `{ startAt, endAt, points: {...}[], truncated }` —— 少了两样：
   * `counts`（每格按 alarm 的次数）和每个点上的 `fired`。写成内联后
   * `days = board.days` 是**宽赋窄**，结构子类型合法 ⇒ `tsc` 一声不响，
   * 直到有人从 `days` 里读 `counts` 才红。t3 合完 #1415 逐个核对照出来的。
   *
   * 撞上那一刻最顺手的「修法」是往这份内联类型上补两个字段 —— 那是把第二份形状
   * 再养大一点，下次照样漂。**形状只许有一个来源：`./model.ts`。**
   */
  let days = $state<ScheduleDay[]>([]);
  /** 读不出来的行 —— **空才是正常的**。非空要如实显示（不能装作它们不存在）。 */
  let skipped = $state<{ id: string; error: string }[]>([]);

  let state = $state<ScheduleLoadState>("idle");
  let error = $state<string | null>(null);

  /** 界面上选中的那条（右侧详情 / 编辑）。 */
  let selectedId = $state<string | null>(null);

  /**
   * 重新取一遍。
   *
   * ⚠️ **不动** `range` / `agentFilter` / `selectedId` —— 见文件头。
   */
  async function refresh() {
    // 只有第一次（或上次失败）才进 loading：全量刷新时闪一下「加载中」
    // 比不闪更糟（用户会以为界面重来了）。
    if (state !== "ready") state = "loading";
    try {
      const board = await ipc.call("scheduleBoard", {
        ...(agentFilter ? { agentId: agentFilter } : {}),
        range,
      });
      alarms = board.alarms;
      days = board.days;
      skipped = board.skipped;
      state = "ready";
      error = null;
    } catch (e) {
      // ⚠️ 保留上一次的数据（`alarms` 不清空）：失败时把面板变白，
      // 用户会以为「我的闹钟都没了」。
      state = "error";
      error = e instanceof Error ? e.message : String(e);
    }
  }

  async function setRange(next: ScheduleRange) {
    range = next;
    await refresh();
  }

  async function setAgentFilter(next: string | null) {
    agentFilter = next;
    await refresh();
  }

  async function create(input: AlarmInputPayload): Promise<Alarm> {
    const a = await ipc.call("createScheduleAlarm", { input });
    await refresh();
    return a;
  }

  async function update(id: string, patch: AlarmPatchInput): Promise<WriteOutcome> {
    const out = await ipc.call("updateScheduleAlarm", { id, patch });
    if (out.kind === "ok") await refresh();
    return out;
  }

  async function remove(id: string): Promise<WriteOutcome> {
    const out = await ipc.call("deleteScheduleAlarm", { id });
    // 选中项被删了 ⇒ 把选中态一起清掉，否则详情面板会停在一条不存在的记录上
    if (out.kind === "ok" && selectedId === id) selectedId = null;
    if (out.kind === "ok") await refresh();
    return out;
  }

  /** ⭐ 开关（最高频的动作，单独一条命令 —— 不走 `patch` 全量）。 */
  async function setEnabled(id: string, enabled: boolean): Promise<WriteOutcome> {
    const out = await ipc.call("setScheduleAlarmEnabled", { id, enabled });
    if (out.kind === "ok") await refresh();
    return out;
  }

  return {
    get range() {
      return range;
    },
    get agentFilter() {
      return agentFilter;
    },
    get alarms() {
      return alarms;
    },
    get days() {
      return days;
    },
    get skipped() {
      return skipped;
    },
    get state() {
      return state;
    },
    get error() {
      return error;
    },
    get selectedId() {
      return selectedId;
    },
    set selectedId(v: string | null) {
      selectedId = v;
    },
    refresh,
    setRange,
    setAgentFilter,
    create,
    update,
    remove,
    setEnabled,
  };
}

/**
 * ⭐ **模块级单例** —— `change-wire.ts` 要靠它刷新（那个文件在模块层，
 * 拿不到 `App.svelte` 里造的东西）。
 *
 * ⚠️ 测试里想隔离就 `createScheduleStore()` 造一个新的（导出了）。
 */
export const scheduleStore = createScheduleStore();

/** 给测试 / 多实例用（`scheduleStore` 就是它的一个实例）。 */
export { createScheduleStore };
