/**
 * 快速验证用的**夹具**本身的判据。
 *
 * ## 为什么夹具也需要测试
 *
 * 夹具不是产品代码，但它决定了「快通道里第一眼看到什么」。夹具写错了，
 * 产品评审看到的就不是产品的样子 —— 而且**不会有任何红**。
 *
 * 这里钉的是两件互相拉扯的事：
 *
 * 1. 绝大多数过去的点必须是 `fired: true` —— 否则一打开满屏红圈，
 *    会被当成「这功能坏了」（生产里过去点绝大多数是响过的）
 * 2. **但必须留至少一条** `fired: false` 的过去点 —— 否则「错过」这个
 *    分支在界面上永远没人看见过，写错了也没人知道
 */
import { describe, expect, it } from "vitest";

import { resetScheduleMock, scheduleMockHandlers } from "./mock";
import type { ScheduleBoard } from "./model";

function boardNow(): ScheduleBoard {
  resetScheduleMock();
  return scheduleMockHandlers.scheduleBoard({ range: "today" });
}

const now = () => Math.floor(Date.now() / 1000);

describe("夹具里的 fired", () => {
  it("过去的点绝大多数是「响过」，不是满屏错过", () => {
    const b = boardNow();
    const past = b.days.flatMap((d) => d.points).filter((p) => p.at < now());

    expect(past.length, "今天 00:00 起应该有已过去的点（否则这条测试在空转）").toBeGreaterThan(3);

    const missed = past.filter((p) => !p.fired);
    // ⚠️ 判据写成「少数」而不是「恰好 1 个」：过的那条（晨间巡检 09:00）
    //    每天只有 1 个点，但换台机器/换个时段跑，它可能还没到今天那个点 ——
    //    用「比例」比用「精确个数」稳，而且它守的是同一件事。
    expect(
      missed.length,
      `过去的点里 ${missed.length} 个没响过 / 共 ${past.length} 个 —— 满屏红圈会被当成坏了`,
    ).toBeLessThanOrEqual(1);
  });

  it("⭐ 必须留一条「到了但没响」的，否则那个分支没人看得见", () => {
    // 这条要「今天 09:00 已经过了」才成立。没到 09:00 的话今天那个点还在未来，
    // 它本来就不该被标成错过 —— 那就**明说没验到**，不假装绿。
    const b = boardNow();
    const past = b.days.flatMap((d) => d.points).filter((p) => p.at < now());
    if (past.length === 0) {
      // 凌晨跑的：今天还没有任何过去的点。用「近一周」范围就能验到。
      const week = scheduleMockHandlers.scheduleBoard({ range: "lastWeek" });
      const weekPast = week.days.flatMap((d) => d.points).filter((p) => p.at < now());
      expect(
        weekPast.some((p) => !p.fired),
        "近一周里也没有一条「错过」—— 「错过」分支在快通道里永远看不见",
      ).toBe(true);
      return;
    }
    expect(
      past.some((p) => !p.fired),
      "今天已过去的点里一条「错过」都没有 —— 「错过」分支在快通道里永远看不见",
    ).toBe(true);
  });

  it("未来的点一律不算响过", () => {
    const b = boardNow();
    const future = b.days.flatMap((d) => d.points).filter((p) => p.at > now());
    expect(future.length, "今天之后应该还有未来的点（否则空转）").toBeGreaterThan(0);
    for (const p of future) {
      expect(p.fired, `未来的点（${p.at}）被标成响过了 —— 界面会画成实心`).toBe(false);
    }
  });
});
