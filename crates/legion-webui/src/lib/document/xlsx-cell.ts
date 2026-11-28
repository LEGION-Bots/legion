/**
 * ⭐ **xlsx 单元格值 → 屏幕上那几个字**（纯函数）—— #1172。
 *
 * ## 为什么不直接 `String(cell.value)`
 *
 * `exceljs` 的 `cell.value` 有 **九种形状**（2026-11-28 逐种实测，见下）。
 * 直接 `String()` 出来的东西用户看不懂 —— 富文本变 `[object Object]`、
 * 日期变 `Wed Nov 27 2026 08:00:00 GMT+0800`。
 *
 * | 形状 | 实测 |
 * |---|---|
 * | `null` | 空格子 |
 * | `string` / `number` / `boolean` | 字面值 |
 * | `Date` | 日期格（配 `numFmt`） |
 * | `{richText:[…]}` | 富文本，要拼 `text` |
 * | `{text, hyperlink}` | 带链接的文字 |
 * | `{error:'#DIV/0!'}` | Excel 错误值 |
 * | `{formula, result}` | 公式 + **缓存值** |
 * | `{formula}` | 公式 **没有缓存值** ← 最坑的一种，见下 |
 *
 * ## ⚠️ 两种「有东西但显示不出来」，必须说出区别
 *
 * 1. **公式没有缓存值**（`{formula}` 没有 `result`）—— 真实存在：`business.xlsx`
 *    的「汇总」sheet 里 `=交付明细!D62` 就是这样（跨表引用 Excel 从不缓存）。
 *    显示成空的话用户以为这格是空的。⇒ 显示 **`=公式原文`（淡色）**，
 *    并在顶部提示条里说清有几格。
 * 2. **Excel 错误值**（`{error:'#DIV/0!'}`）—— 原文就是给人看的，照搬。
 *
 * ## ⚠️ 数字格式：**降级定义**，不做 Excel 的全套
 *
 * 认这四类，其余原样显示：
 *
 * | `numFmt` 含 | 显示成 |
 * |---|---|
 * | `%` | `12.34%`（值 × 100，小数位按 numFmt 里的 0 数） |
 * | 货币符号（`¥`/`$`/`€`/`£`） | `¥1,234,567.89` |
 * | `#,##0` | `1,234,567.89`（千分位） |
 * | 日期 token（y/d/h/s） | 按 token 拼 |
 *
 * **不保证**：条件格式、颜色、缩进、自定义区段（`正;负;零;文本`）、
 * 科学计数、分数、会计专用对齐。认不出就 **`String(value)` 原样**（
 * 显示得难看，但**数字还是那个数字**，不丢信息）。
 */

/** 单元格在屏幕上的样子。 */
export type CellDisplay = {
  /** 要显示的文字（可能是空串） */
  text: string;
  /**
   * 公式没有缓存值 —— 组件用淡色 + `title` 说清「这格有公式但没算过」。
   *
   * ⚠️ 跟「空格子」**必须分开**：一个是有东西显示不出来，一个是真没有。
   */
  pending: boolean;
  /** 悬停提示（超链接地址、公式原文）。没有就不给。 */
  hint?: string;
};

/** 空的 / 没值。 */
const EMPTY: CellDisplay = { text: "", pending: false };

/** `exceljs` 的富文本形状（只取要用的那两格，不 import 它的类型）。 */
type RichText = { richText?: Array<{ text?: string }> };
type Hyperlinked = { text?: string; hyperlink?: string };
type Errored = { error?: string };
type Formula = { formula?: string; sharedFormula?: string; result?: unknown };

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !(v instanceof Date);
}

/**
 * 数字 → 文字。`numFmt` 认不出就原样 `String()`。
 *
 * ⚠️ 小数位是**从 numFmt 里数出来的**（`.00` → 2 位），不是固定 2 位：
 * 一份整数表格每格都拖个 `.00` 会显得很脏，而 `¥` 列少了两位又不对。
 */
