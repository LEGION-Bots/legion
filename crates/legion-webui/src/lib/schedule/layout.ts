/**
 * 闹钟面板的**摆放计算** —— 纯函数，没有 DOM、没有 `$state`、没有 IPC。
 *
 * ## 为什么单独一个文件（而不是写在组件里）
 *
 * 三件事都要被**判据**咬住，而判据必须在 node 里跑（这个仓库没有 jsdom）：
 *
 * | 算什么 | 错了会怎样 |
 * |---|---|
 * | 一格里的点数 → 三档画法 | 阈值写在组件里 ⇒ 想给「一格 5 个点」写断言就得起浏览器 |
 * | 点在格内的纵向位置 | 位置算歪 ⇒ 09:00 的点画在 12:00 那格的高度，**看起来完全正常** |
 * | 「今天」是哪一格 / 红线画在哪 | 用 UTC 或 `+86400` 算 ⇒ 跨时区、跨夏令时歪一整格 |
 *
 * ⚠️ **本文件一行日期边界都不自己算** —— `ScheduleDay.startAt / endAt` 是后端
 * （`local_day_bounds`，带跨 DST 测试）给的，这里只做「点在 [start, end) 里的哪个比例」。
 * 这一条是本模块最容易静默坏掉的地方，见 `model.ts` 里 `ScheduleDay` 的注释。
 */

import type { AlarmPoint, ScheduleDay } from "./model";

/**
 * 一格里的点数 → 画法。**阈值只有这一处**。
 *
 * | 点数 | 画法 | 为什么 |
 * |---|---|---|
 * | ≤ {@link DOT_MAX}（4） | 真点，按时刻竖排 | 少到能一个个看清，位置本身就是信息 |
 * | ≤ {@link TICK_MAX}（24） | 竖向刻度条，点变短横 | 一天 12 个（每 2 小时）用点会糊成一串 |
 * | 更多 | 淡色整格 + 角标 | 96 个（每 15 分钟）画出来是一格噪声，不如给个数字 |
 *
 * ⚠️ **一行 = 一条闹钟** ⇒ 一格里的点只可能来自同一条闹钟。所以「这一格有几个点」
 * 是精确的计数，不是「最多显示几个」的近似 —— 判据可以拿它当真值。
 */
export type CellShape = "dots" | "ticks" | "dense";

export const DOT_MAX = 4;
export const TICK_MAX = 24;

export function cellShape(n: number): CellShape {
  if (n <= DOT_MAX) return "dots";
  if (n <= TICK_MAX) return "ticks";
  return "dense";
}

/**
 * 这一格画成什么样 —— 两个输入：**能画几个点**（`points`）和**真响了几次**（`count`）。
 *
 * ## 为什么两个都得看
 *
 * `ScheduleDay.counts[alarmId]` 是**真实次数**；`points` 可能被整格上限截过。
 * ⇒ 两个数不相等时，按 `points` 画就是骗人：
 *
 * ```
 * 攒稿提醒  count=200，points 只给了 37 个 ⇒ 画成 37 条刻度
 * 用户看到的是「这条一天只响 37 次」—— 比一片空白更难发现。
 * ```
 *
 * 所以：**对不上就降级成数字角标**（角标用 `count`，不是 `points.length`）。
 * 宁可丢掉时刻分布，也不给一个看着精确、实际偏少的刻度条。
 *
 * ⭐ `count === 0` 时不存在时标问题（本来就没点）⇒ 照常按 0 点画空。
 */
export function cellShapeOf(
  points: AlarmPoint[],
  count: number,
  denseMax: number = TICK_MAX,
): CellShape {
  // ① 画不全（`points` 被整格上限 `MAX_POINTS_PER_DAY` 截过）⇒ 必须降级。
  //    这时 `points.length` 偏小，按它画会得到「这条一天只响 37 次」的假刻度条。
  if (points.length !== count) return "dense";
  // ② 画得全但挤不下 ⇒ 降级。阈值由调用方按「这一天有多宽」给（`denseMax`）。
  if (count > denseMax) return "dense";
  return cellShape(count);
}

/** 降级块 tooltip 需要的那一小撮 i18n 文案 —— 只声明用到的键，别把整个 t 的类型拖进来。 */
export type TipI18n = { schedule: { dayTruncated: string } };

