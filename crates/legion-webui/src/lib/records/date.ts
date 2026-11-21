/**
 * **记录查询**的日期工具（纯函数，可 vitest）。
 *
 * ## 为什么单独一个文件
 *
 * 日期这块有三个**容易错但不报错**的地方：
 *
 * | 坑 | 后果 |
 * |---|---|
 * | UTC 当本地用 | 日历上「有记录的那天」错一格 |
 * | 月份边界 | 跨月的记录查不到 |
 * | 日历网格算错 | 1 号排到错误的星期几 |
 *
 * 它们都**不会崩**，只会显示错。所以必须能单测 ——
 * 组件里算这些就只能靠肉眼。
 */

/** 东八区偏移（分钟）。`-new Date().getTimezoneOffset()` 在 UTC+8 得 480。 */
export function tzOffsetMinutes(d: Date = new Date()): number {
  return -d.getTimezoneOffset();
}

/**
 * ISO 8601（UTC，带 `Z`）→ **本地**日期 key `"2026-10-28"`。
 *
 * ⚠️ **不能用 `iso.slice(0, 10)`** —— 那是 UTC 日期。
 *
 * ```text
 * "2026-10-27T20:00:00Z".slice(0,10)  → "2026-10-27"   UTC 日期
 * localDayKey(同一条)                  → "2026-10-28"   东八区是次日凌晨 4 点
 * ```
 *
 * 后端的 `daysWithTurns` 也按同一时区分组（传 `tzOffsetMinutes()`），
 * 两边**必须一致**，否则日历置灰跟列表对不上。
 *
 * 解析失败时返回 `""` —— 调用方要把它当「不知道是哪天」处理，
 * **不要** fallback 成今天（那会造出一条假记录）。
 */
