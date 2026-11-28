/**
 * ⭐ **xlsx 网格的纯逻辑**（列宽 / 合并 / 截断）—— #1172。
 *
 * ## 为什么单独一层
 *
 * `exceljs` 吐出来的是它自己的对象图（`Worksheet` / `Cell` / `model.merges`）。
 * 判据要是写在组件里、拿着 `Worksheet` 当场算，就**只能在真浏览器里验**，
 * 跑不了单测 —— 而这张表要守的恰好是三条「算错了不报错」的判据：
 *
 * | 判据 | 算错的后果 |
 * |---|---|
 * | 列宽换算 | 每列都差几像素，看着「有点歪」，没人会报 bug |
 * | 合并区域 | 少算一格 ⇒ 整行错位；多算一格 ⇒ 表格多出一列 |
 * | 截断 | 静默少行 —— 用户以为文件就这么多行 |
 *
 * 所以这里**只吃数字和字符串**，不 import `exceljs`。组件负责把库的对象
 * 摘成这几样简单形状，判据全在这里（有单测）。
 *
 * ## 坐标一律 1-based
 *
 * 跟 Excel 的 `A1` 引用同一套坐标 —— 不在这里做「转成 0-based 再转回去」，
 * 那是 off-by-one 的温床。范围是闭区间：`A1:C3` = 行 1..=3、列 1..=3。
 */

/**
 * 一列没设宽度时按 Excel 的**默认列宽**算：8.43 字符。
 *
 * ⚠️ 这个数不是拍的：Excel 新建工作簿的默认列宽就是 8.43，对应 64px
 * （`8.43 × 7 + 5 = 64.01`）。不写死的话，没设宽度的表格会把列压到几像素，
 * 看着像「这份文件坏了」。
 */
export const DEFAULT_COL_WIDTH_CHARS = 8.43;

/**
 * Excel 的列上限（XFD = 16384）。
 *
 * ⚠️ 超出的引用按**认不出**处理（返回 `null`），不返回几万列的坐标：
 * 一个坏 merge（比如 `A1:XZZ1`）进来会把表格列数直接顶到几万，
 * 浏览器当场卡死，而且看起来像「这份文件打不开」。
 */
export const MAX_EXCEL_COL = 16384;

/**
 * 字符宽 → 像素。`px = width × 7 + 5`。
 *
 * ⭐ 这条换算不是估的：2026-11-28 在真浏览器里逐列核对过 `business.xlsx`
 * （7 列全部一致，见 #1172 评论 ③）。Excel 的列宽单位是「默认字体的字符数」，
 * 7px/字符 + 5px 内边距是它自己的公式。
 *
 * ⚠️ **别把它跟「整张表的宽度」混为一谈**：#1172 里还记着
 * `business.xlsx` 总宽 **723px** —— 那是那天探针里 `table` 的 `offsetWidth`，
 * 含探针自己加的 padding/border；七列 colgroup 之和是 **679px**。
 * 两个数都对，口径不同。`totalWidthPx()` 给的是后者。
 */
export function charWidthToPx(chars: number | undefined): number {
  const w =
    typeof chars === "number" && Number.isFinite(chars) && chars > 0
      ? chars
      : DEFAULT_COL_WIDTH_CHARS;
  return Math.round(w * 7 + 5);
}

/** 每列的 px 宽。空数组 = 没有列。 */
export function columnWidthsPx(widths: readonly (number | undefined)[]): number[] {
  return widths.map(charWidthToPx);
}

/**
 * 表的总宽（px）—— ⚠️ **必须显式传给 `<table>` 的 `width`**。
 *
 * ## 不传会怎样（实测，不是理论）
 *
 * `table-layout: fixed` 在 `width: auto` 的表格上**不起作用**。只设 `colgroup`
 * 不设表宽时，一个 70 字的长文本格会把整张表撑到 **1631px**（7 列的
 * `business.xlsx` 列宽之和本来 679px），列宽变成 650/242/242/242 ——
 * 而且**不报错、不警告**，就是列宽悄悄变了。
 *
 * 显式设 `width: 679px` 之后才回到 `colgroup` 的定义。
 */
export function totalWidthPx(widths: readonly number[]): number {
  return widths.reduce((a, b) => a + b, 0);
}

/** 闭区间的矩形范围（1-based，两端都含）。 */
export type Range = {
  top: number;
  left: number;
  bottom: number;
  right: number;
};

/** 合并信息：谁占几行几列，以及谁被吃掉了。 */
export type MergeInfo = {
  /** 锚点格（左上）→ 它占多少 */
  anchors: Map<string, { rowSpan: number; colSpan: number }>;
  /** 被吃掉的格子（不渲染，否则表格会多出格子） */
  covered: Set<string>;
};

/** 坐标键。`"3,2"` = 第 3 行第 2 列。 */
export function cellKey(row: number, col: number): string {
  return `${row},${col}`;
}

/**
 * `"A1"` / `"AB12"` → 行列号。认不出返回 `null`。
 *
 * ⚠️ 只认**大写**字母（Excel 存的就是大写）。小写也收，但别指望 —— 它只是
 * 免得上游哪天换成小写就整份合并失效，那种失效是静默的。
 */
