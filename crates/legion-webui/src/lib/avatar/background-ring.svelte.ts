/**
 * ⭐ **侧栏那道环的第二路输入** —— 谁还有后台任务在跑（issue #972）。
 *
 * ## 为什么要有这个文件（不能直接读 `processes` 那个 store）
 *
 * `createProcessesStore()` 的实例住在 `ChatPane` 里，`agentId` **固定为当前会话**
 * —— 它回答的是「**我打开的这个人**手上有什么任务」。而侧栏要的是
 * 「**一排所有人**各自还有什么任务在跑」。
 *
 * | | 要什么 | 数据源 |
 * |---|---|---|
 * | `ChatPane` / 后台任务面板 | 当前 agent（`agent: chat.agentId`） | `createProcessesStore()` |
 * | 侧栏八个头像的环 | **全部**（`agent: null`） | 本文件 |
 *
 * ## ⚠️ 为什么不去改 `processes/store.svelte.ts` 把它做成单例全量
 *
 * 那是 t2 的地盘（#571 / #636–638 / #883 都是他），而且**合并两个消费者要付代价**：
 *
 * - 面板要 1 秒（用户正盯着看），侧栏 5 秒就够
 * - 面板要 tail（展开一行去拉），侧栏永远不要
 * - 面板的 key 是「当前 agent」，侧栏要不分 agent
 *
 * ⇒ 硬合会逼出一堆「模式参数」。而这条 IPC 是**本地同步查询**、
 * `LiveProcess` 只有行 + 耗时（**不带输出**，见 `contract.ts` 那段注释），
 * 多一条 5 秒轮询的代价是几微秒量级 —— 不值得为它动别人的模块。
 *
 * 判据本身（`hasLiveBackground` / `isRingBusy`）在 `phase.ts` 里，是纯函数；
 * 将来真要重构成单例全量（issue #972 的 B 方案），**改这里、判据不用动**。
 *
 * ## ⚠️ 一条查过的事实：多发几次 `listProcesses` 不影响通知
 *
 * `list_live()` 里面会 `reconcile_locked`（`try_wait` 对账）+ `notify::fire`，
 * 看着像是「谁调谁触发通知」。实际上：
 *
 * - `reconcile_locked` 对已经是终态的行 **`continue`**，不会重复 push
 * - 而且 `notify.rs` 自己有一条 **1 秒 `SWEEP_INTERVAL` 的常驻线程**在跑
 *   `tick()`（`sweep_finished` → `fire`），跟 UI 有没有调完全无关
 *
 * ⇒ 这条 5 秒轮询**不改变** `ProcessNotice` 的时机，也不改变次数。
 * （这是查过 `registry.rs:699` 和 `notify.rs:182` 得来的，不是假设。）
 */

import { ipc } from "$lib/ipc";
import type { LiveProcess, WatchdogRow } from "$lib/processes/model";

/**
 * 轮询间隔。
 *
 * ## 为什么是 5 秒
 *
 * 两个边界一起定出来的：
 *
 * | 边界 | 要求 | 5 秒够不够 |
 * |---|---|---|
 * | 任务结束了环得停（验收 2） | 「5 秒内」 | 最坏 5 秒，正好 |
 * | 端到端**延迟**（环什么时候开始转） | 人不会觉得"它明明在跑却不转" | 5 秒内能接受 —— 起一个后台任务到「人注意到环」本来就有一段时间 |
 *
 * 面板那边是 1 秒，因为用户正**盯着**它看、等着数字变。
 * 侧栏的环是**余光扫到**的东西，5 秒的采样对它足够，而且省 80% 的调用。
 */
export const BACKGROUND_RING_POLL_MS = 5000;

export function createBackgroundRings(pollMs: number = BACKGROUND_RING_POLL_MS) {
  /**
   * 全部 agent 的活任务（后端 `list_live` 已滤掉终态的）。
   *
   * ⚠️ 初值是 `[]` 而不是 `null`：这里**不用 `null` 表示"还没拉到"** ——
   * 那层语义留给判据的入参（`hasLiveBackground` 接受 `null`），
   * 这个 store 只负责"我手上最新的一份是这些"。首帧空数组 ⇒ 环不转 ⇒
   * 拉到之后该转的自然会转，中间没有"转了一下又停"的闪。
   */
  let rows = $state<LiveProcess[]>([]);

  /**
   * 全部 agent 的活跃 watchdog（看门狗在独立 registry，不在 `listProcesses`）。
   * 初值 `[]` 同 rows：首帧空 ⇒ 环不转，拉到后该转的自己转，没有闪烁。
   */
  let watchdogs = $state<WatchdogRow[]>([]);

  let timer: ReturnType<typeof setInterval> | null = null;

  /**
   * 上一次 `refresh()` 还在路上。
   *
   * ⚠️ 非 `$state` —— 它不该引起重渲染，只是防并发压一堆请求。
   * 跟 `processes/store.svelte.ts` 里那个 `inflight` 同一个理由。
   */
  let inflight = false;

  /**
   * 拉一次。
   *
   * ## ⚠️ 失败**不清空**
   *
   * 一次失败不代表"所有任务都没了"，只代表"这一拍没读到"。
   * 清空的话环会**闪一下停**，然后下一拍又转 —— 那是肉眼能看见的假动作。
   * 保留上一次的真相，陈旧 5 秒，比跳变诚实。
   */
  async function refresh(): Promise<void> {
    if (inflight) return;
    inflight = true;
    try {
      // `agent: null` = 全部（`list_live(None)`），见 contract.ts 的注释
      try {
        rows = await ipc.call("listProcesses", { agent: null });
      } catch {
        // 见上面「失败不清空」—— 两条流各自保住上一次的真相，互不影响
      }
      // 看门狗独立 registry，不在进程表 —— 单独一条流拉（agent: null = 全量）
      try {
        watchdogs = await ipc.call("listWatchdogs", { agent: null });
      } catch {
        // 同上：读不到 watchdog 不代表「没人挂看门狗」，保住上一拍
      }
    } finally {
      inflight = false;
    }
  }

  /**
   * 开始轮询（幂等 —— 重复调不会起第二个定时器）。
   *
   * ⚠️ 立刻拉一次，不等第一个 5 秒：否则打开应用后头 5 秒，
   * 明明有后台任务在跑的 agent 也显示成闲着。
   */
  function start(): void {
    if (timer) return;
    void refresh();
    timer = setInterval(() => void refresh(), pollMs);
  }

  /** 停轮询（组件卸载时调 —— 不清的话关窗后还在打 IPC）。 */
  function stop(): void {
    if (timer) {
      clearInterval(timer);
      timer = null;
    }
  }

  return {
    /** 最新的全量活任务（判据的入参，见 `phase.ts::hasLiveBackground`） */
    get rows() {
      return rows;
    },
    /** 最新的全量活跃 watchdog（判据入参，见 `phase.ts::hasActiveWatchdog`） */
    get watchdogs() {
      return watchdogs;
    },
    /** 现在在轮询没（调试 / 测试用） */
    get running() {
      return timer !== null;
    },
    start,
    stop,
    refresh,
  };
}

export type BackgroundRings = ReturnType<typeof createBackgroundRings>;
