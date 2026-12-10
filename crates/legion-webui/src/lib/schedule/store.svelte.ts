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
import { DEFAULT_RANGE } from "./model";
import type {
  Alarm,
  AlarmInputPayload,
  AlarmPatchInput,
  ScheduleBoard,
  ScheduleDay,
  ScheduleLoadState,
  ScheduleRange,
  WriteOutcome,
} from "./model";

/** 读数据的状态 —— ⚠️ `error` 和 `empty` **不是一回事**。 */
export type { ScheduleLoadState };

function createScheduleStore() {
  /**
   * 三个范围之一 —— **定死**，不做日/周/月/年四视图。
   *
   * ⚠️ 初值只能从 `model.ts::DEFAULT_RANGE` 来。这里曾经自己写了一个 `"today"`，
   * 而面板写的是 `"nextMonth"` —— 同一件事两个初值，靠面板挂载时一次
   * `setRange()` 去弥合，于是每开一次面板都白白多一次 IPC。
   */
  let range = $state<ScheduleRange>(DEFAULT_RANGE);
  /** 只显示某条泳道；`null` = 全部。 */
  let agentFilter = $state<string | null>(null);

  /**
   * 默认隐藏「耗尽」的闹钟 —— 它们再也不会响，占着屏幕只是噪音。
   *
   * ⚠️ 这是界面状态，跟着 `range` 一样放 store（组件卸载会丢 `$state`）。
   * 判据「耗尽」在 `model.ts::isExhausted`，只看时间、**不看 enabled** ——
   * 手动关掉一条还没到点的闹钟不算耗尽，打开开关能把它找回来。
   */
  let showExhausted = $state(false);

  /**
   * ⭐ **后端返回的那一整份，只存这一个。**
   *
   * 以前这里存三份（`alarms` / `days` / `skipped`），可它们本来就是 board 的三个字段 ——
   * 三份都是派生值，存了就各自会漂。现在只存 board，那三个是 getter。
   *
   * ⚠️ 面板要靠**引用稳定**来避免每帧重渲染：`get board()` 必须返回同一个对象，
   *    不能在这里现拼一个新对象（那等于每帧都「数据变了」）。
   */
  let board = $state<ScheduleBoard>({ alarms: [], days: [], skipped: [] });

  /**
   * ⭐ 手上这份 `board` 是**哪次 `range`** 取到的；`null` = 从来没成功过。
   *
   * ⚠️ 只为了回答一个问题：刷新失败时，手上这份数据**还能不能画**。
   *
   * | 情况 | 能不能画 |
   * |---|---|
   * | `boardRange === range` | 能 —— 旧但没跑题（只是可能不新鲜） |
   * | `boardRange !== range` | **不能** —— 用户切了范围，这是另一张板，昼期列名全不对 |
   *
   * 没有它就只能二选一：要么失败就白白（抵消了「保留旧数据」的用意），
   * 要么有数据就画（画出一张不属于当前范围的表，比空更骗人）。
   * 判断落在 `model.ts::panelData`（纯函数，有四象限测试）。
   */
  let boardRange = $state<ScheduleRange | null>(null);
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
   * 撞上那一刻最顺手的「修法」是往内联类型上补两个字段 —— 那是把第二份形状
   * 再养大一点，下次照样漂。**形状只许有一个来源：`./model.ts`。**
   *
   * ⇒ 现在连 `days` / `skipped` / `alarms` 三个 `$state` 都不要了：它们本来就是
   * `board` 的字段，存三份等于三个会各自漂的派生值。**只存 board，其余是 getter。**
   */

  let state = $state<ScheduleLoadState>("idle");
  let error = $state<string | null>(null);

  /**
   * 写操作版本号 —— **只给面板触发快通道重算用**（不是数据）。
   *
   * 快通道下面板读的是 `quickBoard(range)`，而写操作改的是 mock 的模块级 alarms：
   * 两者没有响应式连接，不 ++ 的话点了开关界面不动。真机上 board 本身会变，
   * 这个计数是冗余依赖、无害。判据 `wire.test.ts` 钉 board 表达式时把它当逗号前导。
   */
  let boardRev = $state(0);

  /** 界面上选中的那条（右侧详情 / 编辑）。 */
  let selectedId = $state<string | null>(null);

  /**
   * 待删除确认的那条（`RemoveDialog` 读它）。`null` = 没有确认框。
   *
   * ⚠️ 是**界面状态**，跟 `selectedId` 一起放 store —— 面板卸载仍记得，
   * 也方便 `RemoveDialog` 这个独立组件读到（它不接收 prop）。
   */
  let removeTarget = $state<Alarm | null>(null);
  /** 删除失败的 `WriteOutcome`（物理删没有回收站，失败必须显示在框里）。界面按 kind 查消息表。 */
  let removeError = $state<Exclude<WriteOutcome, { kind: "ok" }> | null>(null);

  /**
   * 重新取一遍。
   *
   * ⚠️ **不动** `range` / `agentFilter` / `selectedId` —— 见文件头。
   */
  async function refresh() {
    // 只有第一次（或上次失败）才进 loading：全量刷新时闪一下「加载中」
    // 比不闪更糟（用户会以为界面重来了）。
    if (state !== "ready") state = "loading";
    // 这一刻问的是哪个范围 —— 请求飞在路上时用户可能又切了
    const asked: ScheduleRange = range;
    try {
      const next = await ipc.call("scheduleBoard", {
        ...(agentFilter ? { agentId: agentFilter } : {}),
        range: asked,
      });
      // 先定归属再赋值：两个 `$state` 的更新顺序可能是两帧
      boardRange = asked;
      board = next;
      state = "ready";
      error = null;
    } catch (e) {
      // ⚠️ 保留上一次的数据（`board` / `boardRange` 都不动）：失败时把面板变白白，
      // 用户会以为「我的闹钟都没了」。能不能画由 `panelData` 按
      // 「这份数据属不属于当前 range」定，不是一刀切。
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

  /** 开 / 关「显示已耗尽」。纯界面过滤，不碰数据、不重新取数。 */
  function setShowExhausted(next: boolean) {
    showExhausted = next;
  }

  async function create(input: AlarmInputPayload): Promise<Alarm> {
    const a = await ipc.call("createScheduleAlarm", { input });
    // ⚠️ 跟 remove / setEnabled 一样：快通道面板只读 boardRev（不读 board），
    //    建完 mock 的模块级 alarms 变了、不 ++ 界面就不重算（用户以为没建成）。
    //    真机上 board 本身会变，这个 ++ 是冗余依赖、无害。
    boardRev += 1;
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
    // ⚠️ 先 ++ 再 refresh：快通道的面板只读 boardRev（不读 board），必须让它在写后重算
    if (out.kind === "ok") {
      boardRev += 1;
      await refresh();
    }
    return out;
  }

  /** ⭐ 开关（最高频的动作，单独一条命令 —— 不走 `patch` 全量）。 */
  async function setEnabled(id: string, enabled: boolean): Promise<WriteOutcome> {
    const out = await ipc.call("setScheduleAlarmEnabled", { id, enabled });
    if (out.kind === "ok") {
      boardRev += 1;
      await refresh();
    }
    return out;
  }

  function requestRemove(a: Alarm): void {
    removeTarget = a;
    removeError = null;
  }

  function cancelRemove(): void {
    removeTarget = null;
    removeError = null;
  }

  /** 确认删除。失败**不关框** —— 错误显示在它自己的上下文里。 */
  async function confirmRemove(): Promise<boolean> {
    if (!removeTarget) return false;
    removeError = null;
    const out = await remove(removeTarget.id);
    if (out.kind !== "ok") {
      // 不产文案（纯逻辑层不写用户文案）：只记 reason，界面去消息表查。
      removeError = out;
      return false;
    }
    removeTarget = null;
    return true;
  }

  return {
    get range() {
      return range;
    },
    get agentFilter() {
      return agentFilter;
    },
    get showExhausted() {
      return showExhausted;
    },
    get alarms() {
      return board.alarms;
    },
    get days() {
      return board.days;
    },
    get skipped() {
      return board.skipped;
    },
    /**
     * 整份 board（面板直接吃它）。
     *
     * ⚠️ **返回同一个引用**，不现拼。上面三个 getter 都是它的字段。
     */
    get board() {
      return board;
    },
    /**
     * 手上这份 board 是哪次 `range` 的 —— `null` = 从未成功。
     *
     * 面板拿它决定「刷新失败时这份旧数据还能不能画」。
     */
    get boardRange() {
      return boardRange;
    },
    get boardRev() {
      return boardRev;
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
    get removeTarget() {
      return removeTarget;
    },
    get removeError() {
      return removeError;
    },
    refresh,
    setRange,
    setAgentFilter,
    setShowExhausted,
    create,
    update,
    remove,
    setEnabled,
    requestRemove,
    cancelRemove,
    confirmRemove,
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
