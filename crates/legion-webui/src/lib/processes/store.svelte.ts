/**
 * 后台任务的 store（issue #571 / #221）—— **薄薄一层**：调 IPC + 把结果接到 `$state`。
 *
 * ## ⚠️ 判据（`AGENTS.md` §5）：业务逻辑放纯函数，组件只管渲染
 *
 * 合流、分组、格式化、状态映射全在 `./model.ts`（有单测）。这个文件只做三件事：
 * 1. 定时调 `listProcesses` + `listWatchdogs`（两条独立的流）
 * 2. 把结果合流塞进 `$state`
 * 3. 记住「哪个 agent 的任务」和「面板开着没」
 *
 * ## ⭐ 两条流、一个面板（issue #221）
 *
 * 后台命令在 core 进程表，看门狗在独立 registry —— 后端是两套，前端在这一层
 * 用 `mergeTaskRows()` 合成一个 `TaskRow[]`，面板按 `kind` 分两组显示。
 * ⚠️ 合流是纯函数（model.ts），这里只负责把两条 IPC 的结果喂给它。
 *
 * ## ⚠️ 两条轮询频率，不是一个
 *
 * | 状态 | 间隔 | 为什么 |
 * |---|---|---|
 * | 面板开着 | 1 秒 | 用户正盯着看，数字要跟手 |
 * | 关着 | 5 秒 | 浮条上那个数字得对，但没人盯着它看 |
 *
 * 判据：**只拿廉价的那份**。`listProcesses` / `listWatchdogs` 都不带输出
 * （只有行 + 耗时），1 秒一次也不心疼；真正贵的 `processTail` 只在用户点开
 * 一行时拉（看门狗没有 tail，永远不拉）。
 *
 * ## ⚠️ 轮询**不是**唯一的刷新时机（issue #636）
 *
 * 只靠上面那两个间隔还不够：任务在第 T 秒起来，最坏要等到第 T+5 秒才被看见
 * —— 那段时间里它已经在跑了，界面上却没有痕迹。
 *
 * ⇒ 还有一个**事件驱动的补刷**：`ChatPane` 看着 [`processActivitySignal`]，
 * 一变就 `refresh()`。两个信号（工具调用数 / 消息条数）恰好对应「起了」
 * 和「结束了」两个提交点，用户看到胶囊变成秒级。
 *
 * 那个信号是**提示不是事实**（见 `model.ts` 的注释）：它只决定「要不要再拉一次」，
 * 拉回来什么永远以后端为准。
 *
 * ## ⚠️ 为什么不用事件（`domain:changed` 那套）
 *
 * todo 用事件是因为「数据住 Rust、**agent 改**、用户要看见」——
 * agent 改了数据前端没有任何别的办法知道。
 *
 * 而进程表 / 看门狗 registry 本来就时刻在变（进程自己会退出、看门狗每拍在扫），
 * 而且变化没有「提交点」。按需快照比「每次变化都 emit 一条」简单得多，
 * 也不用在壳里加观察者。
 *
 * 而且 `notify.rs` 那条 1 秒轮询线程是**给「结束通知」用的**
 * （它要把 `ProcessNotice` 插回 agent 的队列）—— 不该兼做 UI 刷新，
 * 那是两件事绑在一起。
 *
 * ⚠️ 但那条理由说的是「不需要跨进程事件」，**不是**「不需要主动刷新」。
 * #636 的修法是拿**前端本来就有的**聊天流当触发器（见上面的「不是唯一的
 * 刷新时机」）—— 既没在壳里加观察者，也没让通知线程兼差。
 */

import { ipc } from "$lib/ipc";
import {
  hasExpandableOutput,
  mergeTaskRows,
  watchdogTagFromId,
  type LiveProcess,
  type ProcessTail,
  type TaskRow,
  type WatchdogRow,
} from "./model";

/** 面板开着时的轮询间隔 —— 用户正盯着看。 */
const POLL_OPEN_MS = 1000;

/** 面板关着时的轮询间隔 —— 只要浮条上那个数字是对的就行。 */
const POLL_CLOSED_MS = 5000;

