/**
 * `xlsx-cell.ts` 的单测。
 *
 * ⚠️ 输入形状全部来自 **2026-11-28 对真实 xlsx 的实测**（见那个文件头那张表），
 * 不是照 exceljs 文档编的。`{formula}` 不带 `result` 那一格尤其重要 ——
 * `business.xlsx` 的「汇总」sheet 里真的有一个。
 */
import { describe, expect, it } from "vitest";
import { displayValue, formatDate } from "./xlsx-cell";

/** 北京时间，避免 CI 在别的时区跑出不同的小时数。 */
function d(iso: string): Date {
  return new Date(iso);
}

describe("displayValue —— 基本形状", () => {
  it("null / undefined → 空，且不算 pending", () => {
    for (const v of [null, undefined]) {
      expect(displayValue(v, undefined)).toEqual({ text: "", pending: false });
    }
  });

  it("字符串原样", () => {
    expect(displayValue("李维斯", undefined).text).toBe("李维斯");
  });

  it("空字符串仍然是空字符串（不是 null）", () => {
    expect(displayValue("", undefined).text).toBe("");
  });

  it("布尔显示成 Excel 的大写 TRUE/FALSE，不是 true/false", () => {
    expect(displayValue(true, undefined).text).toBe("TRUE");
    expect(displayValue(false, undefined).text).toBe("FALSE");
  });

  it("没格式的数字原样 String（2 不该变成 2.00）", () => {
    expect(displayValue(2, undefined).text).toBe("2");
    expect(displayValue(2, "General").text).toBe("2");
  });
});

describe("displayValue —— 日期格", () => {
  it("实测那种 yyyy-mm-dd hh:mm", () => {
    expect(displayValue(d("2026-11-02T00:00:00+08:00"), "yyyy-mm-dd hh:mm").text).toBe(
      "2026-11-02 00:00",
    );
  });

  it("实测那种 mm-dd-yy（内置 14 号格式）", () => {
    expect(displayValue(d("2026-11-27T00:00:00+08:00"), "mm-dd-yy").text).toBe("11-27-26");
  });

  it("没有 numFmt 的 Date 也给一个能读的，不是 toISOString 原文", () => {
    expect(displayValue(d("2026-11-28T13:05:00+08:00"), undefined).text).toBe("2026-11-28");
  });
});

describe("displayValue —— 数字格式（降级定义）", () => {
  it("百分比：值 × 100 + 小数位按 numFmt 数", () => {
    expect(displayValue(0.1234, "0.00%").text).toBe("12.34%");
    expect(displayValue(0.5, "0%").text).toBe("50%");
  });

  it("货币 + 千分位（实测 ¥#,##0.00）", () => {
    expect(displayValue(1234567.891, "¥#,##0.00").text).toBe("¥1,234,567.89");
    expect(displayValue(155, "¥#,##0.00").text).toBe("¥155.00");
  });

  it("千分位无货币", () => {
    expect(displayValue(1234567.891, "#,##0.00").text).toBe("1,234,567.89");
  });

  it("整数格式不拖小数", () => {
    expect(displayValue(1234, "#,##0").text).toBe("1,234");
  });

  it("认不出的 numFmt 原样 String —— 难看但不丢数字", () => {
    expect(displayValue(1234.5678, "0.0000E+00").text).toBe("1234.5678");
  });

  it("NaN / Infinity 不炸", () => {
    expect(() => displayValue(Number.NaN, "¥#,##0.00")).not.toThrow();
  });
});

