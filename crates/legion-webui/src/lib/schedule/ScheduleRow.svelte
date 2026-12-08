<script lang="ts">
  /**
   * **一行 = 一条闹钟**（不是一条泳道串一串点）。
   *
   * 这个选择是布局的全部理由：一行一条 ⇒ **任意两行永不重叠**，
   * 「一天里响了 12 次」和「一天里响了 1 次」的两条闹钟不会挤在同一个像素上，
   * 密度问题从「怎么避让」退化成「这一格画几个点」。
   *
   * ## 左列（名字）是 sticky 的
   *
   * 日期格子横向能滚（「未来一月」31 列），左列不能跟着滚出去 ——
   * 滚到 01-08 时还得知道这一行是哪条闹钟。
   *
   * ## 压暗的是**行**，不是点
   *
   * | 谁的状态 | 画在哪 |
   * |---|---|
   * | 这条闹钟此刻关了 / 过期了 / 没进窗口（`alarmState`） | **整行压暗** + `已禁用` 之类的标签 |
   * | 某个点自己 `enabled=false`（那一刻是关着的） | **那个点空心**（在 `schedule-cell` 里） |
   *
   * ⚠️ 两件事不同源：行状态看**现在**，点状态看**那一刻**。用行状态去决定点的空心，
   * 历史上关过又打开的闹钟会被画成全空心的。
   */
  import { t } from "$lib/i18n/index.svelte";

  import { alarmState } from "./model";
  import type { Alarm, AlarmPoint, ScheduleDay, Trigger } from "./model";
  import ScheduleCell from "./schedule-cell.svelte";

  interface Props {
    alarm: Alarm;
    /** 全部格子（顺序与 `pointsByDay` 一致） */
    days: ScheduleDay[];
    /** 每格里**属于这一条**的点 */
    pointsByDay: AlarmPoint[][];
    nowSecs: number;
    todayIdx: number;
  }

  let { alarm, days, pointsByDay, nowSecs, todayIdx }: Props = $props();

  const state = $derived(alarmState(alarm, nowSecs));
  /** 只有 active 是「亮的」，其余三态一律压暗 —— 判据在 `alarmState` 里，这里不再分段 */
  const dim = $derived(state !== "active");

  /** 钟点 → `HH:mm`（走 i18n，将来 12 小时制的语言只改消息表） */
  function hhmm(hour: number, minute: number): string {
    return t().schedule.clock(hour, minute);
  }

  /** 时间戳 → `月-日 时:分`（本地）。⚠️ 只是给**标签**用，没在算任何日边界 */
  function stamp(atSecs: number): string {
    const d = new Date(atSecs * 1000);
    return `${t().schedule.dateShort(d.getMonth() + 1, d.getDate())} ${hhmm(d.getHours(), d.getMinutes())}`;
  }

  /** `every` 的间隔读法：优先整小时，其次整分钟，最后秒 */
  function span(everySecs: number): string {
    const s = t().schedule.span;
    if (everySecs % 3600 === 0) return s.hours(everySecs / 3600);
    if (everySecs % 60 === 0) return s.minutes(everySecs / 60);
    return s.seconds(everySecs);
  }

  /** 一周里的几天 → 可读短语（周一到周五五连排时说「工作日」） */
  function weekdays(trigger: Extract<Trigger, { kind: "weekly" }>): string {
    const m = t().schedule.week;
    const order = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"] as const;
    const picked = order.filter((d) => trigger.days.includes(d));
    if (picked.length === 5 && picked.every((d, i) => d === order[i])) return t().schedule.weekdays;
    return t().schedule.weekList(picked.map((d) => m[d]));
  }

  /**
   * 这条闹钟「什么时候响」—— 原文事实，不摘要。
   *
   * ⚠️ `switch` 没有 `default`：`Trigger` 加第 5 种时 TS 会在这里报错。
   * 这是故意的（`model.ts` 头部第 2 条）——漏一个分支比渲染出一个空行糟。
   */
  function triggerText(trigger: Trigger): string {
    const s = t().schedule;
    switch (trigger.kind) {
      case "once":
        return s.trigger.once(stamp(trigger.at));
      case "daily":
        return s.trigger.daily(hhmm(trigger.at.hour, trigger.at.minute));
      case "weekly":
        return s.trigger.weekly(weekdays(trigger), hhmm(trigger.at.hour, trigger.at.minute));
      case "every":
        return s.trigger.every(span(trigger.everySecs));
    }
  }

  const stateText = $derived(
    state === "disabled"
      ? t().schedule.state.disabled
      : state === "expired"
        ? t().schedule.state.expired
        : state === "outOfWindow"
          ? t().schedule.state.outOfWindow
          : null,
  );