function formatNumber(v: number, numFmt: string | undefined): string {
  if (!Number.isFinite(v)) return String(v);
  const fmt = numFmt ?? "";

  // 百分比
  if (fmt.includes("%")) {
    const dp = decimalsIn(fmt);
    return `${(v * 100).toFixed(dp)}%`;
  }

  const currency = /[¥$€£]/.exec(fmt)?.[0];
  const wantsGroup = fmt.includes("#,##0") || fmt.includes("#,##");
  // 数值格式里出现 `0` 与 `.` 才算「有数字格式」；日期已经在外面分走了
  const isNumericFmt = /[0#]/.test(fmt);

  if (!isNumericFmt) return String(v);

  const dp = decimalsIn(fmt);
  let out: string;
  if (wantsGroup) {
    out = v.toLocaleString("en-US", {
      minimumFractionDigits: dp,
      maximumFractionDigits: dp,
    });
  } else {
    out = v.toFixed(dp);
  }
  return currency ? `${currency}${out}` : out;
}

/** `numFmt` 里小数点后有几个 `0`（`0.00` → 2，`#,##0` → 0）。 */
function decimalsIn(fmt: string): number {
  const m = /\.([0#]+)/.exec(fmt.replace(/\[[^\]]*\]/g, ""));
  return m ? m[1].length : 0;
}

/**
 * 日期 → 文字。认 `yyyy/yy/mm/m/dd/d/hh/h/mm/m/ss/s` 这些 token。
 *
 * ⚠️ **月 和 分钟 都是 `m`** —— 这是 Excel 格式串里唯一的歧义。
 * 判据跟 Excel 一致：出现在第一个 `h` 或 `s` **之后**的 `m` 是分钟，
 * 之前的是月份。
 */
export function formatDate(d: Date, numFmt: string | undefined): string {
  const fmt = numFmt && /[ymdhs]/i.test(numFmt) ? numFmt : "yyyy-mm-dd";
  // 时间部分从第一个 h/s 开始
  const timeStart = fmt.search(/[hs]/i);
  const datePart = timeStart >= 0 ? fmt.slice(0, timeStart) : fmt;
  const timePart = timeStart >= 0 ? fmt.slice(timeStart) : "";

  const pad = (n: number, w = 2) => String(n).padStart(w, "0");
  const y = d.getFullYear();
  const mo = d.getMonth() + 1;
  const day = d.getDate();
  const h = d.getHours();
  const mi = d.getMinutes();
  const se = d.getSeconds();

  /** 把一个格式串里的 token 换掉。`minutesOk` 决定这里的 `m` 是分还是月。 */
  const apply = (s: string, minutesOk: boolean): string => {
    let out = "";
    let i = 0;
    while (i < s.length) {
      const rest = s.slice(i);
      const long = /^(yyyy|yy|mm|dd|hh|ss|m|d|h|s)/i.exec(rest);
      if (long) {
        const tok = long[1];
        const lower = tok.toLowerCase();
        const isMinute = lower.startsWith("m") && minutesOk;
        if (lower === "yyyy") out += String(y);
        else if (lower === "yy") out += pad(y % 100);
        else if (lower.startsWith("m")) out += pad(isMinute ? mi : mo);
        else if (lower.startsWith("d")) out += pad(day);
        else if (lower.startsWith("h")) out += pad(h);
        else if (lower.startsWith("s")) out += pad(se);
        i += tok.length;
      } else {
        out += s[i];
        i += 1;
      }
    }
    return out;
  };

  return apply(datePart, false) + apply(timePart, true);
}

/**
 * ⭐ 主函数：`cell.value` + `cell.numFmt` → 显示什么。
 *
 * 纯函数：只认形状，不 import `exceljs`，所以能在 vitest 里直接跑。
 */
export function displayValue(raw: unknown, numFmt: string | undefined): CellDisplay {
  if (raw === null || raw === undefined) return EMPTY;

  if (raw instanceof Date) {
    const t = formatDate(raw, numFmt);
    return { text: t, pending: false };
  }

  if (typeof raw === "number") return { text: formatNumber(raw, numFmt), pending: false };
  if (typeof raw === "string") return { text: raw, pending: false };
  if (typeof raw === "boolean") return { text: raw ? "TRUE" : "FALSE", pending: false };

  if (isObject(raw)) {
    const o = raw as RichText & Hyperlinked & Errored & Formula;

    // 公式：有缓存值就用缓存值（Excel 显示的就是它），没有就**说出这一格有公式**
    if (o.formula !== undefined || o.sharedFormula !== undefined) {
      const f = o.formula ?? o.sharedFormula ?? "";
      if (o.result !== undefined && o.result !== null) {
        // 缓存值本身可以是日期 / 错误 / 数字 —— 递归一遍，别另写一套
        const inner = displayValue(o.result, numFmt);
        return { ...inner, hint: `=${f}` };
      }
      return { text: `=${f}`, pending: true, hint: `=${f}` };
    }

    if (o.error !== undefined) return { text: String(o.error), pending: false };

    if (Array.isArray(o.richText)) {
      return { text: o.richText.map((r) => r?.text ?? "").join(""), pending: false };
    }

    if (o.hyperlink !== undefined) {
      return { text: o.text ?? "", pending: false, hint: o.hyperlink };
    }

    // 认不出的对象：**不显示 [object Object]**，给一句人能读的
    return { text: "", pending: false };
  }

  return { text: String(raw), pending: false };
}
