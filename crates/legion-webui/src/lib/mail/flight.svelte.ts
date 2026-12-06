/**
 * 传呼飞行 store —— **薄**：订阅 `agent:stream`，把纯函数 `flightFromEvent` 的结果
 * 放进 `$state` 队列，组件只画。业务规则全在 `flight.ts`（vitest 覆盖）。
 *
 * ## 生命周期
 *
 * 跟 `live-agents.svelte.ts` 同一个模式：`start()` 幂等（重复调不挂第二个监听），
 * `stop()` 在卸载时停监听。否则关窗后还在收事件。
 *
 * ## ⚠️ 为什么队列里带 `bornAt`
 *
 * 覆盖层要量 DOM 坐标（agent 行的位置），而**事件到来那一刻** DOM 可能还没稳定
 * （agent 列表刚加载）。`bornAt = performance.now()` 让组件知道这是新飞行，
 * 自己决定何时量、何时播完出队。出队由组件在动画结束后调 `dismiss()`。
 */
import { ipc } from "$lib/ipc";
import type { AgentStreamEvent } from "$lib/ipc";
import { flightFromEvent, type Flight } from "./flight";

export type ActiveFlight = Flight & { bornAt: number };

export function createMailFlightStore() {
  /** 当前已知 agent id（左栏列表）—— 收件人必须落在里面才飞 */
  let knownIds: string[] = $state([]);
  /** 正在播的飞行（一般 0 或 1，群发也不叠） */
  let active = $state<ActiveFlight[]>([]);
  let unlisten: (() => void) | null = null;
  /** 去重：同一 callId 只飞一次（事件流可能重放） */
  const seen = new Set<string>();

  function setKnownIds(ids: readonly string[]) {
    knownIds = [...ids];
  }

  function onEvent(e: AgentStreamEvent) {
    const f = flightFromEvent(e as unknown as Parameters<typeof flightFromEvent>[0], knownIds);
    if (!f) return;
    if (seen.has(f.callId)) return;
    seen.add(f.callId);
    // 有界：极端情况下（mock 注入狂刷）不让队列无限涨
    if (seen.size > 200) seen.clear();
    active = [...active, { ...f, bornAt: performance.now() }];
  }

  async function start() {
    if (unlisten) return;
    unlisten = await ipc.listen("agent:stream", onEvent);
  }

  function stop() {
    if (unlisten) {
      unlisten();
      unlisten = null;
    }
  }

  /** 组件在动画结束后调，把这条飞行从队列移除 */
  function dismiss(callId: string) {
    active = active.filter((f) => f.callId !== callId);
  }

  /** mock / 测试直接注入一条事件（走的是同一个 onEvent，不另开后门） */
  function inject(e: Parameters<typeof flightFromEvent>[0]) {
    onEvent(e as unknown as AgentStreamEvent);
  }

  return {
    get active() {
      return active;
    },
    setKnownIds,
    start,
    stop,
    dismiss,
    inject,
  };
}
