/**
 * **接线** —— 领域事件总线 → 埋点出口。
 *
 * ## 位置：为什么不放在 `wire.ts`
 *
 * `wire.ts` 是"领域事件 → **各域状态**"的接线板（改 who/what 的业务动作）。
 * 埋点是**旁路**：它不改状态，只是**看着**（同 `onRecord` 的性质）。
 * ⇒ 混进 wire 会让"业务动作"和"观察"分不开。
 *
 * ## 它只做一件事
 *
 * ```
 * 总线每个事件 → toTelemetry(映射) → report(统一出口)
 * ```
 *
 * ## ⚠️ 这里只接 ②（运营埋点）—— ① 是另一条通道
 *
 * | 层 | 通道 | 现状 |
 * |---|---|---|
 * | **② 运营埋点** | 这条（report → transport） | ✅ 已通（transport 待换真 SDK） |
 * | **① `account.log`** | 自定义 HTTP `/v1/audit/events` + **本地落盘做队列** | ⏳ 未做（等字段对齐） |
 *
 * ⇒ ①② 的**失败语义不同**（② 可丢、① 不可丢）⇒ **故意不共用一个出口**。
 * 将来加 ① 时，在这里多一个分流（`toAudit(e)` → 落盘 + 独立上报），
 * **不要**把它塞进 `report()`。
 */

import type { Bus, Unsubscribe } from "$lib/events/bus";
import { toFirstTime, toTelemetry } from "./map";
import type { Reporter } from "./report";

export function attachTelemetry(bus: Bus, reporter: Reporter): Unsubscribe {
  return bus.onAny((e) => {
    // ① 常规事件（每次发生都报）
    const m = toTelemetry(e);
    if (m) reporter.report(m.name, m.props);

    // ② 新手漏斗的"首次"事件（`once` 去重，只在第一次真的报出去）
    const f = toFirstTime(e);
    if (f) reporter.report(f.name, f.props, { once: f.once });
  });
}
