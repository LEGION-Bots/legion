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

import { mockAgents } from "$lib/ipc/mock-adapter";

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

/**
 * ⭐ **夹具的泳道 ↔ 快通道 roster** —— 守的是「功能做了但验不出来」。
 *
 * ## 为什么单独立一组
 *
 * 面板分组表头走 `getManagers().agents.list()` 拿 `nickname || id`
 * （`lib/schedule/agent-names.svelte.ts`）。夹具里的 `agentId` 在 roster 里找不到
 * ⇒ 表头回落成 id ⇒ **昵称永远显示不出来**。
 *
 * ⚠️ 这种时候**什么都不会红**：类型对、渲得出来、纯函数测试全绿，
 * 只有 `npm run dev` 打开一看 —— 跟改之前一模一样。
 *
 * 原来这里写的是 `t1` / `t2`（**真磁盘**上的 id，听着很合理），探针打出来
 * 表头一直是 `t1`/`t2`（t3 2026-12-08 起 CDP 才抓到）。
 *
 * 同一个病之前踩过一次：宽表夹具只要 436px、容器装得下 ⇒ 溢出判据有盲区。
 * ⇒ 判据：**标本要比病例更狠，不能更温和。**
 */
describe("夹具的泳道 ↔ 快通道 roster", () => {
  /**
   * 故意**不在** roster 里的 id —— 用来演「agent 已被删、闹钟还指着它」。
   *
   * ⚠️ 名单里的 id 真出现在 roster 里时，这条会红：那说明回落分支
   *    不再被演到了（夹具悄悄变成了「全都找得到」）。
   */
  const ABSENT_ON_PURPOSE = ["yue"];

  function fixtureAgentIds(): string[] {
    resetScheduleMock();
    const { alarms } = scheduleMockHandlers.listScheduleAlarms({});
    return alarms.map((a) => a.agentId);
  }

  it("夹具的每条 agentId 都在快通道 roster 里（或刻意不在）", () => {
    const roster = new Set(mockAgents.map((a) => a.id));
    const ids = fixtureAgentIds();
    expect(ids.length, "夹具一条闹钟都没有 —— 这条测试在空转").toBeGreaterThan(0);

    for (const id of new Set(ids)) {
      const known = roster.has(id) || ABSENT_ON_PURPOSE.includes(id);
      expect(
        known,
        `夹具闹钟挂在「${id}」上，但它既不在快通道 roster（${[...roster].join("/")}）里、` +
          "也不在 ABSENT_ON_PURPOSE 里 —— 表头会回落成 id，昵称功能在 dev 下等于不存在",
      ).toBe(true);
    }
  });

  it("至少有一条泳道**真能验到昵称**（roster 里的 name ≠ id）", () => {
    const nameOf = new Map(mockAgents.map((a) => [a.id, a.name]));
    const ids = new Set(fixtureAgentIds());
    const withNickname = [...ids].filter((id) => {
      const n = nameOf.get(id);
      return n !== undefined && n !== id;
    });

    expect(
      withNickname,
      "没有任何一条泳道能让表头显示出跟 id 不同的名字 —— " +
        "「显示昵称」这个功能在快通道里永远不会被看见（这条测试也会无意义地绿）",
    ).not.toHaveLength(0);
  });

  it("刻意缺席的 id 真的不在 roster 里（回落分支才被演到）", () => {
    const roster = new Set(mockAgents.map((a) => a.id));
    for (const id of ABSENT_ON_PURPOSE) {
      expect(
        roster.has(id),
        `ABSENT_ON_PURPOSE 里的「${id}」其实在 roster 里 —— ` +
          "「映射不到就显示 id」这条分支不再被快通道演到，把它从名单里删掉",
      ).toBe(false);
      expect(
        fixtureAgentIds().includes(id),
        `「${id}」在 ABSENT_ON_PURPOSE 里，但夹具里没有一条闹钟挂在它上面 —— 名单过期了`,
      ).toBe(true);
    }
  });
});