/**
 * 降级块的 tooltip：**「挑哪句 i18n」这件事在这里，不在组件里**。
 *
 * ⚠️ 为什么要有这一层：`denseTipOf` 只收一个拼好的字符串，于是「组件传的是不是那句
 * 截断语」只能靠源码文本断言守 —— 换文案、传空串都测不出来（阿平 2026-12-09 实测
 * 80 passed 全绿）。把 `tr` 整只传进来，判据就能喂一个**假 t**，'哪句文案' 变成可跑的行为。
 *
 * ⚠️ 夹具必须**换值复验**：判据里用的假 t 值如果恰好等于一个可能的硬编码，
 * 这条判据就量不出「有没有真读 tr」。见 `layout.test.ts` 里 2 条不同假值的断言。
 */
export function denseTipFrom(
  points: AlarmPoint[],
  count: number,
  tr: TipI18n,
  fmt: (atSecs: number) => string,
): string {
  return denseTipOf(points, count, tr.schedule.dayTruncated, fmt);
}

/**
 * 降级块上那句 tooltip —— 纯函数，**文案和时刻格式化都由调用方给**。
 *
 * ## 为什么它必须能被真跑一遍（阿平 2026-12-09 指出）
 *
 * 这一处原在 `ScheduleTrack.svelte` 里，判据只钉得住「调用点传了 `dayCount`」,
 * 钉不住「函数体里那句截断语该不该说」。实测两种绕法全绿：
 *
 * | 绕法 | 结果 |
 * |---|---|
 * | 函数体退回 `eb9ffa59` 那版（恒说「只显示了一部分」） | 77 passed |
 * | `points.length < count` 写成 `<= count` | 77 passed |
 *
 * ⇒ 只有让它**收参数、返字符串**,才能拿三组输入真跑。
 *
 * ## 三种输出
 *
 * | 输入 | 输出 |
 * |---|---|
 * | 没点 | `""`（调用方 `{#if}` 不渲染浮层） |
 * | 点是全的（`points.length === count`） | 只有时刻区间 |
 * | 点被整格上限截过（`points.length < count`） | 截断语 + 时刻区间 |
 *
 * ⚠️ 边界是 `<` 不是 `<=`：两个数相等意味着「画的就是全部」,
 * 这时说「只显示了一部分」是谎。这正是 B2 绕法要拦的那一格。
 */
export function denseTipOf(
  points: AlarmPoint[],
  count: number,
  truncatedLabel: string,
  fmt: (atSecs: number) => string,
): string {
  if (points.length === 0) return "";
  const span = `${fmt(points[0].at)} – ${fmt(points[points.length - 1].at)}`;
  return points.length < count ? `${truncatedLabel} · ${span}` : span;
}

/**
 * 这个点是不是「到了但没响」—— 要画成空心 + 强调圈，让人看见它错过了。
 *
 * ## ⭐ 三态，不是两态
 *
 * | `fired` | 过去了吗 | 画成 | 用户在问什么 |
 * |---|---|---|---|
 * | `true` | — | 实心点 | 「它提醒过我了」 |
 * | `false` | 是 | 空心 + 强调圈 | 「它错过了」—— 不补偿是拍过的板，代价就是这个 |
 * | `false` | 否 | 实心点 | 「还没到」—— 未来的点本来就没响过 |
 * | **缺失** | 是 | 实心点（**不标错过**） | 「不知道」 |
 *
 * ⚠️ 最后一行是重点，也是 `=== false` 而不是 `!p.fired` 的原因：
 * 「字段缺失」和「确定没响」是两件事。把缺失当成没响 ⇒ 界面上凭空多出
 * 一片「错过」的红圈，而那不是事实，是我们不知道。
 *
 * 反过来说：这条判据的**代价**是缺字段时看不出真错过 —— 但这台机器上
 * “少说一句”远好过“说错一句”（GHOST：None = 不知道）。
 *
 * ## 为什么不能拿 `at < now` 猜
 *
 * `at < now` 只能推出「过去了」，推不出「响了没」—— 那是调度器的事实。
 *
 * ## ⚠️ 边界是 `<` 不是 `<=`（阿平 2026-12-08 指出）
 *
 * 正好落在「现在这一刻」的点**不算错过**：调度器可能正在处理它，
 * 那 5 秒窗口里判成「错过」就是假阳性。`<=` 会让这种点闪一下红圈。
 * 等 `now` 走过去（下一秒）再判，那时「没响」才是事实。
 */