export function createProcessesStore() {
  /** 当前看的是哪个 agent 的任务（`null` = 还没选 / 全部） */
  let agentId = $state<string | null>(null);

  /** 面板开着没（开着就 1 秒轮询，关着 5 秒） */
  let open = $state(false);

  /** 活着的任务 + 活跃看门狗，合流后的统一行（后端已滤掉结束的） */
  let rows = $state<TaskRow[]>([]);

  /** 拉过至少一次没（区分「还没拉到」和「拉到了是空的」） */
  let loaded = $state(false);

  /**
   * 上一次拉失败的原因（空 = 没失败）。
   *
   * ⭐ 两条流各自失败的话，只记第一条原因（面板只有一处显示 error），
   * 但**两条的旧数据都留着** —— 见 refresh() 的注释。
   */
  let error = $state("");

  /**
   * ⭐ **展开的那几行**的尾巴（`id → ProcessTail`）。
   *
   * 只有 bash 行有 tail；看门狗行没有输出可展，永远不会进这个表。
   */
  let tails = $state<Record<string, ProcessTail | null>>({});

  /** 正在停的 id（按钮显示了 loading 态，也防重复点） */
  let stopping = $state<Record<string, boolean>>({});

  /** 已经在跑的定时器（`null` = 没在轮询） */
  let timer: ReturnType<typeof setInterval> | null = null;

  /** 上一次 `refresh()` 还在路上（非 `$state` —— 它不该引起重渲染） */
  let inflight = false;

  /**
   * 拉一次。
   *
   * ## ⚠️ 两条流**分别**处理失败，谁失败都不清空谁
   *
   * 后台命令和看门狗是两条独立的 IPC。一条失败（比如看门狗 registry 暂时读不到）
   * 不该让另一条的行也跟着消失 —— 那看起来像「所有任务都没了」，
   * 而实际上只是那一路这一秒没读到。失败只记 `error`，两路的行都留着。
   *
   * 做法是给每一路一个 `lastGood` 快照：这一路拉到了就更新、拉失败就用上次的，
   * 最后用 `mergeTaskRows()` 把两路的好数据合成 rows。
   *
   * ## ⚠️ 上一次没回来就**跳过**
   *
   * 调用方除了定时器，还有「聊天流一变就刷」（可能比定时器密得多）。
   * 不加这层保护，快速连续的信号会并发压一堆 IPC。
   *
   * 跳过是安全的：下一拍 / 下一个信号会再来，而且界面显示的是上一次的真相。
   */
  async function refresh() {
    if (inflight) return;
    inflight = true;
    try {
      // 两路各自 catch：一路失败不影响另一路的行
      const processes = await ipc
        .call("listProcesses", { agent: agentId })
        .catch((e) => {
          if (!error) error = e instanceof Error ? e.message : String(e);
          return currentProcesses;
        });
      const watchdogs = await ipc
        .call("listWatchdogs", { agent: agentId })
        .catch((e) => {
          if (!error) error = e instanceof Error ? e.message : String(e);
          return currentWatchdogs;
        });

      currentProcesses = processes;
      currentWatchdogs = watchdogs;
      rows = mergeTaskRows(processes, watchdogs);
      if (!error) loaded = true;

      // ⚠️ 任务没了就把它那份 tail 也丢掉（否则内存里攒垃圾）
      const alive = new Set(rows.map((r) => r.id));
      for (const id of Object.keys(tails)) {
        if (!alive.has(id)) delete tails[id];
      }
    } finally {
      inflight = false;
    }
  }

  /** 上一次成功拉到的两路快照（某一路失败时用它兜底，不清空）。 */
  let currentProcesses: LiveProcess[] = [];
  let currentWatchdogs: WatchdogRow[] = [];

  /**
   * 换 agent（每个聊天只看自己的任务）。
   *
   * ⚠️ 换 agent 必须**清掉旧数据**：否则新 agent 的聊天里会闪一下
   * 上一个 agent 的任务（而且它们可能长得一样，用户根本看不出是错的）。
   */
  function setAgent(id: string | null) {
    if (id === agentId) return;
    agentId = id;
    rows = [];
    currentProcesses = [];
    currentWatchdogs = [];
    tails = {};
    error = "";
    loaded = false;
    void refresh();
  }

  /** 暂停轮询（组件卸载 / 切走时调）。 */
  function pause() {
    if (timer !== null) {
      clearInterval(timer);
      timer = null;
    }
  }

  /**
   * 启动轮询（幂等 —— 重复调不会起两个定时器）。
   *
   * ⚠️ 为什么间隔要重算：面板开着和关着的频率不同（见文件头那张表）。
   * 所以每次 `setOpen` 变化都要重建定时器。
   *
   * ⚠️ **必须立刻拉一次**（issue #636）：只挂 `setInterval` 的话，
   * 组件挂载 / 面板刚打开时第一帧是空的，要等一整拍（关着时 5 秒）才出现内容。
   */
  function resume() {
    pause();
    const ms = open ? POLL_OPEN_MS : POLL_CLOSED_MS;
    timer = setInterval(() => void refresh(), ms);
    void refresh();
  }

  /**
   * 面板开 / 关。
   *
   * ⚠️ 关的时候要**把 tails 清掉**：用户关掉面板意味着「我不看了」，
   * 留着那几份尾巴既占内存又可能在下次打开时闪出旧内容。
   */
  function setOpen(v: boolean) {
    if (v === open) return;
    open = v;
    if (!v) tails = {};
    resume();
  }

  /**
   * 展开 / 收起一行。
   *
   * ⚠️ 看门狗行**没有输出可展**（registry 不存累积输出）—— 直接 return，
   * 不给它拉 tail，也不在 tails 里给它占位。
   *
   * ⚠️ bash 行收起时也删掉 tail：`Trace.Collapsible` 收起后内容不显示了，
   * 留着只会在下次展开时闪一帧旧内容（新的还在路上）。
   */
  async function toggleRow(row: TaskRow): Promise<void> {
    if (row.kind !== "bash") return;
    const p = row.live;
    if (!hasExpandableOutput(p.row)) return; // 没输出过 —— 不给箭头，也不拉

    const id = row.id;
    if (id in tails) {
      delete tails[id];
      return;
    }

    try {
      const snap = await ipc.call("processTail", { id });
      // ⚠️ `null` = 没这个 id（被 reap 了）—— 存 null 而不是不存，
      //    这样界面能显示「取不到输出」而不是一直转圈
      tails[id] = snap;
    } catch {
      tails[id] = null;
    }
  }

  /**
   * 停掉一个任务。
   *
   * ## ⚠️ 按 kind 路由到不同的 IPC（issue #221）
   *
   * - `wdg:` 前缀 ⇒ 看门狗，按 tag 调 `stopWatchdog`（置取消位 + 停线程）
   * - 其余 ⇒ bash 进程，按 `proc_` id 调 `stopProcess`（杀整棵进程树）
   *
   * 两条路都是「停完 agent 会收到通知、能重跑」，所以都不弹二次确认。
   *
   * ## ⚠️ 成功之后**不自己从 rows 里删**
   *
   * 删了会跟后端的真相对不上（万一 stop 其实失败了，界面却已经把它藏了）。
   * 直接 `refresh()` —— 后端只返回活的，停掉的自然就不在列表里了。
   */
  async function stop(id: string): Promise<void> {
    if (stopping[id]) return;
    stopping[id] = true;
    try {
      const tag = watchdogTagFromId(id);
      if (tag !== null) {
        await ipc.call("stopWatchdog", { tag });
      } else {
        await ipc.call("stopProcess", { id });
      }
      delete tails[id];
      await refresh();
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      delete stopping[id];
    }
  }

  /** 浮条上那个数字 —— **只数活着的**（后端已经滤过，这里不再判断）。 */
  const count = $derived(rows.length);

  /** 当前 agent 有没有任务（浮条按钮的显示条件）。 */
  const hasAny = $derived(rows.length > 0);

  return {
    get agentId() {
      return agentId;
    },
    get open() {
      return open;
    },
    get rows() {
      return rows;
    },
    get count() {
      return count;
    },
    get hasAny() {
      return hasAny;
    },
    get loaded() {
      return loaded;
    },
    get error() {
      return error;
    },
    get tails() {
      return tails;
    },
    get stopping() {
      return stopping;
    },
    setAgent,
    setOpen,
    refresh,
    resume,
    pause,
    toggleRow,
    stop,
  };
}

export type ProcessesStore = ReturnType<typeof createProcessesStore>;
