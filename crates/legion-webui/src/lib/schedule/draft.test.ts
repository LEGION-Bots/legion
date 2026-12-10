/**
 * `draftToPayload` 判据 —— 表单草稿到 `AlarmInputPayload` 的纯转换。
 *
 * ## 为什么单独测
 *
 * 这段转换错了界面看不出来（表单填得对、创建出来却是错的时刻/窗口），
 * 而且 `Date` 的坑一堆：月份 0 基、本地时区、终日要 23:59:59。埋在组件里
 * 只能靠真机点出来 —— 这台机器点不动 WKWebView。所以抽纯函数、可单测。
 *
 * ## 判据要挡的
 *
 * - once 日期+时间 → 本地墙上时刻的 epoch 秒
 * - daily / weekly 的 at 是墙钟 {hour, minute}，不是 epoch
 * - weekly days 原样传
 * - every everySecs 原样传；anchor 留空 → 不传（后端 = 创建时刻）
 * - 活性窗口按天：起日 00:00:00、终日 23:59:59（本地时区）→ epoch 秒
 * - 窗口留空 → windowStart/windowEnd 都不传
 * - name/prompt 有前后空格要 trim
 */
import { describe, expect, it } from "vitest";
import { draftToPayload, type AlarmDraft } from "./model";

/** 本地墙上时间 → epoch 秒（判据自己算期望值，不复用被测函数的实现）。 */
function epoch(y: number, m: number, d: number, h = 0, mi = 0, s = 0): number {
  return Math.floor(new Date(y, m - 1, d, h, mi, s).getTime() / 1000);
}

function baseDraft(): AlarmDraft {
  return {
    agentId: "t3",
    name: "  晨间巡检  ",
    prompt: "  读三封邮件  ",
    enabled: true,
    kind: "once",
    onceDate: "2026-12-15",
    onceTime: "10:06",
    dailyTime: "09:00",
    weeklyDays: ["mon", "tue", "wed", "thu", "fri"],
    weeklyTime: "09:00",
    everySecs: 3600,
    everyUnit: 60,
    everyAnchorDate: "",
    everyAnchorTime: "00:00",
    windowStartDay: "",
    windowEndDay: "",
  };
}

describe("draftToPayload —— 表单草稿转写入契约", () => {
  it("name / prompt trim，agentId / enabled 原样传", () => {
    const p = draftToPayload(baseDraft());
    expect(p.agentId).toBe("t3");
    expect(p.name).toBe("晨间巡检");
    expect(p.prompt).toBe("读三封邮件");
    expect(p.enabled).toBe(true);
  });

  it("⭐ once：本地日期+时间 → epoch 秒（不是墙钟对象）", () => {
    const p = draftToPayload(baseDraft());
    expect(p.trigger).toEqual({ kind: "once", at: epoch(2026, 12, 15, 10, 6) });
  });

  it("daily：at 是 {hour, minute} 墙钟，不是 epoch", () => {
    const p = draftToPayload({ ...baseDraft(), kind: "daily" });
    expect(p.trigger).toEqual({ kind: "daily", at: { hour: 9, minute: 0 } });
  });

  it("weekly：days 原样 + at 墙钟", () => {
    const p = draftToPayload({
      ...baseDraft(),
      kind: "weekly",
      weeklyDays: ["sat", "sun"],
      weeklyTime: "20:30",
    });
    expect(p.trigger).toEqual({
      kind: "weekly",
      days: ["sat", "sun"],
      at: { hour: 20, minute: 30 },
    });
  });

  it("every：everySecs 原样；anchor 留空 → 用 nowSecs（=从现在起），契约 anchor 必填", () => {
    const p = draftToPayload({ ...baseDraft(), kind: "every" }, 1800000000);
    // ⚠️ Trigger::Every.anchor 在 Rust 是必填 i64，没有「缺省」通道；
    //    window_start 才有 None=创建时刻。所以「从现在起」必须前端填 now。
    expect(p.trigger).toEqual({ kind: "every", everySecs: 3600, anchor: 1800000000 });
  });

  it("every：anchor 填了 → 本地日期+时间 → epoch", () => {
    const p = draftToPayload({
      ...baseDraft(),
      kind: "every",
      everyAnchorDate: "2026-12-20",
      everyAnchorTime: "08:30",
    });
    expect(p.trigger).toEqual({ kind: "every", everySecs: 3600, anchor: epoch(2026, 12, 20, 8, 30) });
  });

  it("⭐ 活性窗口按天：起日 00:00:00、终日 23:59:59（本地）", () => {
    const p = draftToPayload({
      ...baseDraft(),
      windowStartDay: "2026-12-10",
      windowEndDay: "2026-12-31",
    });
    expect(p.windowStart).toBe(epoch(2026, 12, 10, 0, 0, 0));
    expect(p.windowEnd).toBe(epoch(2026, 12, 31, 23, 59, 59));
  });

  it("窗口留空 → windowStart / windowEnd 都不传（后端=创建时刻起、永不结束）", () => {
    const p = draftToPayload(baseDraft());
    expect("windowStart" in p).toBe(false);
    expect("windowEnd" in p).toBe(false);
  });

  it("只填起日没填终日 → windowEnd = null（永不结束）", () => {
    const p = draftToPayload({ ...baseDraft(), windowStartDay: "2026-12-10" });
    expect(p.windowStart).toBe(epoch(2026, 12, 10));
    expect(p.windowEnd).toBe(null);
  });
});
