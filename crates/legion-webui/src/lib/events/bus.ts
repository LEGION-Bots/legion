/**
 * 事件总线 —— 极简 pub/sub + **一处记全部**（D13 的落地）。
 *
 * ## 这里只放**纯逻辑**（可 vitest）；响应式的日志在 `bus.svelte.ts`
 *
 * ## 为什么是这个形状（对照 D13）
 *
 * | D13 说的问题 | 这里怎么解 |
 * |---|---|
 * | 每个调用点都要补检查 | 订阅者各自响应；"没落点"由**一个**订阅者决定 |
 * | 出错路径散落 | 同上 —— 策略点收敛到一处 |
 * | 没有统一 hook 点 | ⭐ `onRecord` —— **每个事件都过这里**（日志/回放/调试） |
 *
 * ## ⚠️ 刻意不做的事
 *
 * - **不做 `consumed` 计数协议**（"有没有人接"靠返回值统计）—— 那样每个订阅者都得
 *   自觉返回，漏一个就出错。改成：**谁负责那条链路，谁就在自己的 handler 里
 *   把"接不住"的分支也写掉**（一处两分支，比 N 处各判一次强）。
 * - **不做中间件 / 优先级 / 异步队列** —— 现在不需要（确定性优先，§2.1）。
 */

import { describe, type DomainEvent, type DomainEventType, type EventOf } from "./events";

export type Handler<T extends DomainEventType> = (e: EventOf<T>) => void;
export type Unsubscribe = () => void;

/** 日志条目（给"一处看全链路"用） */
export type LogEntry = {
  seq: number;
  /** 时间戳（ms） */
  at: number;
  type: DomainEventType;
  /** 事件的关键字段（`describe()` 的结果） */
  data: Record<string, unknown>;
};

export type Bus = ReturnType<typeof createBus>;

/**
 * 内部存的"弱化"handler。
 *
 * ⚠️ 为什么需要它：`Handler<T>` 对 `T` 是**逆变**的（参数位置），
 * 所以 `Handler<"a">` 不能赋给 `Handler<"a"|"b">`。
 * 这是类型系统的诚实，不是 bug —— 在 `on()` 边界做一次显式转换即可，
 * **对外仍是窄类型**（订阅 `agent/select` 拿到的就是它的 payload）。
 */
type AnyHandler = (e: never) => void;

export function createBus(opts: { onRecord?: (e: LogEntry) => void } = {}) {
  const handlers = new Map<DomainEventType, Set<AnyHandler>>();
  /** "全事件"订阅者（见 `onAny`）—— 跟具名订阅者分开存 */
  const anyHandlers = new Set<(e: DomainEvent) => void>();
  let seq = 0;

  /**
   * 订阅。返回**退订函数**（组件卸载时用）。
   *
   * 同一类型可以有多个订阅者（观察者模式的全部意义）。
   */
  function on<T extends DomainEventType>(type: T, fn: Handler<T>): Unsubscribe {
    let set = handlers.get(type);
    if (!set) {
      set = new Set();
      handlers.set(type, set);
    }
    const stored = fn as unknown as AnyHandler;
    set.add(stored);
    return () => {
      set!.delete(stored);
    };
  }

  /**
   * 发事件 —— **先记录，再派发**。
   *
   * 顺序有意为之：日志反映"发生了什么"，不依赖订阅者是否正常。
   * （订阅者抛错会中断后续派发 —— 这是**故意的**：错误不该被事件系统吞掉。）
   */
  function emit(e: DomainEvent): void {
    opts.onRecord?.({ seq: ++seq, at: Date.now(), type: e.type, data: describe(e) });
    // 「全事件」订阅者先跑（拿的是完整 payload）—— 跟记录一样，属于"观察"性质，
    // 不该被某个具名订阅者抛错挡掉。
    for (const fn of anyHandlers) fn(e);
    for (const fn of handlers.get(e.type) ?? []) fn(e as never);
  }

  /**
   * 订阅**全部**事件（带**完整 payload**）。
   *
   * ⚠️ 跟 `onRecord` 的区别：`onRecord` 给的是**弱化**过的 `LogEntry`
   * （`describe()` 的结果，只挑关键字段），够调试用；但埋点/审计这类
   * **要完整 payload**（如 `chat/send` 要 `source`、workbench 条目要 id）。
   *
   * ⇒ 想在"每个事件都过这里"的同时拿全字段，用这个。
   */
  function onAny(fn: (e: DomainEvent) => void): Unsubscribe {
    anyHandlers.add(fn);
    return () => {
      anyHandlers.delete(fn);
    };
  }

  /** 某类型有几个订阅者（调试 / 测试用） */
  const count = (type: DomainEventType) => handlers.get(type)?.size ?? 0;

  /** 订阅者总数（调试用） */
  const total = () =>
    [...handlers.values()].reduce((n, s) => n + s.size, 0);

  const reset = () => {
    handlers.clear();
    anyHandlers.clear();
    seq = 0;
  };

  return { on, onAny, emit, count, total, reset };
}
