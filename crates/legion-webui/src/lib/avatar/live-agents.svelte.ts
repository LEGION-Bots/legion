/**
 * ⭐ **不靠 chatStore 也知道谁在跑** —— 侧栏环的第三条输入（issue #1109）。
 *
 * 判据全在 `live-agents.ts`（纯函数，可单测）；这个文件只做三件带副作用的事：
 * 订阅 `agent:stream`、写 `$state`、按时对账。跟 `background-ring.svelte.ts`
 * 同一个分工（那边是轮询 `listProcesses`，这边是订阅事件流）。
 *
 * ## 为什么要自己订阅一份
 *
 * `chatStore` 已经订了同一个事件名，但那一路在 `route()` 里对**没打开过的
 * agent** 直接早退（见 `live-agents.ts` 文件头）。`ipc.listen` 三种适配器
 * 都支持多个 handler（tauri 原生多监听 / mock 是 `Set<handler>`），
 * 所以再订一份互不影响。
 *
 * ## ⚠️ 只读 `e.type` / `e.agentId` / `e.turnId`
 *
 * `delta` / `thinkingDelta` 带着正文，`toolCall` 带着 `args` —— 这些**一个
 * 字节都不存**。这份 store 的存在目的只有「环转不转」（有测试钉住字段集）。
 */

import { ipc } from "$lib/ipc";
import type { AgentStreamEvent } from "$lib/ipc/contract";
import type { UnlistenFn } from "$lib/ipc/types";
import {
  IDLE_STATE,
  isLiveBusy,
  reduceLive,
  shouldClearOnReconcile,
  type LiveAgentState,
} from "./live-agents";

/**
 * 对账间隔。
 *
 * ## 为什么需要它（不是「多此一举」）
 *
 * 事件驱动天生漏得掉一条：`done` 没到 / 订阅晚了一步 / 事件被丢弃，
 * 状态就**永久卡在忙**。那种环会一直转，用户没有任何办法让它停 ——
 * 比修之前更糟（修之前是"永远不转"，至少不撒谎）。
 *
 * ⇒ 每 5 秒只对「本路认为忙」的那几个 agent 问一次后端真值
 * （`agentIsBusy` 是本地同步查询，几个 agent 也就几微秒），后端说不忙就清。
 *
 * 为什么是 5 秒：跟 `BACKGROUND_RING_POLL_MS` 对齐 —— 环是余光扫到的东西，
 * 5 秒的纠错延迟看不出来；串行请求也只在真有人忙的时候发（多数时候 0 个）。
 */
export const LIVE_AGENT_RECONCILE_MS = 5000;

export function createLiveAgents(reconcileMs: number = LIVE_AGENT_RECONCILE_MS) {
  /**
   * `agentId → 状态`。
   *
   * ⚠️ 值只放 `LiveAgentState` 那三项（`phase` / `turnId` / `at`）。
   * 没有记录 ⇒ 从没收到过它的事件 ⇒ `isLiveBusy` 返回 `false`。
   */
  let phases = $state<Record<string, LiveAgentState>>({});

  let unlisten: UnlistenFn | null = null;
  let timer: ReturnType<typeof setInterval> | null = null;

  /**
   * 正在对账的 agent —— 防止上一拍还没回来又发一个。
   *
   * ⚠️ 非 `$state`：它不该引起重渲染（跟 `background-ring` 的 `inflight` 同理）。
   */
  const asking = new Set<string>();

  /** 收到一条事件。**只读类型 + 归属 + turnId**，正文一律不碰。 */
  function onEvent(e: AgentStreamEvent): void {
    const owner = e.agentId;
    // 缺 agentId = 契约破了。`chatStore` 那边会报错；这里静默跳过即可
    // （它本来就没有"猜一个主人"的资格）。
    if (!owner) return;

    const prev = phases[owner] ?? IDLE_STATE;
    const next = reduceLive(prev, e, performance.now());
    if (next === null) return; // 这条事件不改变忙闲 ⇒ 不写，省一帧渲染
    phases[owner] = next;
  }

  /**
   * 对账一次：只问「本路认为忙」的那些。
   *
   * 失败**不动状态** —— 一次读不到不代表「它闲了」，只代表「这一拍没问到」。
   * 跟 `background-ring` 的「失败不清空」同一条理由：未知不冒充确定。
   */
  async function reconcile(): Promise<void> {
    // 先快照要问的，别在 await 期间遍历一个会变的表
    const targets: Array<[string, LiveAgentState]> = [];
    for (const id of Object.keys(phases)) {
      const st = phases[id]!;
      if (!isLiveBusy(st)) continue;
      if (asking.has(id)) continue;
      targets.push([id, st]);
    }

    for (const [id, asked] of targets) {
      asking.add(id);
      try {
        const { busy } = await ipc.call("agentIsBusy", { agentId: id });
        if (shouldClearOnReconcile(asked, phases[id], busy)) {
          // ⚠️ `turnId` 留着（墓碑）—— 见 `live-agents.ts::reduceLive` 的规则表
          phases[id] = { ...asked, phase: "idle", at: performance.now() };
        }
      } catch {
        // 见上：读不到就保持现状
      } finally {
        asking.delete(id);
      }
    }
  }

  /**
   * 开始订阅 + 对账（**幂等** —— 重复调不会挂第二个监听）。
   */
  async function start(): Promise<void> {
    if (unlisten) return;
    unlisten = await ipc.listen("agent:stream", onEvent);
    if (!timer) timer = setInterval(() => void reconcile(), reconcileMs);
  }

  /** 停（组件卸载时调 —— 不停就是关窗后还在收事件/打 IPC）。 */
  function stop(): void {
    if (unlisten) {
      unlisten();
      unlisten = null;
    }
    if (timer) {
      clearInterval(timer);
      timer = null;
    }
  }

  return {
    /**
     * 这个 agent 此刻忙不忙（本路的答案）。
     *
     * ⚠️ 它**不是**「用户眼前这个会话在忙吗」 —— 那是 `chatStore` +
     * `phase.ts::isBusy` 的事。本路不看正文，只回答「有没有一轮在跑」。
     */
    isBusy(agentId: string): boolean {
      return isLiveBusy(phases[agentId]);
    },
    /**
     * 档位（`idle` / `thinking` / `working`）。
     *
     * 目前侧栏只用 `isBusy` 的布尔；留这个是因为环将来可能要按档位调动画，
     * 而且调试时能一眼看清「它认成什么了」。
     */
    phaseOf(agentId: string): LiveAgentState["phase"] {
      return phases[agentId]?.phase ?? "idle";
    },
    /** 现在订阅着没（调试 / 测试用） */
    get running(): boolean {
      return unlisten !== null;
    },
    start,
    stop,
    reconcile,
  };
}

export type LiveAgents = ReturnType<typeof createLiveAgents>;