export function isMissed(p: AlarmPoint, nowSecs: number): boolean {
  return p.fired === false && p.at < nowSecs;
}

/**
 * `alarmId` → **每一格**的点，顺序与 `days` 一致（长度恒等于 `days.length`）。
 *
 * 一次扫完再按行取：`{@render}` 里每格都 `filter` 一遍是 O(行 × 格 × 点)，
 * 「未来一月」× 96 点那条闹钟就是上万次比较 —— 壳里看不出来，接真库就看得出来。
 */
export function indexPoints(days: ScheduleDay[]): Map<string, AlarmPoint[][]> {
  const byAlarm = new Map<string, AlarmPoint[][]>();
  days.forEach((day, i) => {
    for (const p of day.points) {
      let slots = byAlarm.get(p.alarmId);
      if (!slots) {
        slots = days.map(() => []);
        byAlarm.set(p.alarmId, slots);
      }
      slots[i].push(p);
    }
  });
  return byAlarm;
}

/**
 * 一个点在格内的纵向比例（0 = 格顶 = 本地 00:00，1 = 格底 = 次日 00:00）。
 *
 * ⚠️ 分母是 `endAt - startAt`，**不是 86400**：夏令时那天是 23 或 25 小时，
 * 写死 86400 会让那天的所有点往一边偏几十分钟。
 */
export function timeFraction(atSecs: number, day: ScheduleDay): number {
  const span = day.endAt - day.startAt;
  // 坏数据（span ≤ 0）不抛、不 NaN —— 摊到格顶，界面上看得见「有点」，而不是整格空白
  if (!(span > 0)) return 0;
  const f = (atSecs - day.startAt) / span;
  return f < 0 ? 0 : f > 1 ? 1 : f;
}

/**
 * 「现在」落在第几格 —— 用 `[startAt, endAt)` 判定，**不比较「本地日期相等」**。
 *
 * ⚠️ 两种判法的区别只在边界上，但边界正是它要管的地方：跨夏令时那天
 * 本地日长度是 23/25 小时，「取本地日期去比」要求两边用同一种方式折算，
 * 而它是本文件唯一不该自己做的判断（见文件头）。
 *
 * @returns 第几格；「现在」不在窗口里（近一周那种过去的范围）返回 -1
 */
export function todayIndex(days: ScheduleDay[], nowSecs: number): number {
  for (let i = 0; i < days.length; i++) {
    const d = days[i];
    if (nowSecs >= d.startAt && nowSecs < d.endAt) return i;
  }
  return -1;
}

/**
 * 红线位置，单位是「格」：第 2 格走了一半 ⇒ `2.5`。
 *
 * 画的时候 `left = name-w + pos * col-w` —— 让它跟着**列宽**走，
 * 列宽改一次不用改两处。
 *
 * @returns null = 窗口里没有「现在」（近一周视图），这时**不画线**，不要退化到第一格
 */
export function nowPosition(days: ScheduleDay[], nowSecs: number): number | null {
  const i = todayIndex(days, nowSecs);
  if (i < 0) return null;
  return i + timeFraction(nowSecs, days[i]);
}

/** 竖排时两个点之间至少要留多少格高 —— 约 4px / 34px 的行高 */
export const DOT_GAP = 0.14;
/** 刻度条两个短横之间的最小间距 —— 约 1px / 34px */
export const TICK_GAP = 0.03;

/**
 * 把一格里的点**竖排**下来：返回 `{ index, fraction }`，按 fraction 升序。
 *
 * `index` 指回 `points` 里的下标 —— 调用方靠它取点自己的 `enabled`（空心/实心）。
 * 别指望调用方自己再排一次：排两次就会有两份顺序，迟早对不上。
 *
 * `minGap` 的作用：同一格里的两个点凑巧落在同一秒（比如两条规则重合）时，
 * 按真实时间会画成**一个点**，用户以为只有一个 —— 宁可挤开一点也要让他看见两个。
 * 推开是双向的（先往下推，尾巴出界再整体回推），所以返回值的**先后顺序不变**，
 * 不会出现「下面那个点跑到上面去」。
 */