export function localDayKey(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** ISO 8601 → 本地时间 `"10:14:23"`。解析失败返回 `""`。 */
export function localTime(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}

/**
 * ISO 8601（UTC）→ **本地**日期 + 时分文案，如 `"11月21日09:48"`。
 *
 * ## 跟 `localTime` / `fmtDay` 的分工
 *
 * | 函数 | 吃什么 | 吐什么 | 用在 |
 * |---|---|---|---|
 * | `localDayKey` | ISO | `"2026-11-21"`（排序/分组用） | 分割线判据、后端查询 |
 * | `localTime` | ISO | `"09:48:03"`（带秒） | 工具记录的时间列 |
 * | `fmtStamp`（本函数） | ISO | `"11月21日09:48"`（给人看） | 消息 footer |
 *
 * ## ⚠️ 为什么不复用 `localDayKey` + `fmtDay`
 *
 * 那样调用方要拼两步（`fmtDay(localDayKey(iso), p) + localTime(iso)`），
 * 而且 `localTime` 带秒。**两步拼接是两次格式化，语序就写死在调用方了** ——
 * 加一门语言就得改组件。
 *
 * ⇒ 跟 `fmtDay` 同一条判据：**纯函数只管拆和填，图案由调用方从 `t()` 拿。**
 *
 * ## 支持的占位符
 *
 * `{y}` 年 · `{m}` 月（不补零）· `{d}` 日（不补零）· `{hh}` 时（补零）· `{mm}` 分（补零）
 *
 * 时分补零、月日不补 —— 跟中文口语一致（「11月21日09:48」不是「11月21日9:48」）。
 *
 * ⚠️ 解析失败返回 `""` —— 调用方据此**不画**。
 * 别 fallback 成「现在」：那会把一条老消息标成刚发的（假数据比空白糟）。
 *
 * @param iso `"2026-11-21T01:48:00Z"`（+08:00 ⇒ 本地 11月21日09:48）
 * @param pattern 含占位符的模板，如 `"{m}月{d}日{hh}:{mm}"`
 */
export function fmtStamp(iso: string, pattern: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  const fill: Record<string, string> = {
    y: String(d.getFullYear()),
    m: String(d.getMonth() + 1),
    d: String(d.getDate()),
    hh: pad(d.getHours()),
    mm: pad(d.getMinutes()),
  };
  // ⚠️ 一次正则替换，别链式 `.replace("{m}", …)` —— 同一个图案里 `{m}` 和 `{mm}`
  //    并存时，链式替换的顺序会变成一条隐藏约定（谁先谁后结果不同）。
  return pattern.replace(/\{(y|m|d|hh|mm)\}/g, (_, k: string) => fill[k] ?? "");
}

/**
 * 日期 key → 显示用文案。
 *
 * ## ⚠️ 为什么图案（pattern）要从外面传
 *
 * 「2026年10月28日」是**中文的**写法 —— 英文是 `Oct 28, 2026`。
 * 把中文塞进这个纯函数，等于让「格式化」和「语言」绑死。
 *
 * 照 `todo/model.ts` 的 `dueLabel(iso, nowMs, labels)` 的做法：
 * **纯函数只管拆和填，文案由调用方从 `t()` 拿。**
 *
 * @param key `"2026-10-28"`
 * @param pattern 含 `{y}` `{m}` `{d}` 的模板，如 `"{y}年{m}月{d}日"`
 */
export function fmtDay(key: string, pattern: string): string {
  const parts = key.split("-").map(Number);
  if (parts.length !== 3 || parts.some((n) => Number.isNaN(n))) {
    return key; // 认不出就原样返回，**别编一个今天**
  }
  const [y, m, d] = parts;
  return pattern
    .replace("{y}", String(y))
    .replace("{m}", String(m))
    .replace("{d}", String(d));
}

/**
 * 毫秒 → 耗时文案。
 *
 * ⚠️ `undefined` / `null` ⇒ `"—"`，**不是 `"0ms"`**。
 * 「不知道多久」和「零耗时」是两件事（三态里 `ok = undefined` 同理）。
 */
export function fmtDuration(ms: number | undefined | null): string {
  if (ms === undefined || ms === null) return "—";
  return ms >= 1000 ? `${(ms / 1000).toFixed(1)}s` : `${ms}ms`;
}

/**
 * 超过这个毫秒数就算「慢」，列表里标强调色。
 *
 * 1 秒：普通工具调用（读文件、写文件）都是个位数毫秒；
 * 上到秒级说明是 `bash` / `cargo` 这类真在干活的。
 */
export const SLOW_MS = 1000;

/** 日历里的一格。`null` 表示补位空格（1 号之前的空白）。 */
export interface DayCell {
  /** `"2026-10-28"` */
  key: string;
  /** 几号（1-31） */
  day: number;
  /** 这天有没有记录（决定能不能点） */
  selectable: boolean;
}

/**
 * 造一个月的日历格子（**周一为第一列**，跟中文习惯一致）。
 *
 * 返回值长度不固定（28~37），因为要补首尾空格。
 * 调用方按 7 列铺开放即可。
 *
 * @param year 2026
 * @param month **1-based**（10 = 十月）⚠️ 不是 JS `Date` 的 0-based
 * @param daysWithRecords 有记录的日期 key 集合。
 *
 *   ⚠️ **`undefined` = 还不知道** ⇒ **全部可点**。
 *   不能当成空集合 —— 那会全置灰，等于告诉用户「这些天都没有记录」，
 *   而实际是「我们还没拿到这份数据」。**「不知道」和「没有」是两件事。**
 */
export function buildMonthGrid(
  year: number,
  month: number,
  daysWithRecords?: ReadonlySet<string>,
): (DayCell | null)[] {
  const first = new Date(year, month - 1, 1);
  const daysInMonth = new Date(year, month, 0).getDate();

  // JS `getDay()`：周日 = 0。要「周一为第一列」⇒ 周日要排到最后（第 6 位）。
  const weekday = first.getDay(); // 0..6
  const lead = (weekday + 6) % 7; // 周一=0, 周二=1, …周日=6

  const cells: (DayCell | null)[] = [];
  for (let i = 0; i < lead; i++) cells.push(null);

  for (let d = 1; d <= daysInMonth; d++) {
    const key = `${year}-${pad(month)}-${pad(d)}`;
    cells.push({
      key,
      day: d,
      // 不知道（undefined）⇒ 全部可点；知道才按集合判断
      selectable: daysWithRecords === undefined || daysWithRecords.has(key),
    });
  }
  return cells;
}

/** 按日期 key 分组（**保持原顺序** —— 后端已经排好了，别再排一次）。 */
export function groupByDay<T>(
  items: readonly T[],
  dayKeyOf: (item: T) => string,
): { day: string; items: T[] }[] {
  const out: { day: string; items: T[] }[] = [];
  for (const it of items) {
    const day = dayKeyOf(it);
    const last = out[out.length - 1];
    // ⚠️ 只跟**上一组**比，不做全局 map —— 全局 map 会把不连续的同一天合并，
    //    而后端给的是「按时间倒序」，同一天必然是连续的。
    if (last && last.day === day) {
      last.items.push(it);
    } else {
      out.push({ day, items: [it] });
    }
  }
  return out;
}

/**
 * **聊天流里哪几条消息前面要插一条每日分割线** —— 返回 `消息下标 → 日期 key`。
 *
 * ## 为什么住在这里
 *
 * 它原来是 `ChatView` 里的一个内联 `$derived`，**在组件里量不出来** ——
 * 而它的错法（多一条 / 少一条 / 位置错一格）都**不会崩**，只会默默显示错。
 *
 * ## 判据
 *
 * 逐条看**消息自己的** `at`，跟「上一条有日期的」比：
 *
 * - 换天了 ⇒ 这条前面插
 * - 没有 `at` ⇒ **跳过**（不知道是哪天，不能凭空插一条）
 *
 * ⚠️ 没有 `at` 的那条**不更新** `prev` —— 它不该把日期往前推。
 * 实时流里「刚发出去、`turnStart` 还没到」就是这种状态：不插，也不污染下一条。
 *
 * ⚠️ **判到的是「消息」不是「轮」**：同一轮的 user 和 assistant 共用同一个
 * `at`（`reducer` 回填的）⇒ 天然不会被切开。
 */
export function dayBreakIndices(
  messages: readonly { at?: string }[],
): Map<number, string> {
  const out = new Map<number, string>();
  let prev = "";
  messages.forEach((m, i) => {
    const key = localDayKey(m.at ?? "");
    if (key && key !== prev) {
      out.set(i, key);
      prev = key;
    }
  });
  return out;
}

/**
 * 把某一天（本地）变成查询用的 **UTC 闭区间** `[from, to]`。
 *
 * 后端 `list_turns` 的 `from` / `to` 是**字符串比较**，而 `started_at` 是
 * `"2026-10-28T02:14:23.703Z"` 这种格式 ⇒ 边界必须也写成带 `Z` 的 UTC。
 *
 * ```text
 * 本地 10-28 00:00:00 (UTC+8)  =  10-27T16:00:00Z
 * 本地 10-28 23:59:59.999      =  10-28T15:59:59.999Z
 * ```
 *
 * ⚠️ 用 `< 次日 00:00` 而不是 `<= 23:59:59` 来避开毫秒边界
 * （记录可能带毫秒，`<= ...23:59:59Z` 会漏掉 `23:59:59.500`）。
 */
export function dayRangeUtc(key: string): { from: string; to: string } {
  const [y, m, d] = key.split("-").map(Number);
  const start = new Date(y, m - 1, d, 0, 0, 0, 0);
  const end = new Date(y, m - 1, d + 1, 0, 0, 0, 0);
  // 上界减 1 毫秒 ⇒ 包含当天的最后一毫秒，不含次日
  const lastMs = new Date(end.getTime() - 1);
  return { from: start.toISOString(), to: lastMs.toISOString() };
}

function pad(n: number): string {
  return String(n).padStart(2, "0");
}
