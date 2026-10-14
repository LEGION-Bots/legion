import { createBus, type LogEntry } from "./bus";

/**
 * 事件总线的**模块级单例** + 响应式日志。
 *
 * 纯逻辑在 `bus.ts`（可 vitest）；这里只做两件事：
 *   ① 保证全应用**一个**总线（组件重挂不重建 —— 同 sessions 的教训）
 *   ② 把日志接到 `$state` 上（开发面板要看得见）
 */

/** 事件日志 —— **一处看全链路**（D13 说的"没有统一 hook 点"的答案） */
const log: LogEntry[] = $state([]);

const MAX = 300;

let _bus: ReturnType<typeof createBus> | null = null;

export function getBus() {
  _bus ??= createBus({
    onRecord: (e) => {
      log.push(e);
      if (log.length > MAX) log.shift();
    },
  });
  return _bus;
}

/** 只读快照（组件里读它渲染） */
export function eventLog(): readonly LogEntry[] {
  return log;
}

export function clearEventLog() {
  log.length = 0;
}

/** 各类型事件计数（开发面板显示用） */
export function eventStats(): { type: string; n: number }[] {
  const m = new Map<string, number>();
  for (const e of log) m.set(e.type, (m.get(e.type) ?? 0) + 1);
  return [...m.entries()].map(([type, n]) => ({ type, n })).sort((a, b) => b.n - a.n);
}