</script>

<div class="row" class:dim data-state={state}>
  <div class="name">
    <!-- prompt 是后端来的原文（不摘要），放 title 里给 hover 看 -->
    <span class="nm" title={alarm.prompt}>{alarm.name}</span>
    <span class="meta">
      <span class="when">{triggerText(alarm.trigger)}</span>
      {#if stateText}<span class="tag">{stateText}</span>{/if}
    </span>
  </div>
  <div class="days">
    {#each days as day, i (day.startAt)}
      <!--
        ⚠️ **必须写 `day={day}`，不能写简写 `day`。**

        Svelte 5 下这个简写在这行会静默传一个**空对象**进子组件：
        `day.startAt` 变 `undefined` → `timeFraction` 分母是 `NaN` →
        命中「坏数据摊格顶」的兜底 `return 0` → 所有点都画在格顶。
        不报错、不警告、单测全绿（单测直接调纯函数，不过模板）。
        2026-12-08 首版就躺在这里，靠 CDP 量 fraction 才抓到。
        判据：`geometry.test.ts` 里咬「不许用简写」。
      -->
      <ScheduleCell
        day={day}
        points={pointsByDay[i] ?? []}
        alarmId={alarm.id}
        today={i === todayIdx}
        {nowSecs}
      />
    {/each}
  </div>
</div>

<style>
  .row {
    display: flex;
    align-items: stretch;
    /* 压暗整行 —— 注意**不是** `display:none`：禁用的闹钟照样看得见 */
    opacity: 1;
  }

  .row.dim {
    opacity: 0.45;
  }

  /**
   * 左列：名字 + 触发规则。
   *
   * ⚠️ 它必须**不透明**（`background`）—— 横向滚动时格子从它下面经过，
   *    透明的 sticky 列会让两行字叠在一起（sticky 只负责位置，不负责遮挡）。
   * ⚠️ 宽度/高度跟日期表头同源：`--name-w` / `--row-h`（见 `geometry.test.ts`）。
   */
  .name {
    position: sticky;
    left: 0;
    z-index: 2;
    flex: 0 0 var(--name-w);
    width: var(--name-w);
    box-sizing: border-box;
    height: var(--row-h);
    background: var(--background);
    padding: 0 var(--sp-2) 0 var(--pad-x);
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: var(--sp-hair);
    min-width: 0;
    border-right: 1px solid var(--border);
  }

  /**
   * 右半：31 个格子**横着排**。
   *
   * ⚠️ 这条 `display: flex` 不是可选的。`.row` 是 flex，`.days` 是它第二个
   *    flex item —— 但 `.cell` 是普通块级 div，`.days` 不给 flex 的话
   *    31 个格子会**一个占一行竖着摞**：行高变成 31 × 38 = 1178px，
   *    所有点的 x 挤在同一列。界面不报错，只是整个网格塌成一条竖井
   *    （2026-12-08 首版就是这么躺的）。
   * ⚠️ `flex: 0 0 auto` 同理：`.sheet` 是 `max-content`，给它 `flex:1` 会塌成 0。
   */
  .days {
    display: flex;
    flex: 0 0 auto;
  }

  .nm {
    font-size: var(--fs-name);
    color: var(--foreground);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    min-width: 0;
  }

  .when {
    font-size: var(--fs-label);
    color: var(--muted-foreground);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* 已禁用 / 已过期 / 未生效 —— 写成小标签，别让用户去猜「为什么它这么淡」 */
  .tag {
    flex: 0 0 auto;
    font-size: var(--fs-label);
    color: var(--muted-foreground);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    padding: 0 var(--sp-hair);
    line-height: 1.4;
  }
</style>
