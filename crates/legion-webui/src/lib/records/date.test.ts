import { describe, expect, it } from "vitest";

import {
  buildMonthGrid,
  dayBreakIndices,
  dayRangeUtc,
  fmtDay,
  fmtDuration,
  fmtStamp,
  groupByDay,
  localDayKey,
  localTime,
  SLOW_MS,
  tzOffsetMinutes,
} from "./date";

/**
 * ⚠️ 这个文件**断言东八区语义**。
 *
 * 时区钉在 `vite.config.ts` 的 `test.env.TZ = "Asia/Shanghai"` ——
 * ⚠️ **不能在测试里 `process.env.TZ = ...`**：Node 的时区在进程启动时就定了，
 * 运行时改无效（第一版这么写，`beforeAll` 直接 ReferenceError + 断言全错）。
 */
describe("date", () => {
  describe("本地区位换算", () => {
    it("UTC 20:00 在东八区是次日 04:00", () => {
      // ⭐ 这是最容易错的一条：slice(0,10) 会得到 10-27，但用户看到的是 10-28
      expect(localDayKey("2026-10-27T20:00:00Z")).toBe("2026-10-28");
    });

    it("UTC 02:14 在东八区还是同一天", () => {
      expect(localDayKey("2026-10-28T02:14:23.703Z")).toBe("2026-10-28");
    });

    it("本地时间", () => {
      expect(localTime("2026-10-28T02:14:23Z")).toBe("10:14:23");
    });

    it("时区偏移（东八区 = 480）", () => {
      expect(tzOffsetMinutes()).toBe(480);
    });

    it("解析不了就返回空串，不编一个今天", () => {
      // ⚠️ fallback 成今天会造出一条假记录
      expect(localDayKey("not-a-date")).toBe("");
      expect(localTime("not-a-date")).toBe("");
    });
  });

  describe("显示文案", () => {
    it("按传入的图案拼（⚠️ 图案来自 i18n，不写死在这）", () => {
      const zh = "{y}年{m}月{d}日";
      const en = "{m}/{d}/{y}";
      expect(fmtDay("2026-10-28", zh)).toBe("2026年10月28日");
      expect(fmtDay("2026-10-28", en)).toBe("10/28/2026");
    });

    it("短格式（不带年）", () => {
      expect(fmtDay("2026-10-28", "{m}月{d}日")).toBe("10月28日");
    });

    describe("fmtStamp（消息 footer 的「11月21日09:48」）", () => {
      const ZH = "{m}月{d}日{hh}:{mm}";

      it("扣掉 UTC 的 8 小时", () => {
        expect(fmtStamp("2026-11-21T01:48:00Z", ZH)).toBe("11月21日09:48");
      });

      it("UTC 20:00 在东八区是次日 04:00（跟 localDayKey 同一套语义）", () => {
        expect(fmtStamp("2026-11-20T20:00:00Z", ZH)).toBe("11月21日04:00");
      });

      it("时分补零、月日不补零", () => {
        // 12 月 5 日 01:05 —— 「12月5日01:05」而不是「12月05日1:5」
        expect(fmtStamp("2026-12-04T17:05:00Z", ZH)).toBe("12月5日01:05");
      });

      it("⚠️ 同一个图案里 `{m}` 和 `{mm}` 互不污染", () => {
        // 月 = 1、分 = 02：链式 replace 写错的话这里会出来「02月31日02:02」之类
        expect(fmtStamp("2026-12-31T18:02:00Z", ZH)).toBe("1月1日02:02");
      });

      it("图案由 i18n 给（英文同一套占位符）", () => {
        expect(fmtStamp("2026-11-21T01:48:00Z", "{m}/{d} {hh}:{mm}")).toBe("11/21 09:48");
      });

      it("要年也能给", () => {
        expect(fmtStamp("2025-11-21T01:48:00Z", "{y}年{m}月{d}日{hh}:{mm}")).toBe(
          "2025年11月21日09:48",
        );
      });

      it("解析不了返回空串 —— 不 fallback 成「现在」", () => {
        // ⚠️ fallback 成 now 会把一条老消息标成刚发的
        expect(fmtStamp("not-a-date", ZH)).toBe("");
        expect(fmtStamp("", ZH)).toBe("");
      });
    });

    it("认不出就原样返回，不编日期", () => {
      expect(fmtDay("garbage", "{y}-{m}-{d}")).toBe("garbage");
      expect(fmtDay("2026-xx-28", "{y}-{m}-{d}")).toBe("2026-xx-28");
    });

    it("耗时：undefined 是「—」不是「0ms」", () => {
      expect(fmtDuration(undefined)).toBe("—");
      expect(fmtDuration(null)).toBe("—");
      expect(fmtDuration(0)).toBe("0ms");
      expect(fmtDuration(12)).toBe("12ms");
      expect(fmtDuration(310400)).toBe("310.4s");
    });

    it("SLOW_MS 是 1000", () => {
      expect(SLOW_MS).toBe(1000);
    });
  });

  describe("日历网格", () => {
    it("2026 年 10 月 1 号是周四 ⇒ 前面补 3 个空格", () => {
      // 2026-10-01 是周四。周一为第一列 ⇒ 周一/周二/周三 三个空格
      const cells = buildMonthGrid(2026, 10, new Set(["2026-10-28"]));
      const leadingNulls = cells.findIndex((c) => c !== null);
      expect(leadingNulls).toBe(3);
      expect(cells.filter((c) => c !== null)).toHaveLength(31);
    });

    it("没有记录的日子 selectable=false", () => {
      const cells = buildMonthGrid(2026, 10, new Set(["2026-10-27", "2026-10-28"]));
      const day27 = cells.find((c) => c?.day === 27);
      const day26 = cells.find((c) => c?.day === 26);
      expect(day27?.selectable).toBe(true);
      expect(day26?.selectable).toBe(false);
    });

    it("月份是 1-based —— 10 就是十月", () => {
      const cells = buildMonthGrid(2026, 10, new Set());
      // 十月有 31 天；如果当成 0-based（十一月）会是 30 天
      expect(cells.filter((c) => c !== null)).toHaveLength(31);
      expect(cells.find((c) => c?.day === 1)?.key).toBe("2026-10-01");
    });

    it("2 月闰年 / 平年", () => {
      expect(buildMonthGrid(2024, 2, new Set()).filter((c) => c !== null)).toHaveLength(29);
      expect(buildMonthGrid(2026, 2, new Set()).filter((c) => c !== null)).toHaveLength(28);
    });

    it("周日排最后（不是排最前）", () => {
      // 2026-11-01 是周日 ⇒ 周一为第一列时，它前面要补 6 个空格
      const cells = buildMonthGrid(2026, 11, new Set());
      expect(cells.findIndex((c) => c !== null)).toBe(6);
    });
  });

  describe("按日分组", () => {
    it("保持原顺序，同一天合并", () => {
      const items = [
        { d: "2026-10-28", v: 1 },
        { d: "2026-10-28", v: 2 },
        { d: "2026-10-27", v: 3 },
      ];
      const groups = groupByDay(items, (x) => x.d);
      expect(groups).toHaveLength(2);
      expect(groups[0].day).toBe("2026-10-28");
      expect(groups[0].items.map((x) => x.v)).toEqual([1, 2]);
      expect(groups[1].day).toBe("2026-10-27");
    });

    it("⚠️ 不合并「不连续的同一天」（后端已排好序，别自作聪明）", () => {
      const items = [
        { d: "2026-10-28", v: 1 },
        { d: "2026-10-27", v: 2 },
        { d: "2026-10-28", v: 3 },
      ];
      const groups = groupByDay(items, (x) => x.d);
      // 三组 —— 全局 map 会合并成两组，但那会打乱时间倒序
      expect(groups).toHaveLength(3);
    });

    it("空数组 ⇒ 空结果", () => {
      expect(groupByDay([], () => "x")).toEqual([]);
    });
  });

  describe("一天的 UTC 区间", () => {
    it("本地 10-28 全天 = UTC 10-27T16:00 ~ 10-28T15:59:59.999", () => {
      const { from, to } = dayRangeUtc("2026-10-28");
      expect(from).toBe("2026-10-27T16:00:00.000Z");
      expect(to).toBe("2026-10-28T15:59:59.999Z");
    });

    it("⚠️ 上界要含毫秒 —— 不能用 23:59:59 截断", () => {
      const { to } = dayRangeUtc("2026-10-28");
      // "2026-10-28T23:59:59.500Z" 这条记录必须落在区间内
      expect(to > "2026-10-28T15:59:59.500Z").toBe(true);
    });

    it("跨月：10-31 的下一天是 11-01", () => {
      const { from, to } = dayRangeUtc("2026-10-31");
      expect(from).toBe("2026-10-30T16:00:00.000Z");
      expect(to).toBe("2026-10-31T15:59:59.999Z");
    });
  });

  describe("每日分割线位置（#674）", () => {
    /** 只关心 `at`，其余字段跟本函数无关 */
    const at = (iso: string) => ({ at: iso });

    it("换天才插 —— 同一天的多条只插第一条", () => {
      const b = dayBreakIndices([
        at("2026-11-18T02:00:00.000Z"), // 本地 11-18 10:00
        at("2026-11-18T09:00:00.000Z"), // 本地 11-18 17:00
        at("2026-11-18T16:00:00.000Z"), // 本地 11-19 00:00
      ]);
      expect([...b.keys()]).toEqual([0, 2]);
      expect(b.get(2)).toBe("2026-11-19");
    });

    it("⚠️ 没有 at 的跳过，且不把日期往前推", () => {
      const b = dayBreakIndices([
        at("2026-11-18T02:00:00.000Z"), // 本地 11-18
        {}, // 刚发出去，turnStart 还没到
        at("2026-11-18T03:00:00.000Z"), // 本地 11-18
      ]);
      // 中间那条不插；后面那条也没换天（prev 没被它推走）
      expect([...b.keys()]).toEqual([0]);
    });

    it("按**本地**换天，不是 UTC（UTC 16:00 = 东八区次日 00:00）", () => {
      const b = dayBreakIndices([
        at("2026-11-18T15:59:59.000Z"), // 本地 11-18 23:59:59
        at("2026-11-18T16:00:00.000Z"), // 本地 11-19 00:00:00
      ]);
      expect([...b.keys()]).toEqual([0, 1]);
    });

    it("空数组 ⇒ 空结果", () => {
      expect(dayBreakIndices([]).size).toBe(0);
    });
  });
});
