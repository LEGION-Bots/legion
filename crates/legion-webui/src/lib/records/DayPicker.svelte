<script lang="ts">
  /**
   * **单日选择器**（日历 popover）。
   *
   * ## 三条判据（来自设计稿 v5）
   *
   * | # | 判据 | 为什么 |
   * |---|---|---|
   * | ① | **只允许选一天** | 不做区间 —— 区间选择器要处理「起始/结束、反选、跨月」，复杂度翻倍，而查记录很少需要 |
   * | ② | ⚠️ **没记录的日子置灰且不可点** | 用户点了发现空的，会以为**坏了**。置灰是在说「不是坏了，是这天真没有」 |
   * | ③ | 默认**不选** | 煊定：默认直接给最近记录，别强行让用户先选一天 |
   *
   * ## ⚠️ ②有个隐藏依赖
   *
   * 前端**得先知道哪些天有记录** —— 那要调 `agentGetActiveDays`。
   * 拿不到（还没加载 / 请求失败）时**全部可点**，而不是全置灰：
   * 全置灰等于告诉用户「这个 agent 从来没说过话」，那是**编的**。
   */
  import { buildMonthGrid, fmtDay, type DayCell } from "$lib/records/date";
  import { t } from "$lib/i18n/index.svelte";

  let {
    /** 当前选中的日期 key（`undefined` = 未选） */
    value,
    /** 有记录的日期 key 集合。`undefined` = 还不知道（全部可点） */
    daysWithRecords,
    month: initialMonth,
    onPick,
    onClose,
  }: {
    value?: string;
    daysWithRecords?: ReadonlySet<string>;
    /** 初始显示哪个月：`{ year, month }`，month 是 1-based */
    month: { year: number; month: number };
    onPick: (key: string) => void;
    onClose: () => void;
  } = $props();

  // ⚠️ 这里**故意**只捕获初始值：父组件用 `{#if showPicker}` 控制挂载，
  //    每次打开都是**新实例**，所以读到的一定是最新的 `month`。
  //    （Svelte 编译器警告 `state_referenced_locally` 在这里是误报 ——
  //      它不知道这个组件会被整块卸载重建。）
  let year = $state(initialMonth.year);
  let month = $state(initialMonth.month);

  const WEEKDAYS = $derived(t().records.weekdays);

  /**
   * ⚠️ `daysWithRecords === undefined` ⇒ **全部可点**。
   *
   * 不能当成空集合（那会全置灰 = 告诉用户「这天没有记录」，
   * 但实际是「我们还不知道」）。「不知道」和「没有」是两件事。
   */
  // ⚠️ `daysWithRecords === undefined` 直接透传 ——
  //    `buildMonthGrid` 自己处理「还不知道 ⇒ 全部可点」。
  //    （第一版在这里造了个假 Set `{ has: () => true }`，既声明在使用之后、
  //      也不是真的 ReadonlySet —— 类型检查直接抓出来了。）
  const cells = $derived(buildMonthGrid(year, month, daysWithRecords));

  const title = $derived(
    t().records.monthTitle.replace("{y}", String(year)).replace("{m}", String(month)),
  );

  function shiftMonth(delta: number) {
    const m = month + delta;
    if (m < 1) {
      year -= 1;
      month = 12;
    } else if (m > 12) {
      year += 1;
      month = 1;
    } else {
      month = m;
    }
  }

  function pick(cell: DayCell | null) {
    if (!cell || !cell.selectable) return;
    onPick(cell.key);
  }

  function onKeydown(e: KeyboardEvent) {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      onClose();
    }
  }
</script>

<div
  class="daypicker"
  role="dialog"
  tabindex="-1"
  aria-label={t().records.pickDay}
  onkeydown={onKeydown}
