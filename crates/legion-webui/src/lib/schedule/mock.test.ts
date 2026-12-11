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
import { describe, expect, it, vi } from "vitest";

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
    // ⚠️ 这条天然依赖「今天 09:00 已过」：唯一「错过」的点是晨间巡检今天 09:00，
    //    夹具的 windowStart=today 把它之前几天的同类点全过滤掉，换 lastWeek/nextMonth
    //    取样范围都救不了（实测 lastWeek 过去点里同样没有错过）。跑测时刻在 00:00–09:00
    //    之间就把这个点留在未来 ⇒ 白天绿、早上挂（2026-12-11 07:57 CI 实测挂在这里）。
    //    ⇒ 钉住时钟到当天中午，让「09:00 已过」恒成立，不依赖真机跑测时刻。
    //    判据不变：删掉夹具里的 missedDemo.add 仍会精确红。try/finally 恢复真时钟，
    //    不污染同文件其他测试。
    vi.useFakeTimers();
    try {
      vi.setSystemTime(new Date(2026, 11, 11, 12, 0, 0));
      const b = boardNow();
      const past = b.days.flatMap((d) => d.points).filter((p) => p.at < now());

      expect(past.length, "今天 00:00 起应该有已过去的点（否则这条测试在空转）").toBeGreaterThan(0);
      expect(
        past.some((p) => !p.fired),
        "今天已过去的点里一条「错过」都没有 —— 「错过」分支在快通道里永远看不见",
      ).toBe(true);
    } finally {
      vi.useRealTimers();
    }
  });

  it("未来的点一律不算响过", () => {
    // ⚠️ 用 nextMonth 而不是 today：夹具的点是每天固定时刻（如晨间巡检 09:00），
    //    晚上跑时「今天」的点已全部过去，today range 里 `p.at > now()` 恒为空 ——
    //    白天绿、晚上挂的时间过敏测试。nextMonth 盖今天起 31 天，任何时刻都
    //    保证有未来点；验的仍是同一件事（未来点 fired=false），换个稳的取样范围。
    const b = scheduleMockHandlers.scheduleBoard({ range: "nextMonth" });
    const future = b.days.flatMap((d) => d.points).filter((p) => p.at > now());
    expect(future.length, "未来一个月里应该还有未来的点（否则空转）").toBeGreaterThan(0);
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

/**
 * 范围切片 —— 快通道里那三档按钮各自切出哪些天。
 *
 * ⚠️ 这一组守的是 2026-12-09 煊那条需求的**语义**：「近一周」改成「本周」，
 *    意思是**自然周**（周一到周日），不是「前 7 天到今天」。
 *    只改按钮文案、不改切片的话，界面上写着「本周」而画的是另外 8 天 ——
 *    而且**不会有任何红**：列数对、点的位置对，只是日子不对。
 */
describe("范围切片", () => {
  it("本周 = 7 格，首格周一、终点下周一、现在落在里面", () => {
    resetScheduleMock();
    const b = scheduleMockHandlers.scheduleBoard({ range: "thisWeek" });

    expect(b.days.length, "本周固定 7 格（周一到周日）").toBe(7);

    // ⚠️ `getDay()` 周日 = 0、周一 = 1 —— 判据按它的口径写，别自己换算
    const first = new Date(b.days[0].startAt * 1000);
    expect(first.getDay(), "首格必须是**周一**").toBe(1);
    const end = new Date(b.days[6].endAt * 1000);
    expect(end.getDay(), "窗口终点必须是**下周一** 00:00").toBe(1);

    // 现在必须在窗口里，否则面板不画红线（`nowPosition` 返回 null），用户看不到自己在哪
    const n = now();
    expect(b.days[0].startAt).toBeLessThanOrEqual(n);
    expect(b.days[6].endAt).toBeGreaterThan(n);
  });

  it("格子首尾相接 —— 差一秒就会有点掉进缝里消失", () => {
    resetScheduleMock();
    const b = scheduleMockHandlers.scheduleBoard({ range: "thisWeek" });
    for (let i = 1; i < b.days.length; i += 1) {
      expect(b.days[i].startAt, `第 ${i} 格没接上第 ${i - 1} 格`).toBe(b.days[i - 1].endAt);
    }
  });

  it("本周 ≠ 近一周（只在周一一整天重合）", () => {
    resetScheduleMock();
    const thisWeek = scheduleMockHandlers.scheduleBoard({ range: "thisWeek" });
    const lastWeek = scheduleMockHandlers.scheduleBoard({ range: "lastWeek" });

    expect(thisWeek.days.length).toBe(7);
    expect(lastWeek.days.length, "近一周 = 前 7 天 + 今天，8 格").toBe(8);

    if (new Date().getDay() !== 1) {
      expect(
        thisWeek.days[0].startAt,
        "今天不是周一，两个窗口的起点就不该一样 —— 一样说明「本周」没真的按自然周切",
      ).not.toBe(lastWeek.days[0].startAt);
    }
  });
});

/*
 * ⚠️ 快通道（`npm run dev`）能不能**造出**截断这个形状 —— 2026-12-09 阿平补。
 *
 * 背景：t3 核出「mock 里 `count === points.length`，截断分支快通道一次没跑」，
 * 而那句「点只显示了一部分」正是长在这个形状上的，已经撒谎过两次。
 * 假数据不产生这个形状 ⇒ 人眼在快通道 / 真机里**永远看不见**它是真是假。
 *
 * 所以 mock 加上了跟 Rust 同一个上限（`MAX_POINTS_PER_DAY = 200`），这里钉住它。
 */
describe("⚠️ 截断形状：快通道也能造出「counts ≠ points」", () => {
  it("整格 > 200 点 ⇒ truncated、points 砍到 200、counts 仍是真实次数", () => {
    resetScheduleMock();
    // ⚠️ 锚点取**今天 00:00**、周期 60 秒 ⇒ 一整天 1440 次，跟跑测试的时刻无关
    //    （用「现在」当起点的话，上午跑只有 ~700 次、傍晚跑更少，判据会随时段漂）。
    const mid = new Date();
    mid.setHours(0, 0, 0, 0);
    const day0 = Math.floor(mid.getTime() / 1000);
    const created = scheduleMockHandlers.createScheduleAlarm({
      input: {
        agentId: "adai",
        name: "每分钟（截断演示）",
        prompt: "只为了在快通道里造出「真 1440 次 / 只画 200 点」这个形状。",
        trigger: { kind: "every", everySecs: 60, anchor: day0 },
        windowStart: day0,
        enabled: true,
      },
    });
    const d = scheduleMockHandlers.scheduleBoard({ range: "today" }).days[0];
    expect(d.truncated, "200+ 点的格子必须自报截断，否则界面不知道该降级").toBe(true);
    expect(d.points.length, "点被砍到上限").toBe(200);
    const real = d.counts[created.id] ?? 0;
    expect(real, "counts 必须是真实次数，不是画出来的点数").toBeGreaterThan(200);
    expect(real).toBeGreaterThan(d.points.filter((p) => p.alarmId === created.id).length);
  });

  it("普通夹具不截断 —— `truncated` 不是恒 true（否则上面那条在空转）", () => {
    resetScheduleMock();
    const b = scheduleMockHandlers.scheduleBoard({ range: "thisWeek" });
    expect(b.days.length).toBe(7);
    expect(b.days.every((d) => !d.truncated)).toBe(true);
  });
});