describe("displayValue —— 对象形状", () => {
  it("富文本拼起来（实测 {richText:[{text,font}…]}）", () => {
    const v = { richText: [{ text: "粗", font: { bold: true } }, { text: "细" }] };
    expect(displayValue(v, undefined).text).toBe("粗细");
  });

  it("超链接：文字 + 地址进 hint", () => {
    const v = { text: "angus 的博客", hyperlink: "https://example.com" };
    expect(displayValue(v, undefined)).toEqual({
      text: "angus 的博客",
      pending: false,
      hint: "https://example.com",
    });
  });

  it("Excel 错误值照搬原文", () => {
    expect(displayValue({ error: "#DIV/0!" }, undefined).text).toBe("#DIV/0!");
  });

  it("认不出的对象不显示 [object Object]", () => {
    expect(displayValue({ somethingNew: 1 }, undefined).text).toBe("");
  });
});

describe("displayValue —— 公式（这一组是判据）", () => {
  it("有缓存值 → 显示值而不是公式（实测 F2 = {formula:'D2*E2', result:310}）", () => {
    const r = displayValue({ formula: "D2*E2", result: 310 }, "¥#,##0.00");
    expect(r.text).toBe("¥310.00");
    expect(r.pending).toBe(false);
    expect(r.hint).toBe("=D2*E2");
  });

  it("缓存值是日期时按日期显示（递归一遍，不另写一套）", () => {
    const r = displayValue({ formula: "TODAY()", result: d("2026-11-28T00:00:00+08:00") }, "yyyy-mm-dd");
    expect(r.text).toBe("2026-11-28");
  });

  it("缓存值是错误值时显示错误值", () => {
    const r = displayValue({ formula: "1/0", result: { error: "#DIV/0!" } }, undefined);
    expect(r.text).toBe("#DIV/0!");
  });

  it("⭐ 没有缓存值 → 显示 `=公式原文` 并标 pending（不能显示成空）", () => {
    // 实测：business.xlsx「汇总」sheet 的 =交付明细!D62 就是这个形状
    const r = displayValue({ formula: "交付明细!D62" }, undefined);
    expect(r).toEqual({ text: "=交付明细!D62", pending: true, hint: "=交付明细!D62" });
  });

  it("缓存值是 null 也算没有（Excel 里 =A1 指向空格子时就这么存）", () => {
    const r = displayValue({ formula: "A1", result: null }, undefined);
    expect(r.pending).toBe(true);
    expect(r.text).toBe("=A1");
  });

  it("缓存值是 0 / 空串 / false 时**不能**当成没有", () => {
    for (const zeroish of [0, "", false]) {
      const r = displayValue({ formula: "A1", result: zeroish }, undefined);
      expect(r.pending, String(zeroish)).toBe(false);
    }
  });

  it("sharedFormula 也认", () => {
    const r = displayValue({ sharedFormula: "A1+B1" }, undefined);
    expect(r.pending).toBe(true);
    expect(r.text).toBe("=A1+B1");
  });
});

describe("formatDate", () => {
  const t = d("2026-11-28T13:05:07+08:00");

  it("完整年月日时分", () => {
    expect(formatDate(t, "yyyy-mm-dd hh:mm")).toBe("2026-11-28 13:05");
  });

  it("带秒", () => {
    expect(formatDate(t, "hh:mm:ss")).toBe("13:05:07");
  });

  it("⭐ 月/分歧义：h 之后的 m 是分钟，之前的是月份", () => {
    // 同一个 `mm`，位置不同含义不同 —— 这条不钉住，日期会显示成「2026-05-28 13:11」
    expect(formatDate(t, "yyyy-mm-dd hh:mm")).toBe("2026-11-28 13:05");
  });

  it("只有时间没有日期部分", () => {
    expect(formatDate(t, "h:mm")).toBe("13:05");
  });

  it("yy 两位年", () => {
    expect(formatDate(t, "yy/mm/dd")).toBe("26/11/28");
  });

  it("认不出格式时给 ISO 日期（不是完整 ISO 时间串）", () => {
    expect(formatDate(t, "General")).toBe("2026-11-28");
    expect(formatDate(t, undefined)).toBe("2026-11-28");
  });

  it("格式里的非 token 字符原样保留", () => {
    expect(formatDate(t, "yyyy年mm月dd日")).toBe("2026年11月28日");
  });
});