>
  <div class="dp-head">
    <button type="button" class="dp-nav" onclick={() => shiftMonth(-1)} title={t().records.prevMonth}>
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M10 3.6 L5.6 8 L10 12.4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
    <span class="dp-title">{title}</span>
    <button type="button" class="dp-nav" onclick={() => shiftMonth(1)} title={t().records.nextMonth}>
      <svg viewBox="0 0 16 16" aria-hidden="true">
        <path d="M6 3.6 L10.4 8 L6 12.4" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" />
      </svg>
    </button>
  </div>

  <div class="dp-week">
    {#each WEEKDAYS as w (w)}
      <span>{w}</span>
    {/each}
  </div>

  <div class="dp-days" role="grid">
    {#each cells as cell, i (cell?.key ?? `blank-${i}`)}
      {#if cell === null}
        <span class="dp-blank"></span>
      {:else}
        <button
          type="button"
          class="dp-day"
          class:has-mark={cell.selectable && daysWithRecords !== undefined}
          class:sel={cell.key === value}
          disabled={!cell.selectable}
          title={cell.selectable ? cell.key : `${fmtDay(cell.key, t().records.dateFull)}${t().records.noRecords}`}
          data-day={cell.key}
          onclick={() => pick(cell)}
        >
          {cell.day}
        </button>
      {/if}
    {/each}
  </div>

  <div class="dp-foot">{t().records.oneDayOnly}</div>
</div>

<style>
  .daypicker {
    position: absolute;
    top: calc(100% + 6px);
    left: 0;
    z-index: 30;
    width: 252px;
    padding: var(--sp-3);
    background: var(--pane-2);
    border: 1px solid var(--border);
    border-radius: 10px;
    box-shadow: var(--shadow-card);
  }

  .dp-head {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    margin-bottom: var(--sp-2);
    font-size: 12.5px;
    font-weight: 600;
    color: var(--text-1);
  }
  .dp-title {
    flex: 1;
    text-align: center;
  }
  .dp-nav {
    width: 22px;
    height: 22px;
    border: 0;
    border-radius: 5px;
    background: transparent;
    color: var(--text-3);
    cursor: pointer;
    display: grid;
    place-items: center;
  }
  .dp-nav:hover {
    background: var(--accent);
    color: var(--text-1);
  }
  .dp-nav svg {
    width: 12px;
    height: 12px;
  }

  .dp-week,
  .dp-days {
    /* ⚠️ 必须是 minmax(0, 1fr)，不能写 1fr ——
       格子有 aspect-ratio: 1，它的「自动最小尺寸」会被传递成宽度，
       1fr 会解成 112px × 7 = 796px，把容器撑爆（设计稿实测踩过）。 */
    display: grid;
    grid-template-columns: repeat(7, minmax(0, 1fr));
    gap: var(--sp-1);
  }
  .dp-week span {
    text-align: center;
    font-size: var(--fs-label);
    color: var(--text-5);
    padding: var(--sp-1) 0;
  }

  .dp-blank {
    aspect-ratio: 1;
  }
  .dp-day {
    aspect-ratio: 1;
    min-width: 0;
    min-height: 0;
    border: 0;
    border-radius: 5px;
    background: transparent;
    font: inherit;
    font-size: 11.5px;
    color: var(--text-2);
    cursor: pointer;
    display: grid;
    place-items: center;
    position: relative;
  }
  .dp-day:hover:not(:disabled) {
    background: var(--accent);
  }

  /* ⚠️ 没记录的日子置灰且不可点 —— 这是「不是坏了，是这天真没有」的表达 */
  .dp-day:disabled {
    color: var(--text-5);
    opacity: 0.38;
    cursor: not-allowed;
  }

  .dp-day.sel {
    background: var(--primary);
    color: var(--primary-foreground);
    font-weight: 600;
  }

  /* 有记录的日子加一个小圆点（扫读时一眼看出哪些天可点） */
  .dp-day.has-mark::after {
    content: "";
    position: absolute;
    bottom: 3px;
    left: 50%;
    transform: translateX(-50%);
    width: 3px;
    height: 3px;
    border-radius: 50%;
    background: var(--primary);
  }
  .dp-day.sel.has-mark::after {
    background: var(--primary-foreground);
  }

  .dp-foot {
    margin-top: var(--sp-2);
    padding-top: var(--sp-2);
    border-top: 1px solid var(--border-soft);
    font-size: var(--fs-label);
    color: var(--text-5);
    text-align: center;
  }
</style>
