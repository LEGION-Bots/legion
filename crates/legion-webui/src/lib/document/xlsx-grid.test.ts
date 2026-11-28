/**
 * `xlsx-grid.ts` 的单测 —— 守的是三条「算错了不报错」的判据（见那个文件头）。
 *
 * ⚠️ 这里的期望值**尽量来自实测**，不是拿公式反推公式：
 * 列宽那组 7 个数字是 2026-11-28 真浏览器里逐列量出来的
 * （`business.xlsx`，见 #1172 评论 ③），`px = width × 7 + 5` 是**解释**它，
 * 不是它成立的理由。公式改了这组数字必须跟着变红。
 */
import { describe, expect, it } from "vitest";
import {
  DEFAULT_COL_WIDTH_CHARS,
  MAX_CELLS,
  MAX_ROWS,
  buildMerges,
  cellKey,
  charWidthToPx,
  columnWidthsPx,
  defaultAlign,
  parseRange,
  parseRef,
  planGrid,
  totalWidthPx,
} from "./xlsx-grid";

describe("charWidthToPx", () => {
  it("实测的 7 列逐列一致（business.xlsx）", () => {
    // 期望 px 是量出来的读数，width 是反推 —— 两边都记着，改一边就得对另一边
    const measured: Array<[number, number]> = [
      [14, 103], // A
      [12, 89], // B
      [16, 117], // C
      [8, 61], // D
      [10, 75], // E
      [12, 89], // F
      [20, 145], // G
    ];
    for (const [width, px] of measured) {
      expect(charWidthToPx(width)).toBe(px);
    }
  });

  it("7 列之和 = 679px（colgroup 口径）", () => {
    const widths = [14, 12, 16, 8, 10, 12, 20].map(charWidthToPx);
    expect(widths).toEqual([103, 89, 117, 61, 75, 89, 145]);
    expect(totalWidthPx(widths)).toBe(679);
  });

  it("没设宽度按 Excel 默认 8.43 字符算", () => {
    // 8.43 × 7 + 5 = 64.01 → 64
    expect(charWidthToPx(undefined)).toBe(64);
    expect(charWidthToPx(DEFAULT_COL_WIDTH_CHARS)).toBe(64);
  });

  it("0 / 负数 / NaN / Infinity 都按默认宽 —— 不返回 5px 的细柱", () => {
    for (const bad of [0, -3, Number.NaN, Number.POSITIVE_INFINITY]) {
      expect(charWidthToPx(bad)).toBe(64);
    }
  });

  it("小数宽会四舍五入，不是截断", () => {
    expect(charWidthToPx(8.5)).toBe(65); // 8.5*7+5 = 64.5 → 65
  });
});

describe("columnWidthsPx", () => {
  it("空数组 → 空（没有列）", () => {
    expect(columnWidthsPx([])).toEqual([]);
  });

  it("逐列换算，缺宽的补默认", () => {
    expect(columnWidthsPx([14, undefined, 8])).toEqual([103, 64, 61]);
  });
});

describe("parseRef", () => {
  it("A1 / Z1 / AA1 / AB12", () => {
    expect(parseRef("A1")).toEqual({ row: 1, col: 1 });
    expect(parseRef("Z1")).toEqual({ row: 1, col: 26 });
    expect(parseRef("AA1")).toEqual({ row: 1, col: 27 });
    expect(parseRef("AB12")).toEqual({ row: 12, col: 28 });
  });

  it("绝对引用（$）也认", () => {
    expect(parseRef("$B$7")).toEqual({ row: 7, col: 2 });
    expect(parseRef("$B7")).toEqual({ row: 7, col: 2 });
  });

  it("小写也认（上游哪天变了不至于整份合并静默失效）", () => {
    expect(parseRef("b7")).toEqual({ row: 7, col: 2 });
  });

  it("认不出返回 null，不抛", () => {
    for (const bad of ["", "A", "1", "A0", "A-1", "1A", "A1B", "AAAA1"]) {
      expect(parseRef(bad), bad).toBeNull();
    }
  });

  it("AAA1 是**合法**格（703 列，Excel 上限 16384）", () => {
    expect(parseRef("AAA1")).toEqual({ row: 1, col: 703 });
  });

  it("超过 Excel 列上限（XFD）的引用按认不出处理 —— 不返回几万列坐标", () => {
    expect(parseRef("XFD1")).toEqual({ row: 1, col: 16384 });
    expect(parseRef("XFE1")).toBeNull();
    expect(parseRef("ZZZ1")).toBeNull();
  });
});

