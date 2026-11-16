/**
 * 后台任务的 store（issue #571）—— **薄薄一层**：调 IPC + 把结果接到 `$state`。
 *
 * ## ⚠️ 判据（`AGENTS.md` §5）：业务逻辑放纯函数，组件只管渲染
 *
 * 分组、格式化、状态映射全在 `./model.ts`（有单测）。这个文件只做三件事：
 * 1. 定时调 `ipc.call("listProcesses")`
 * 2. 把结果塞进 `$state`
 * 3. 记住「哪个 agent 的任务」和「面板开着没」
 *
 * ## ⚠️ 两条轮询频率，不是一个
 *
 * | 状态 | 间隔 | 为什么 |
 * |---|---|---|
 * | 面板开着 | 1 秒 | 用户正盯着看，数字要跟手 |
 * | 关着 | 5 秒 | 浮条上那个数字得对，但没人盯着它看 |
 *
 * 判据：**只拿廉价的那份**。`listProcesses` 不带输出（`LiveProcess` 只有行 +
 * 耗时），所以 1 秒一次也不心疼；真正贵的 `processTail` 只在用户点开一行时拉。
 *
 * ## ⚠️ 为什么不用事件（`domain:changed` 那套）
 *
 * todo 用事件是因为「数据住 Rust、**agent 改**、用户要看见」——
 * agent 改了数据前端没有任何别的办法知道。
 *
 * 而进程表**本来就时刻在变**（进程自己会退出），而且变化没有「提交点」。
 * 按需快照比「每次变化都 emit 一条」简单得多，也不用在壳里加观察者。
 *
 * 而且 `notify.rs` 那条 1 秒轮询线程是**给「结束通知」用的**
 * （它要把 `ProcessNotice` 插回 agent 的队列）—— 不该兼做 UI 刷新，
 * 那是两件事绑在一起。
 */

import { ipc } from "$lib/ipc";
import { hasExpandableOutput, type LiveProcess, type ProcessTail } from "./model";

/** 面板开着时的轮询间隔 —— 用户正盯着看。 */
const POLL_OPEN_MS = 1000;

/** 面板关着时的轮询间隔 —— 只要浮条上那个数字是对的就行。 */
const POLL_CLOSED_MS = 5000;

export function createProcessesStore() {
  /** 当前看的是哪个 agent 的任务（`null` = 还没选 / 全部） */
  let agentId = $state<string | null>(null);

  /** 面板开着没（开着就 1 秒轮询，关着 5 秒） */
  let open = $state(false);

  /** 活着的任务（后端已经滤掉结束的了） */
  let rows = $state<LiveProcess[]>([]);

  /** 拉过至少一次没（区分「还没拉到」和「拉到了是空的」） */
  let loaded = $state(false);

  /** 上一次拉失败的原因（空 = 没失败） */
  let error = $state("");

  /**
   * ⭐ **展开的那几行**的尾巴（`id → ProcessTail`）。
   *
   * ## 为什么只缓存展开的
   *
   * 用户可能同时展开两三个；但**绝不会**全部展开（列表只显示活着的，通常 1–5 个）。
   * 全量缓存等于每次 `listProcesses` 之后都想「要不要给每行补内容」——
   * 那就变成「列表带 tail」了，正是要避免的那个成本。
   *
   * ⚠️ 只放**用户主动点开的**那几行。
   */
  let tails = $state<Record<string, ProcessTail | null>>({});

  /** 正在停的 id（按钮显示了 loading 态，也防重复点） */
  let stopping = $state<Record<string, boolean>>({});

  /** 已经在跑的定时器（`null` = 没在轮询） */
  let timer: ReturnType<typeof setInterval> | null = null;

  /**
   * 拉一次。
   *
   * ## ⚠️ 失败**不清空已有数据**
   *
   * 一次失败的轮询不该让面板突然变空 —— 那看起来像「所有任务都没了」，
   * 而实际上只是「这一秒没读到」。失败只记 `error`，行留着。
   */
  async function refresh() {
    try {
      const list = await ipc.call("listProcesses", { agent: agentId });
      rows = list;
      error = "";
      loaded = true;

      // ⚠️ 任务没了就把它那份 tail 也丢掉（否则内存里攒垃圾）
      const alive = new Set(list.map((p) => p.row.id));
      for (const id of Object.keys(tails)) {
        if (!alive.has(id)) delete tails[id];
      }
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      // ⚠️ 行不动 —— 见上面那段注释
    }
  }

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
    tails = {};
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
   */
  function resume() {
    pause();
    const ms = open ? POLL_OPEN_MS : POLL_CLOSED_MS;
    timer = setInterval(() => void refresh(), ms);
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
   * ⚠️ **收起也删掉 tail**：`Trace.Collapsible` 收起后内容不显示了，
   * 留着只会在下次展开时闪一帧旧内容（新的还在路上）。
   */
  async function toggleRow(row: LiveProcess): Promise<void> {
    if (!hasExpandableOutput(row.row)) return; // 没输出过 —— 不给箭头，也不拉

    const id = row.row.id;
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
   * ## ⚠️ 成功之后**不自己从 rows 里删**
   *
   * 删了会跟后端的真相对不上（万一 stop 其实失败了，界面却已经把它藏了）。
   * 直接 `refresh()` —— 后端只返回活的，停掉的自然就不在列表里了。
   *
   * ## ⚠️ 不弹二次确认
   *
   * 三个理由：① agent 会收到「已停止」通知，能重跑；
   * ② 进程表在内存里，丢掉一条记录不丢数据；
   * ③ 这个面板就是用来快速清理的，每行都确认会让它变难用。
   */
  async function stop(id: string): Promise<void> {
    if (stopping[id]) return;
    stopping[id] = true;
    try {
      await ipc.call("stopProcess", { id });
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
