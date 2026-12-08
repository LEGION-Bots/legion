<script lang="ts">
  /**
   * **一格 = 一个本地日**（一行里的一小格）。
   *
   * ## 三档密度（一个视图，不新增视图）
   *
   * | 一格里的点数 | 画法 |
   * |---|---|
   * | ≤ 4 | 真点，按时刻竖向排开 |
   * | 5–24 | 竖向刻度条，点变短横 |
   * | > 24 | 淡色整格 + 角标 `96×` |
   *
   * 阈值住在 `./layout.ts` 的 `cellShape`（有单测），**不在这个组件里判断** ——
   * 判断写在组件里就只能起浏览器点着看。
   *
   * ## ⚠️ 三件不许在这里做的事
   *
   * 1. **不许算日期边界** —— `day.startAt / endAt` 是后端按本地时区切好的；
   *    `startAt + 86400` 在夏令时那天会歪出去一整格（见 `model.ts` → `ScheduleDay`）。
   * 2. **不许按 `alarm.enabled` 判断**这一格亮不亮 —— 点自己带 `enabled`
   *    （同一条闹钟可能在过去是开的、现在是关的）。行级的压暗由 `ScheduleRow` 负责。
   * 3. **不许把「被截断」画成完整** —— `truncated` 为真时角标带 `+`，
   *    因为真数后端没给，编一个好看的数字等于让「截断」这件事从界面上消失。
   */
  import { t } from "$lib/i18n/index.svelte";

  import { DOT_GAP, TICK_GAP, cellShapeOf, isMissed, placePoints } from "./layout";
  import type { AlarmPoint, ScheduleDay } from "./model";

  interface Props {
    /** 这一格（后端给边界的那个对象） */
    day: ScheduleDay;
    /** 这一格里属于**本行那条闹钟**的点，已按时刻升序 */
    points: AlarmPoint[];
    /**
     * 本行闹钟的 id —— 查「这一格响了几次」的键。
     *
     * ⚠️ 不能从 `points[0].alarmId` 取：后端省略逐点时 `points` 是空的。
     */
    alarmId: string;
    /** 是不是「今天」—— 由行算一次传下来，格子里不各自算（各算一次就会有两份口径） */
    today?: boolean;
    /** 「现在」（epoch 秒）。判「到了但没响」要用它，且必须由外面给（组件不自己读时钟） */
    nowSecs: number;
  }

  let { day, points, alarmId, today = false, nowSecs }: Props = $props();

  /**
   * 这一格**真响了几次** —— 权威值来自 `day.counts`，不是 `points.length`。
   *
   * ⚠️ 两个值可能不相等，而且这是设计：整格点数超上限时后端只给前一截，
   * `points` 变短、`counts[id]` **仍是真实次数**。拿 `points.length` 当真值写
   * 「响了 N 次」，会把 200 次说成 37 次 —— 而且**看着完全正常**。
   */
  const count = $derived(day.counts[alarmId] ?? 0);

  /** 点不全就降级成数字角标（角标用 `count`），宁可丢时刻分布也不给错的刻度条 */
  const shape = $derived(cellShapeOf(points, count));
  /**
   * 竖排后的位置。`index` 指回 `points` 的下标 —— 空心/实心看的是**点自己**的 `enabled`。
   */
  const placed = $derived(placePoints(points, day, shape === "dots" ? DOT_GAP : TICK_GAP));
</script>

<div class="cell" class:today data-shape={shape} data-count={count}>
  {#if shape === "dots"}
    {#each placed as p (p.index)}
      <!--
        ⚠️ `top` 用 `calc(比例 × (100% − 点高))`，不是 `比例 × 100%`：
        后者会让 00:00 那个点挂到格子外面去（每 2 小时那条闹钟的 00:00 就是一个）。
      -->
      <!--
        ⭐ 三种点：响过了（实心）/ 到了但没响（空心 + 叉）/ 还没到（实心浅色由行决定）。
        ⚠️ 「没响」只能听后端的 `fired`，前端从 `at < now` 推不出来（见 layout.ts::isMissed）。
      -->
      <span
        class="dot"
        class:missed={isMissed(points[p.index], nowSecs)}
        style="top: calc({p.fraction} * (100% - var(--dot-h)))"
      ></span>
    {/each}
  {:else if shape === "ticks"}
    {#each placed as p (p.index)}
      <span
        class="tick"
        class:missed={isMissed(points[p.index], nowSecs)}
        style="top: calc({p.fraction} * (100% - var(--tick-h)))"
      ></span>
    {/each}
  {:else}
    <!-- 点太多，画出来是一格噪声 ⇒ 给个底色 + 数字 -->
    <span class="wash"></span>
    <span class="badge">{t().schedule.dense(count)}</span>
  {/if}
</div>

<style>
  /**
   * ══════════════════════════════════════════════════════════════
   * ⚠️ 宽度/高度**必须**跟 `SchedulePanel.svelte` 的 `.hcell` 一模一样
   *    （`flex: 0 0 var(--col-w)` + `box-sizing: border-box`）。
   *    对不上 ⇒ 日期表头跟下面的格子错位，而且**不报错、只是看着别扭**。
   *    这条漂移有判据守着：`geometry.test.ts`。
   * ══════════════════════════════════════════════════════════════
   */
  .cell {
    position: relative;
    flex: 0 0 var(--col-w);
    width: var(--col-w);
    box-sizing: border-box;
    height: var(--row-h);
    border-right: 1px solid var(--border);

    /* 点的尺寸 —— `top` 的算式要用它，所以是变量而不是字面量 */
    --dot-h: 3px;
    --tick-h: 1px;
  }

  /* 今天那一列的格底**不变色**：红线 + 表头标记已经够读了，
     再铺一层底色会跟「>24 个点」的淡色整格撞（两种意思一个长相）。 */
  .cell.today {
    background: none;
  }

  .dot {
    position: absolute;
    left: 50%;
    width: var(--dot-h);
    height: var(--dot-h);
    margin-left: calc(var(--dot-h) / -2);
    border-radius: 50%;
    background: var(--muted-foreground);
  }

  /* 空心 = 这条闹钟此刻是关着的。**照样画**：用户得看得见「它在那儿，只是关着」。 */
  /**
   * 「到了但没响」—— 空心 + 一个叉。
   *
   * ⚠️ 必须和「响过了」明显不同：画成一样 ⇒ 用户以为闹钟从不丢；
   * 画成空白 ⇒ 用户以为没设过。两者都是静默说谎。
   */
  .dot.missed {
    background: transparent;
    box-shadow: inset 0 0 0 1px var(--destructive);
  }

  /*
   * ⚠️ 不画叉：`--dot-h` 只有 3px，一个叉在 3px 里是一团糊，
   * 而「能分辨」比「想法完整」重要 —— 这里只靠「空心 + 破坏色圈」区分。
   */

  .tick {
    position: absolute;
    left: 28%;
    width: 44%;
    height: var(--tick-h);
    background: var(--muted-foreground);
  }

  /* 刻度条太矮（1px），画不了叉 —— 用破坏色把「没响」说出来 */
  .tick.missed {
    background: var(--destructive);
    opacity: 0.55;
  }

  .wash {
    position: absolute;
    inset: 0;
    background: var(--muted);
  }

  .badge {
    position: absolute;
    right: var(--sp-hair);
    bottom: var(--sp-hair);
    font-size: var(--fs-label);
    line-height: 1;
    color: var(--muted-foreground);
    font-variant-numeric: tabular-nums;
  }
</style>