describe("parseRange", () => {
  it("单格 = 1×1", () => {
    expect(parseRange("B2")).toEqual({ top: 2, left: 2, bottom: 2, right: 2 });
  });

  it("正常区域", () => {
    expect(parseRange("A1:C3")).toEqual({ top: 1, left: 1, bottom: 3, right: 3 });
  });

  it("倒着写（C3:A1）也归一成左上-右下", () => {
    expect(parseRange("C3:A1")).toEqual({ top: 1, left: 1, bottom: 3, right: 3 });
  });

  it("实测那条 A63:D63", () => {
    expect(parseRange("A63:D63")).toEqual({ top: 63, left: 1, bottom: 63, right: 4 });
  });

  it("认不出返回 null", () => {
    for (const bad of ["", "A1:", ":A1", "A1:B2:C3", "A1:B"]) {
      expect(parseRange(bad), bad).toBeNull();
    }
  });
});

describe("buildMerges", () => {
  it("A63:D63 → 锚点是 1 个，被覆盖 3 个（colSpan 4）", () => {
    const { anchors, covered } = buildMerges(["A63:D63"]);
    expect(anchors.get(cellKey(63, 1))).toEqual({ rowSpan: 1, colSpan: 4 });
    expect([...covered].sort()).toEqual(
      [cellKey(63, 2), cellKey(63, 3), cellKey(63, 4)].sort(),
    );
    // 锚点自己**不在**被覆盖集合里 —— 否则它不渲染，那一格就空了
    expect(covered.has(cellKey(63, 1))).toBe(false);
  });

  it("2×3 的块：锚点 1 个，覆盖 5 个", () => {
    const { anchors, covered } = buildMerges(["B2:D3"]);
    expect(anchors.get(cellKey(2, 2))).toEqual({ rowSpan: 2, colSpan: 3 });
    expect(covered.size).toBe(5);
  });

  it("1×1 的「合并」忽略（视觉为零，算进去会平白多一个 anchor）", () => {
    const { anchors, covered } = buildMerges(["C5"]);
    expect(anchors.size).toBe(0);
    expect(covered.size).toBe(0);
  });

  it("坏 ref 跳过，不影响好的那条", () => {
    const { anchors } = buildMerges(["garbage", "A1:B2", ""]);
    expect(anchors.size).toBe(1);
    expect(anchors.get(cellKey(1, 1))).toEqual({ rowSpan: 2, colSpan: 2 });
  });

  it("空表 → 两个空集合（不是 undefined）", () => {
    const { anchors, covered } = buildMerges([]);
    expect(anchors.size).toBe(0);
    expect(covered.size).toBe(0);
  });
});

describe("planGrid", () => {
  it("小表全渲染、不标截断", () => {
    expect(planGrid(65, 7)).toEqual({
      rows: 65,
      cols: 7,
      totalRows: 65,
      totalCols: 7,
      truncatedRows: false,
      byCells: false,
    });
  });

  it("恰好等于行数上限 → 不算截断（边界是「超过」）", () => {
    expect(planGrid(MAX_ROWS, 7).truncatedRows).toBe(false);
  });

  it("超一行就截断", () => {
    const p = planGrid(MAX_ROWS + 1, 7);
    expect(p.rows).toBe(MAX_ROWS);
    expect(p.truncatedRows).toBe(true);
    expect(p.byCells).toBe(false);
  });

  it("行数没超但格子数超了 → 按格子数砍行，并且标 byCells", () => {
    // 5000 行 × 100 列 = 50 万格 > 30 万 ⇒ 砍到 3000 行
    const p = planGrid(MAX_ROWS, 100);
    expect(p.rows).toBe(MAX_CELLS / 100);
    expect(p.truncatedRows).toBe(true);
    expect(p.byCells).toBe(true);
    expect(p.rows * 100).toBeLessThanOrEqual(MAX_CELLS);
  });

  it("列数极多时至少留 1 行（不是 0 行白屏）", () => {
    const p = planGrid(10, MAX_CELLS * 2);
    expect(p.rows).toBe(1);
    expect(p.byCells).toBe(true);
  });

  it("列永远不砍", () => {
    const p = planGrid(10, 500);
    expect(p.cols).toBe(500);
    expect(p.totalCols).toBe(500);
  });

  it("空表（0 行 0 列）不炸", () => {
    expect(planGrid(0, 0)).toEqual({
      rows: 0,
      cols: 0,
      totalRows: 0,
      totalCols: 0,
      truncatedRows: false,
      byCells: false,
    });
  });

  it("负数 / 小数归一，不返回负行数", () => {
    expect(planGrid(-5, -2).rows).toBe(0);
    expect(planGrid(10.9, 7.2).rows).toBe(10);
  });
});

describe("defaultAlign", () => {
  it("数字靠右、文字靠左（Excel 自己的默认）", () => {
    expect(defaultAlign(true)).toBe("right");
    expect(defaultAlign(false)).toBe("left");
  });
});
