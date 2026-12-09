<script lang="ts">
  /**
   * **一行 = 一条闹钟**，点摆在**横向时间轴**上。
   *
   * ## 跟旧版（`ScheduleRow` + `schedule-cell`）的区别
   *
   * | | 旧版 | 这版 |
   * |---|---|---|
   * | 点怎么定位 | 先在「第几天」那一格里，再按**格内纵向比例** | 窗口内**线性百分比** |
   * | 红线怎么定位 | 「第几格 + 格内比例」 | 同一个百分比 |
   * | 一天有多宽 | 固定 40px（煊：像一厘米的尺子） | 铺满：今日 = 整屏 / 7 天 = 各 1/7 |
   * | 点多大 | 6px | 13px，按类型换形状 |
   *
   * 上面前两行是这次改版的**全部理由**：点用「格内比例」、
   * 红线用「格序号 + 比例」，两套坐标 —— 用户要在脑子里换算才敢确认
   * 「这个点是不是在红线右边」。现在两者都是 `(t - winStart) / 窗口长度`。
   *
   * ## 允许重叠
   *
   * 煊明确说「我允许点重叠」。所以这里**不做避让**：两个时刻太近就叠在一起，
   * 谁在上面由时间顺序决定 —— 位置是真相，避让之后的假位置不是。
   * 一天之内点多到看不出是几个的时候，才降级成一个「N×」块（见 `denseMax`）。
   *
   * ## 形状 = 触发类型（四个都不同，不用读文字也能分）
   *
   * | 类型 | 形状 | 为什么这个形状 |
   * |---|---|---|
   * | `daily` 每天 | ● 圆 | 最规律的一种，用最中性的形状 |
   * | `weekly` 每周 | ■ 圆角方 | 有「天」的概念，方块像日历格 |
   * | `once` 一次 | ◆ 菱形 | 只响一次的突发事件，一眼跳出来 |
   * | `every` 每隔 | ▬ 横胶囊 | 本身是「持续重复」，横着比圆更贴语义 |
   *
   * ## 状态（四态，不塌缩）
   *
   * | 状态 | 画法 | 意思 |
   * |---|---|---|
   * | 响过了（`fired === true`） | 实心 | 它提醒过我了 |
   * | 还没到 | 半透明实心 | 未来的点本来就没响过 |
   * | 到了但没响（`fired === false` 且过去） | 空心 + 红环 | 它错过了 |
   * | 那一刻关着（`enabled === false`） | 空心（本色环） | 不是错过，是我关的 |
   * | **`fired` 缺失 + 过去** | 实心（**不标错过**） | 不知道 —— 少说一句好过说错一句 |
   */
  import { t } from "$lib/i18n/index.svelte";

  import { alarmState } from "./model";
  import type { Alarm, AlarmPoint, ScheduleDay, Trigger } from "./model";
  import { cellShapeOf, denseTipFrom, isMissed, todayIndex, windowFraction } from "./layout";
  import TimeGrid from "./TimeGrid.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Trash2 } from "@lucide/svelte";
  /** 浮层状态（单例）—— 一个面板只有一个 tooltip，不管有多少个点。见 `tip.svelte.ts` */
  import { tip } from "./hover-tip.svelte";

  interface Props {
    alarm: Alarm;
    /** 窗口里的全部天（用来把点归到某一天，做「太密」降级） */
    days: ScheduleDay[];
    /** 这条闹钟在窗口里的所有点，**已按时间升序** */
    points: AlarmPoint[];
    /** 窗口边界（`windowBounds` 的结果）—— 点是按它算百分比的 */
    win: { start: number; end: number };
    nowSecs: number;
    /** 这条闹钟所属 agent 的强调色（面板按分组顺序分配，见 `COLORS`） */
    color: string;
    /**
     * 一天里超过这么多个点就降级成「N×」块。
     *
     * ⚠️ 这个值**必须跟着窗口天数变**，而不是一个常量：一天在屏幕上的宽度
     * 在「今天」视图是一整屏（~1100px，12 个点画得开）、在「未来一月」只有 64px
     * （3 个点就糊了）。写死一个数必有一档是错的。
     */
    denseMax?: number;
    /** 小时刻度（百分比）—— 只在今日/两日视图由面板给，7 天以上不传 */
    ticks?: number[];
    /** 点名字前的色标 = 开关（点击切启停） */
    onToggle: () => void;
    /** 点行尾垃圾桶 = 请求删除（弹确认框，真正的删在 store） */
    onRemove: () => void;
  }

  let {
    alarm,
    days,
    points,
    win,
    nowSecs,
    color,
    denseMax = 8,
    ticks = [],
    onToggle,
    onRemove,
  }: Props = $props();

  /** 点在窗口内的百分比 */
  function pct(atSecs: number): number {
    return windowFraction(atSecs, win.start, win.end) * 100;
  }

  /*
   * ⚠️ `state` / `dim` / `kind` 必须**排在第一个 `$derived` 用它们之前**：
   *    `$derived` 是惰性的，但 `svelte-check` 按词法作用域报 TDZ
   *    （"Block-scoped variable used before its declaration"）。
   *    实测中这三个被下面的 `stateText` 用到 ⇒ 提前到这里。
   */
  const state = $derived(alarmState(alarm, nowSecs));
  /** 只有 active 是亮的；禁用 / 过期 / 未生效一律整行压暗（判据在 `alarmState`） */
  const dim = $derived(state !== "active");
  const kind = $derived(alarm.trigger.kind);

  /**
   * 四种触发类型的形状 —— 轨道上的点和左边符号**共用这一张表**（单一来源，改一处两边生效）。
   * 煊 2026-12-09：点太大（daily 圆 13px），缩到跟左边符号一个量级（~10px）；
   * once 菱形按「旋转后外接框 ≈ 圆点直径」定边长：10/√2 ≈ 7px，
   * 6px 时旋转后外接框只有 8.5px、看着比别的小一圈（煊 16:38 指出）。
   * 只给 width/height/border-radius —— 旋转由 CSS class 各自处理（轨道点带 translate，符号不带）。
   */
  const SHAPE: Record<string, { w: string; h: string; r: string }> = {
    once: { w: "7px", h: "7px", r: "calc(var(--r-sm) / 4)" },
    daily: { w: "10px", h: "10px", r: "50%" },
    weekly: { w: "10px", h: "10px", r: "calc(var(--r-sm) / 4)" },
    every: { w: "16px", h: "6px", r: "999px" },
  };
  function shapeStyle(k: string): string {
    const s = SHAPE[k] ?? SHAPE.daily!;
    return `width:${s.w};height:${s.h};border-radius:${s.r};`;
  }

  /**
   * 每行的底纹都自己算一遍 —— 它是**纯函数**，没必要从面板传（多两个 prop 多两处错）。
   * 面板的表头也调同一对函数 ⇒ 百分比一样，对齐是算出来的，不是对出来的。
   */
  const blocks = $derived.by(() => {
    const ti = todayIndex(days, nowSecs);
    return days.map((d, i) => {
      const l = windowFraction(d.startAt, win.start, win.end) * 100;
      const r = windowFraction(d.endAt, win.start, win.end) * 100;
      return { left: l, width: r - l, today: i === ti };
    });
  });

  const nowPct = $derived.by(() =>
    todayIndex(days, nowSecs) >= 0 ? pct(nowSecs) : null,
  );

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
   *    这是故意的（`model.ts` 头部第 2 条）—— 漏一个分支比渲染出一个空行糟。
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

  /**
   * 一天里多少点算「太密」—— **由面板按窗口天数算好传进来**（`denseMax`）。
   *
   * 不能写死：同样 12 个点，在「今日」视图摊在整屏（~1100px）上看得清，
   * 在「未来一月」挤在 64px 里就是一坨。阈值必须跟着**这一天有多宽**走。
   */

  /** 按天分桶 —— 只为「太密降级」，不参与定位（定位一律走 `windowFraction`） */
  const buckets = $derived.by(() => {
    const out = days.map(() => [] as AlarmPoint[]);
    for (const p of points) {
      for (let i = 0; i < days.length; i++) {
        if (p.at >= days[i].startAt && p.at < days[i].endAt) {
          out[i].push(p);
          break;
        }
      }
    }
    return out;
  });

  /** 某一刻 → 轨道内的百分比（`pct` 的别名，模板里读起来顺一点） */

  /** 点自己的状态类 —— 四态，见文件头那张表 */
  function stateClass(p: AlarmPoint): string {
    if (!p.enabled) return "s-off";
    if (isMissed(p, nowSecs)) return "s-missed";
    if (p.fired === true) return "s-fired";
    return "s-pending";
  }

  /** hover 文案：时刻 + 状态。用户不用点开任何东西就能确认「这一个到底是什么」 */
  function pointTip(p: AlarmPoint): string {
    const d = new Date(p.at * 1000);
    const s = t().schedule;
    const when = `${s.dateShort(d.getMonth() + 1, d.getDate())} ${s.clock(d.getHours(), d.getMinutes())}`;
    const what = !p.enabled
      ? s.state.disabled
      : isMissed(p, nowSecs)
        ? s.state.missed
        : p.fired === true
          ? s.state.fired
          : s.state.pending;
    return `${when} · ${what}`;
  }

  /**
   * 「太密」块 hover 时给**首末时刻**—— 块上已经写着次数了，tooltip 再读一遍次数是废话。
   * 用户想要的是「这一天到底什么时候响」，所以给区间。
   *
   * ⚠️ 只有**真被截过**（`bucket.length < count`，后端 `MAX_POINTS_PER_DAY` 砍的）
   * 才加上「点只显示了一部分」这句。没截就不说 —— 上上版不管截没截都挂在前面，
   * 那等于对每一行都撒一次谎。
   */
  function denseTip(bucket: AlarmPoint[], count: number): string {
    // 逻辑全在 `layout.denseTipOf`（有 3 条行为判据）。这里只做两件事：
    // 把 i18n 文案和时刻格式化器递给它 —— 它们依赖 `t()`，纯函数层不能有。
    return denseTipFrom(bucket, count, t(), stamp);
  }

  /**
   * 当前正在 hover 的那个 `[data-tip]` 元素。
   *
   * ⚠️ 靠它判断「目标真变了没有」：`pointerover` 在点与点之间移动时会连续触发，
   *    每次都写 `$state` 会让整条轨道重算。
   */
  let hovered: HTMLElement | null = null;

  /**
   * 事件委托：一个监听器管所有点（数量随窗口天数线性增长）。
   *
   * 为什么不用 `<Tooltip.Root>` 包每个点：见 `tip.svelte.ts` 头部那张表。
   *
   * ⚠️ 浮层是 `position: fixed` ⇒ 坐标要用 `getBoundingClientRect`（**视口坐标**），
   *    不能用 `offsetLeft`（那是相对 `.track` 的，且没算横向滚动）。
   */
  function onOver(e: PointerEvent): void {
    const el = (e.target as HTMLElement | null)?.closest<HTMLElement>("[data-tip]") ?? null;
    if (!el) {
      // 移到了空白处（网格线、基线）⇒ 收掉，不能留着上一个点的文案骗人
      if (hovered) {
        hovered = null;
        tip.hide();
      }
      return;
    }
    if (el === hovered) return;
    hovered = el;
    const r = el.getBoundingClientRect();
    // 上方放不下（行贴着视口顶）就翻到下方；72 ≈ 浮层 + 边距
    const below = r.top < 72;
    tip.show(el.dataset.tip ?? "", r.left + r.width / 2, below ? r.bottom : r.top, below);
  }

  /** 离开整条轨道才收 —— 点与点之间移动会先 over 再 leave，那样会闪 */
  function onLeave(): void {
    if (!hovered) return;
    hovered = null;
    tip.hide();
  }

  /** 密集块的左边界/宽度（百分比，相对轨道） */
  function blockStyle(i: number): string {
    const l = pct(days[i].startAt);
    const r = pct(days[i].endAt);
    return `left: ${l}%; width: calc(${r - l}% - 6px); margin-left: 3px;`;
  }