export function placePoints(
  points: AlarmPoint[],
  day: ScheduleDay,
  minGap: number,
): { index: number; fraction: number }[] {
  const out = points
    .map((p, index) => ({ index, fraction: timeFraction(p.at, day) }))
    .sort((a, b) => a.fraction - b.fraction || a.index - b.index);
  if (out.length === 0) return out;

  // ① 往下推
  for (let i = 1; i < out.length; i++) {
    const floor = out[i - 1].fraction + minGap;
    if (out[i].fraction < floor) out[i].fraction = floor;
  }
  // ② 尾巴出界 ⇒ 整串**从底往上重排**。
  //
  // ⚠️ 这里一开始写的是「从最后一个往回退、遇到不越界就 break」——
  //    那条只修了最后两个就跳出循环，剩下的还挤在一起（实测红过：
  //    `expected 0.9 to be >= 0.9953`，顺序反了）。
  //    判据：**回推必须走完整串**，中间任何一个都不能提前收工。
  if (out[out.length - 1].fraction > 1) {
    out[out.length - 1].fraction = 1;
    for (let i = out.length - 2; i >= 0; i--) {
      const ceil = out[i + 1].fraction - minGap;
      if (out[i].fraction > ceil) out[i].fraction = ceil;
    }
  }
  // ③ 头顶被我推到负数的极端情况（一格塞几十个点又贴着 0）—— 夹住，不抛。
  //    夹完可能仍然挤（格子就那么大），但**顺序永远是时间顺序**，不会出现
  //    「下面那个点跑到上面去」。
  for (const o of out) if (o.fraction < 0) o.fraction = 0;
  return out;
}

/**
 * 这一格是不是「有闹钟但都不在这段时间里响」—— 壳里用不上，但接线后要区分
 * 「空行（一次都不响）」和「没数据（读不出来）」：两者**长得一样，意思相反**。
 *
 * 这条判据现在没有消费者，先写下来并单测钉住，别让它到时候被临时发明。
 */
export function rowHasPointsInRange(pointsByDay: AlarmPoint[][]): boolean {
  return pointsByDay.some((ps) => ps.length > 0);
}

// ═══════════════════════════════════════════════════════════════════════
// 横向时间轴（甘特）—— 2026-12-09 煊拍板改方向
// ═══════════════════════════════════════════════════════════════════════
//
// 旧模型是「每天一格，格内按时刻**纵向**摆点」。煊的原话：
//
//   > 时间线应该是左到右，不应该垂直。垂直跟那条红线游标从认知上就对不上。
//
// 这是对的：纵向摆点时，点用**格内比例**定位，红线用**格序号 + 格内比例**
// 定位 —— 两套坐标，视觉上必须互相换算才读得懂。横向之后两者同源：
// 一切位置都是 `(t - winStart) / (winEnd - winStart)`。
//
// ⚠️ 分母是**窗口真实秒数**（`days[last].endAt - days[0].startAt`），
//    不是 `天数 × 86400` —— 跨夏令时那天 23/25 小时，
//    写死一天会让那天之后的所有点整体偏一小时，而**界面看起来完全正常**。

/** 窗口边界：第一天的 00:00 → 最后一天的 24:00。空窗口 ⇒ null。 */
export function windowBounds(days: ScheduleDay[]): { start: number; end: number } | null {
  if (days.length === 0) return null;
  return { start: days[0].startAt, end: days[days.length - 1].endAt };
}

/**
 * 某一刻在窗口里的**线性位置**（0 = 窗口左端，1 = 右端）。
 *
 * 出界就夹住 —— 不抛、不返回 NaN。宁可画在边上（看得见「有个点」），
 * 也不要让一个坏时间戳把整行 `left: NaN%` 抹掉。
 */
export function windowFraction(atSecs: number, start: number, end: number): number {
  const span = end - start;
  if (!(span > 0)) return 0;
  const f = (atSecs - start) / span;
  return f < 0 ? 0 : f > 1 ? 1 : f;
}