export function parseRef(ref: string): { row: number; col: number } | null {
  const m = /^\$?([A-Za-z]{1,3})\$?(\d+)$/.exec(ref.trim());
  if (!m) return null;
  const letters = m[1].toUpperCase();
  let col = 0;
  for (const ch of letters) col = col * 26 + (ch.charCodeAt(0) - 64);
  const row = Number(m[2]);
  if (!Number.isFinite(row) || row < 1 || col < 1) return null;
  if (col > MAX_EXCEL_COL) return null;
  return { row, col };
}

/** `"A1:C3"` → 范围。单格 `"A1"` 也算一个 1×1 的范围。认不出返回 `null`。 */
export function parseRange(ref: string): Range | null {
  const parts = ref.split(":");
  if (parts.length === 1) {
    const one = parseRef(parts[0]);
    return one ? { top: one.row, left: one.col, bottom: one.row, right: one.col } : null;
  }
  if (parts.length !== 2) return null;
  const a = parseRef(parts[0]);
  const b = parseRef(parts[1]);
  if (!a || !b) return null;
  return {
    top: Math.min(a.row, b.row),
    bottom: Math.max(a.row, b.row),
    left: Math.min(a.col, b.col),
    right: Math.max(a.col, b.col),
  };
}

/**
 * 合并区域表 → 锚点 + 被覆盖格。
 *
 * ⚠️ **认不出的引用直接跳过**，不抛。理由：一个坏 merge 不该让整份表格
 * 打不开 —— 少一个合并框比「文件打不开」好得多。跳过是可接受的降级，
 * 但锚点/覆盖两边的判断必须一致（同一个 ref 要么都算，要么都不算）。
 */
export function buildMerges(refs: readonly string[]): MergeInfo {
  const anchors = new Map<string, { rowSpan: number; colSpan: number }>();
  const covered = new Set<string>();
  for (const ref of refs) {
    const r = parseRange(ref);
    if (!r) continue;
    const rowSpan = r.bottom - r.top + 1;
    const colSpan = r.right - r.left + 1;
    // 1×1 的「合并」等于没合并（Excel 里存得出来，视觉效果为零）
    if (rowSpan === 1 && colSpan === 1) continue;
    anchors.set(cellKey(r.top, r.left), { rowSpan, colSpan });
    for (let row = r.top; row <= r.bottom; row += 1) {
      for (let col = r.left; col <= r.right; col += 1) {
        if (row === r.top && col === r.left) continue;
        covered.add(cellKey(row, col));
      }
    }
  }
  return { anchors, covered };
}

/**
 * 行数上限。超过就不往 DOM 里塞了。
 *
 * 依据：实测 5000 行 = 70ms / 35000 格（约 13ms 每千行），再往上就是
 * 「右栏卡一下」的量级。**不做虚拟滚动**是第一版的定案（见 #1172）。
 */
export const MAX_ROWS = 5000;

/**
 * 格子数上限（30 万）。行 × 列超了要接着砍行。
 *
 * 为什么两个上限都要：5000 行 × 7 列是 3.5 万格，随便塞；但 5000 行 ×
 * 200 列就是 100 万格 —— 单看行数不拦它。两个阈值取**先到的那个**。
 */
export const MAX_CELLS = 300_000;

/** 该渲染多少、砍了什么。 */
export type GridPlan = {
  /** 实际渲染的行数 */
  rows: number;
  /** 实际渲染的列数（目前**不砍列** —— 横滚本来就是刚需） */
  cols: number;
  /** 文件里一共有多少行 */
  totalRows: number;
  /** 文件里一共有多少列 */
  totalCols: number;
  /** 砍了行（`rows < totalRows`） */
  truncatedRows: boolean;
  /** 砍的原因是格子数，而不是行数 —— 提示语不一样 */
  byCells: boolean;
};

/**
 * 算该渲染多少。
 *
 * ⚠️ **列永远不砍**：60 列的表横滚就是了，砍掉列等于用户根本不知道
 * 右边还有数据。砍行则必须说出来（见组件里的提示条）。
 */
export function planGrid(totalRows: number, totalCols: number): GridPlan {
  const safeRows = Math.max(0, Math.floor(totalRows));
  const safeCols = Math.max(0, Math.floor(totalCols));
  let rows = Math.min(safeRows, MAX_ROWS);
  let byCells = false;
  if (safeCols > 0 && rows * safeCols > MAX_CELLS) {
    rows = Math.max(1, Math.floor(MAX_CELLS / safeCols));
    byCells = true;
  }
  return {
    rows,
    cols: safeCols,
    totalRows: safeRows,
    totalCols: safeCols,
    truncatedRows: rows < safeRows,
    byCells,
  };
}

/**
 * 单元格内容的**水平对齐**（`left` | `right` | `center`）。
 *
 * 没显式设对齐时：数字靠右、其余靠左 —— 这是 Excel 自己的默认行为。
 * 不做的话整张表看着都像文本，数字列没法竖着比大小。
 */
export type HAlign = "left" | "right" | "center";

export function defaultAlign(isNumeric: boolean): HAlign {
  return isNumeric ? "right" : "left";
}