</script>

<div class="row" class:dim data-state={state} data-kind={kind} style="--ag: {color}">
  <div class="name">
    <!--
      名字列左侧那颗小方块 = **这条闹钟在时间轴上的颜色**（甘特图里没有它，
      点和行就对不上号）。煊 2026-12-09 拍板：它同时兼做开关 —— 点一下切启停。
      ⚠️ 用 `<button>` 不是 `<span>`：可点控件必须能聚焦、有 aria-label。
         关态（enabled=false）画成空心，跟轨道上的 s-off 点同一个语言。
    -->
    <!--
      煊 2026-12-09 拍板：左侧**整块**（色标 + 名字 + 副标题）都是开关，点哪都切启停。
      菱形才 6px，只让色标可点太小了。做法：外层一个大 Button 吃点击，
      色标降级成纯视觉 span（点击由外层承担），删除按钮独立在外、不嵌套。
      ⚠️ 布局全用内联 style：scoped 样式打不过 shadcn Button 的 tailwind 类（size-6 的坑）。
    -->
    <Button
      variant="ghost"
      size="icon-xs"
      class="toggle-zone"
      style="flex: 1 1 auto; width: auto; height: auto; min-width: 0; display: flex; align-items: center; gap: var(--sp-2); justify-content: flex-start; white-space: normal; text-align: left; padding: 0; margin: 0; border: 0; border-radius: 0; background: transparent;"
      onclick={onToggle}
      title={t().schedule.toggleHint}
      aria-label={t().schedule.toggleHint}
      data-action="toggle"
    >
      <span class="swatch-slot">
        <span
          class="swatch k-{kind} {!alarm.enabled ? 'off' : ''}"
          style="{shapeStyle(kind)} {kind === 'once' ? 'transform: rotate(45deg);' : ''} background: {alarm.enabled ? 'var(--ag)' : 'var(--background)'}; border-color: {alarm.enabled ? 'transparent' : 'var(--ag)'};"
        ></span>
      </span>
      <span class="col">
        <span class="nm" title={alarm.prompt}>{alarm.name}</span>
        <!-- 第二行：**什么时候响**（原文事实）+ 状态标签。少了它，名字列就只剩一排名字 -->
        <span class="meta">
          <span class="when">{triggerText(alarm.trigger)}</span>
          {#if stateText}<span class="tag">{stateText}</span>{/if}
        </span>
      </span>
    </Button>
    <!--
      删除：hover 整行才露出来，平时不占地方。
      物理删不可逆 ⇒ 只请求删除，确认框在面板那层（`RemoveDialog`）。
    -->
    <Button
      variant="ghost"
      size="icon-xs"
      class="del"
      onclick={onRemove}
      title={t().schedule.removeHint}
      aria-label={t().schedule.removeHint}
      data-action="remove"
    >
      <Trash2 size={14} aria-hidden="true" />
    </Button>
  </div>

  <div
    class="track"
    onpointerover={onOver}
    onpointerleave={onLeave}
  >
    <!--
      ⚠️ 行**必须**自己画一层底纹，不能只靠表头那一层：
      天分隔线 / 「今天」淡底 / 红线都要一直穿到行里，否则用户看一个点
      「在不在红线右边」时，线只在表头存在 —— 那就又回到「靠眼睛估」了。
      （2026-12-09 第一版就是这样，实测 `document.querySelectorAll('.row .grid')` = 0。）
    -->
    <TimeGrid {blocks} {nowPct} {ticks} bands={days.length > 1} />

    <!-- 基线：点坐在它上面。甘特图的「轨道」感全靠这条线 -->
    <div class="baseline" aria-hidden="true"></div>

    {#each buckets as bucket, i (days[i].startAt)}
      {@const dayCount = days[i].counts?.[alarm.id] ?? bucket.length}
      {@const shape = cellShapeOf(bucket, dayCount, denseMax)}
      {#if shape === "dense"}
        <!--
          太密（或画不全）⇒ 一个块 + 次数。

          ⚠️ 数字是 `counts[alarm.id]`（**真实次数**），不是 `bucket.length`
          （画出来的点数）。整格超过后端 `MAX_POINTS_PER_DAY = 200` 时点会被
          truncate，counts 仍是真实次数 —— `model.ts` 里 `ScheduleDay` 那张表
          和 `layout.ts::cellShapeOf` 的 doc 各钉着一份，三处同一个口径。

          上一版这里写的正是 `bucket.length`，注释还自称「真实条数」——
          那句注释是假的，阿平 2026-12-09 核出来的。
        -->
        <div class="dense" style={blockStyle(i)} data-tip={denseTip(bucket, dayCount)}>
          {t().schedule.dense(dayCount)}
        </div>
      {:else}
        {#each bucket as p (p.at)}
          <span
            class="pt k-{kind} {stateClass(p)}"
            style="left: {pct(p.at)}%; {shapeStyle(kind)}"
            data-tip={pointTip(p)}
          ></span>
        {/each}
      {/if}
    {/each}
  </div>
</div>

<style>
  .row {
    display: flex;
    align-items: stretch;
    height: var(--row-h);
    border-bottom: 1px solid var(--border);
    transition: opacity 120ms ease;
  }
  /* 压暗的是**整行**，不是点 —— 禁用的闹钟照样要看得见（拍过的板） */
  .row.dim {
    opacity: 0.42;
  }

  .row:hover {
    background: var(--accent);
  }

  /**
   * 左列（名字）sticky。
   *
   * ⚠️ 必须不透明：横向滚动时点从它下面经过，透明的 sticky 列会让点跟字叠在一起
   *    （sticky 只负责位置，不负责遮挡）。`--ag` 是本行的强调色，由面板按 agent 分配。
   */
  .name {
    position: sticky;
    left: 0;
    z-index: 2;
    flex: 0 0 var(--name-w);
    width: var(--name-w);
    box-sizing: border-box;
    background: var(--background);
    padding: 0 var(--sp-2) 0 var(--pad-x);
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-width: 0;
    border-right: 1px solid var(--border);
  }
  /*
   * 左边缘竖条带 —— 煊 2026-12-09 要的「左边条带更有味道」。
   * 贴名字列最左、整行高、本行 agent 强调色（--ag）。用 ::before 不占 flex 宽度，
   * 名字/符号的布局一律不动；padding-left 已留出 --pad-x，字不会被条带压到。
   */
  .name::before {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 4px;
    background: var(--ag);
  }
  .row:hover .name {
    background: var(--accent);
  }

  /**
   * 色标兼开关：可点 ⇒ 用 button。项目不开 preflight，button 有 UA 默认值，
   * 这里显式 reset（border/padding/appearance），否则会被 `buttonface` 灰底糊掉。
   */
  /*
   * 左边符号的固定槽位：形状随类型变（圆/方/菱形/胶囊，尺寸由内联 shapeStyle 给），
   * 但占位恒 18px —— 否则 16px 的胶囊会把后面的名字挤得左右不齐。
   */
  .swatch-slot {
    flex: 0 0 18px;
    width: 18px;
    display: flex;
    align-items: center;
    justify-content: center;
  }
  .swatch {
    /* 尺寸/圆角内联给（跟轨道点共用 SHAPE 表）；这里只留 reset + 交互 */
    background: var(--ag);
    border: 1px solid transparent;
    box-sizing: border-box;
    padding: 0;
    appearance: none;
    cursor: pointer;
    transition: box-shadow 120ms ease;
  }
  /* 点的是外层大按钮 ⇒ hover 反馈也挂在外层，色标跟着亮。
     swatch 是子组件 class ⇒ 需 :global，否则 unused selector（同 .del 的坑）。 */
  .toggle-zone:hover :global(.swatch) {
    box-shadow: 0 0 0 2px var(--ring);
  }
  /* 关态：空心，跟轨道上的 s-off 点同一个语言（不是「错过」的红环） */
  .swatch.off {
    background: var(--background);
    border-color: var(--ag);
  }
  /*
   * ⚠️ 菱形旋转**不能**写在这里当 scoped 规则：swatch 的 class 是传给 shadcn Button
   * 子组件的，Svelte 不给子组件加作用域 hash ⇒ `.swatch.k-once` 命不中（实测 computed
   * transform: none，只留一个 unused selector 警告）。旋转写在内联 style 上（见上方模板）。
   */

  /**
   * 行尾垃圾桶：hover 整行才显形，平时透明但保留命中区（不跳布局）。
   * ⚠️ 必须 :global(.del)：del 的 class 传给 shadcn Button 子组件，Svelte 不给子组件
   *    加作用域 hash ⇒ scoped `.del` 命不中，opacity:0 静默失效（删除按钮一直常显）。
   *    实测：注入 opacity:0.2 !important 生效、原 scoped 规则 `d.matches()` 全 false。
   *    用 `.row` 前缀保留本组件作用域，只把 .del 放开到全局（同菱形那类坑）。
   */
  .row :global(.del) {
    flex: 0 0 20px;
    width: 20px;
    height: 20px;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 0;
    padding: 0;
    appearance: none;
    background: transparent;
    color: var(--muted-foreground);
    border-radius: var(--r-sm);
    cursor: pointer;
    opacity: 0;
    transition: opacity 120ms ease, color 120ms ease;
  }
  .row:hover :global(.del),
  .row :global(.del):focus-visible {
    opacity: 1;
  }
  .row :global(.del):hover {
    color: var(--destructive);
  }

  .col {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 0;
    min-width: 0;
    flex: 1;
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
    font-size: 10px;
    color: var(--muted-foreground);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    padding: 0 var(--sp-hair);
    line-height: 1.4;
  }

  .nm {
    font-size: var(--fs-name);
    color: var(--foreground);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  /**
   * 轨道：**点为它绝对定位**。
   *
   * ⚠️ `min-width: calc(var(--days) * var(--day-min))` 是「铺满 / 滚动」的唯一开关：
   *    今日（1 天）= 64px < 100% ⇒ 拉伸铺满；本周（7 天）= 448px < 100% ⇒ 铺满；
   *    未来一月（31 天）= 1984px > 100% ⇒ 出现横向滚动。一条规则管三档。
   *
   * ⚠️ `overflow: hidden` 也是故意的：绝对定位的点 `translate(-50%)` 在轨道两端
   *    会溢出半个身位（6.5px），`scrollWidth` 就多出来 ⇒ 今日视图凭空多一条
   *    横向滚动条。甘特图端点处的点被裁一半是标准行为。
   */
  .track {
    position: relative;
    flex: 1 0 calc(var(--days) * var(--day-min));
    min-width: 0;
    overflow: hidden;
  }

  /* 甘特基线：不是装饰，是「这一行的时间轴在哪」的对齐参考 */
  .baseline {
    position: absolute;
    left: 0;
    right: 0;
    top: 50%;
    height: 1px;
    background: var(--border);
    opacity: 0.5;
    z-index: 0;
  }

  /* ── 点：同一个 DOM，形状靠 `k-*`、状态靠 `s-*`，两者正交 ── */
  .pt {
    position: absolute;
    top: 50%;
    z-index: 1;
    transform: translate(-50%, -50%);
    box-sizing: border-box;
    /* 默认色 = 本行（agent）的强调色 */
    background: var(--ag);
    /* 叠在基线上时要能看清边界 */
    box-shadow: 0 0 0 1.5px var(--background);
  }

  /*
   * 尺寸/圆角由 shapeStyle(kind) 内联给出 —— 跟左边符号共用 SHAPE 表，单一来源。
   * CSS 这里只管「旋转」：轨道点自带 translate(-50%,-50%)，菱形再叠 rotate(45deg)。
   * 别把 width/height 写回这里 —— 那样表里改了尺寸、这里不改，就对不上了。
   */
  .pt.k-once {
    transform: translate(-50%, -50%) rotate(45deg);
  }

  /* 还没到：半透明，但不空心 —— 空心留给「关着」和「错过」 */
  .pt.s-pending {
    opacity: 0.5;
  }

  /* 到了但没响：白心 + 红环。这是全图**唯一**该抢注意力的形状 */
  .pt.s-missed {
    background: var(--background);
    box-shadow: 0 0 0 2px var(--destructive);
  }

  /* 那一刻关着：空心，本色环 */
  .pt.s-off {
    background: var(--background);
    box-shadow: 0 0 0 1.5px var(--ag);
  }

  /* 一天太密的降级块 */
  .dense {
    position: absolute;
    top: 50%;
    transform: translateY(-50%);
    height: 16px;
    display: flex;
    align-items: center;
    justify-content: center;
    border-radius: calc(var(--r-sm) / 2);
    /*
     * ⚠️ 背景半透明，**文字不淡**：
     *   之前写的是 `background: var(--ag); opacity: 0.35` —— opacity 会连子孙一起淡，
     *   于是块上的「12×」跟背景一块儿变成一片灰蓝（2026-12-09 截图实测：读不出数字）。
     *   用户看到一块颜色却不知道是多少次，那这个块就只是一种噪声。
     *   ⇒ 把透明度只施加在**背景色**上（color-mix），文字保持 `--foreground`。
     */
    background: color-mix(in oklab, var(--ag) 30%, var(--background));
    font-size: var(--fs-label);
    color: var(--foreground);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
    overflow: hidden;
  }
</style>
