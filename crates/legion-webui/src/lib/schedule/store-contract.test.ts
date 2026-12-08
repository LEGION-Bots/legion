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
 * ⚠️ 负向验证（写这条时真跑过）：把 `store.svelte.ts` 的 `days` 改回内联窄类型
 * ⇒ `npm run typecheck` 在这一行报
 * `Property 'counts' is missing in type ... but required in type 'ScheduleDay'`。
 * 不改就一直是绿的 —— 别再靠肉眼看。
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
    const guard: ScheduleDay[] = null as unknown as StoreDays;
    expect(guard).toBeNull();
  });
});
