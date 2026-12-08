/**
 * store ↔ model 的**形状判据** —— 只验类型，不验行为。
 *
 * ## 判据是什么
 *
 * `store.svelte.ts` 的 `days` 必须就是 `model.ts::ScheduleDay[]`，
 * **不许在那个文件里内联手写一遍形状**。
 *
 * ## 为什么需要它（真事，2026-12-08）
 *
 * `store.svelte.ts` 里曾经内联过：
 *
 * ```ts
 * let days = $state<{ startAt; endAt; points: { alarmId; agentId; at; enabled }[]; truncated }[]>([])
 * ```
 *
 * 比 `ScheduleDay` 少了 `counts`（每格按 alarm 的次数）和每个点上的 `fired`。
 *
 * ⚠️ **`tsc` 一声不响**：`days = board.days` 是**宽赋窄**（目标类型字段更少），
 * 结构子类型合法 ⇒ 赋值通过。红只会出现在反向 —— 谁从 `get days()` 读
 * `counts` / `fired`，或者把它交给要 `ScheduleDay` 的组件。而那时候最顺手的
 * 「修法」是**往内联类型上补两个字段**，把第二份形状再养大一点。
 *
 * 是 t3 合完 #1415 逐个核对文件照出来的（他那边没有任何判据能红）。
 *
 * ## 这个判据怎么生效
 *
 * 下面那行 `const guard: ScheduleDay[] = ... as StoreDays` 是**编译期**判据：
 * `StoreDays` 少任何一个 `ScheduleDay` 的字段，`tsc --noEmit` 就报错。
 *
 * ## ⭐ 两个漂移方向，**由两行不同的代码**兜住（这是本条存在的理由）
 *
 * | 漂法 | 谁先报错 | 为什么 |
 * |---|---|---|
 * | **变窄**（少字段） | ← **本文件这一行** | `days = board.days` 是**宽赋窄**，结构子类型**合法** ⇒ 赋值那行不响 |
 * | **变宽**（多字段） | `store.svelte.ts` 的 `days = board.days` 那行 | 反向不合法：`ScheduleDay` 缺这个字段 |
 *
 * ⇒ **单靠原来的代码只守得住「变宽」。变窄一路静默，直到有人从 `days` 读那个
 * 缺失的字段才炸 —— 而那可能就是几周以后、已经接完线了。**
 *
 * 三个象限都实测过（2026-12-08，逐条跑完还原）：
 *
 * ```text
 * ① 全退回内联窄类型             ⇒ store-contract.test.ts(54,11)  Property 'counts' is missing
 * ② 补了 counts、点上仍缺 fired   ⇒ store-contract.test.ts(54,11)  Property 'fired' is missing ... in 'AlarmPoint'
 * ③ 字段全对、多一个 extra        ⇒ store.svelte.ts(77,7)         Property 'extra' is missing in 'ScheduleDay'
 * ```
 *
 * ② 是 t3 提醒补的：他栽过一次「判据只咬住一处」（`isMissed` 有撒点和刻度两处调用，
 * 只验「至少有一处」⇒ 改一处、另一处还在、闸门照样绿）。所以他专门验了
 * 「只补一半会不会漏」——**没漏**，`points` 那层是 `AlarmPoint[]` 结构比对，
 * `fired` 咬得住。我随后自己复跑了 ②③ 两行，结论一致。
 *
 * ## 它咬的是什么范围（说清楚，免得被当成万能的）
 *
 * 它只守 `days` 这**一个**字段。`alarms` / `skipped` 同样应该只有一个来源，
 * 但没有对应的判据 —— 它们目前靠「改的人照着上一行写」自觉。要加就照本条加，
 * 别在这里堆一个泛型断言了事（那会把「哪个字段漂了」的信息丢掉）。
 *
 * ## 为什么用 `import type`
 *
 * `store.svelte.ts` 用了 `$state`，要在测试里**运行**它得走 runes 编译；
 * 而这里只需要它的**类型**。`import type` 在运行时被整个抹掉，
 * 跟本仓既有做法一致（好几个测试是直接读 `store.svelte.ts` 的源码文本）。
 */

import { describe, expect, it } from "vitest";

import type { ScheduleDay } from "./model";
import type { createScheduleStore } from "./store.svelte";

/** store 里 `days` 的真实类型（getter 的返回）。 */
type StoreDays = ReturnType<typeof createScheduleStore>["days"];

describe("store.days 的形状只许有一个来源（model.ts）", () => {
  it("StoreDays 必须能当 ScheduleDay[] 用 —— 内联窄形状会让这一行红", () => {
    // ⭐ 判据本体。不要为了「让它跑起来」把它删掉或改成 any。
    // 它咬的是「变窄」（宽赋窄合法 ⇒ 赋值那行不响）；「变宽」由 store.svelte.ts
    // 的 `days = board.days` 自己咬。两个方向都得有人守，见文件头那张表。
    const guard: ScheduleDay[] = null as unknown as StoreDays;
    expect(guard).toBeNull();
  });
});
