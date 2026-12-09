import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，仓库没装 `@types/node`）
// 跟 wire.test.ts:44 / geometry.test.ts:1 同一个形状，仓库 43 个 test 文件都这么写。
import { readFileSync } from "node:fs";
import type { AlarmPoint, ScheduleDay } from "./model";
import {
  DOT_GAP,
  DOT_MAX,
  TICK_MAX,
  cellShape,
  cellShapeOf,
  denseTipFrom,
  denseTipOf,
  isMissed,
  indexPoints,
  nowPosition,
  placePoints,
  rowHasPointsInRange,
  timeFraction,
  todayIndex,
} from "./layout";

/** 造一格：`[start, end)` 之间塞点。默认 24 小时 —— 夏令时那种 23/25 小时的由调用方覆盖 */
function day(startAt: number, points: AlarmPoint[] = [], endAt = startAt + 86400): ScheduleDay {
  const counts: Record<string, number> = {};
  for (const p of points) counts[p.alarmId] = (counts[p.alarmId] ?? 0) + 1;
  return { startAt, endAt, points, counts, truncated: false };
}

/** `fired` 缺省 true —— 「过去且响过」，最普通的情形；要造「错过」的传 false */
function pt(alarmId: string, at: number, enabled = true, fired = true): AlarmPoint {
  return { alarmId, agentId: "t2", at, enabled, fired };
}

const T0 = 1765000000; // 随便一个整点，绝对值不重要，只用来做相对比较

describe("⚠️ 真次数 ≠ 能画的点数（`counts` vs `points`）", () => {
  // 阿平 2026-12-08 定下的真形状：
  //   ScheduleDay = { startAt, endAt, points, counts: Record<alarmId, number>, truncated }
  // 整格点数超上限时 `points` 被截，`counts[id]` **仍是真实次数**。

  it("两者相等 ⇒ 按点数正常分档", () => {
    expect(cellShapeOf([], 0)).toBe("dots");
    expect(cellShapeOf([pt("a", T0 + 1)], 1)).toBe("dots");
    expect(cellShapeOf(Array.from({ length: 12 }, (_, i) => pt("a", T0 + i)), 12)).toBe("ticks");
    expect(cellShapeOf(Array.from({ length: 30 }, (_, i) => pt("a", T0 + i)), 30)).toBe("dense");
  });

  it("点被截 ⇒ dense，角标用 count（不是 points.length）", () => {
    // 真 200 次、只给了 3 个点。按 3 画成 dots ⇒ 用户看到「只响 3 次」，
    // 比一片空白更难发现 —— 空白至少不像正常。
    const few = [pt("a", T0 + 1), pt("a", T0 + 2), pt("a", T0 + 3)];
    expect(cellShapeOf(few, 200)).toBe("dense");
    expect(cellShapeOf([], 96)).toBe("dense");
  });

  it("⚠️ 小次数也要咬住 —— count 小的时候 `cellShape(count)` 恰好也是 dots", () => {
    // 这条是补盲区补出来的：上面那两条用例里 count 很大（200 / 96），
    // `cellShape(count)` 本来就是 dense ⇒ **把「对不上就降级」删掉它们照样绿**。
    // 用小数字才分得开「按 count 分档」和「点不全就别画」：
    //   points 1 个、真 3 次 ⇒ 无 guard 时画 1 个点（谎报「只响 1 次」）
    expect(cellShapeOf([pt("a", T0 + 1)], 3)).toBe("dense");
    expect(cellShapeOf([pt("a", T0 + 1)], 5)).toBe("dense");
    // 12 个点、真 13 次 ⇒ 无 guard 时画 12 条刻度（少一条）
    const twelve = Array.from({ length: 12 }, (_, i) => pt("a", T0 + i));
    expect(cellShapeOf(twelve, 13)).toBe("dense");
    // 反过来多给了也不许（数据坏了也别替它圆）
    expect(cellShapeOf([pt("a", T0 + 1), pt("a", T0 + 2)], 1)).toBe("dense");
  });

  it("这条这天不响（count = 0）⇒ 照常画空，不给角标", () => {
    expect(cellShapeOf([], 0)).toBe("dots");
  });

  it("⭐ 整格被截到 200（后端 MAX_POINTS_PER_DAY）、真实 500 次 ⇒ 仍是 dense", () => {
    // 后端 `schedule.rs:917`：`if points.len() > MAX_POINTS_PER_DAY { truncate(200) }`，
    // 而 `counts` 在截断**之前**就算好了 ⇒ 500 次只给 200 个点。
    const capped = Array.from({ length: 200 }, (_, i) => pt("a", T0 + i * 300));
    expect(cellShapeOf(capped, 500)).toBe("dense");
    // 把阈值放大到一万也救不了 —— 「画不全」和「挤不下」是两件事：
    // 前者是数据事实（点了多少），后者是版面事实（画不画得开），不能用同一个开关关掉。
    expect(cellShapeOf(capped, 500, 10_000)).toBe("dense");
  });

  it("画得全但挤不下 ⇒ 按 `denseMax` 降级（阈值跟这一天有多宽走）", () => {
    const twelve = Array.from({ length: 12 }, (_, i) => pt("a", T0 + i));
    // 今日视图一整屏（面板传 24）⇒ 12 个点画得开，逐点画
    expect(cellShapeOf(twelve, 12, 24)).toBe("ticks");
    // 未来一月一天 64px（面板传 4）⇒ 12 个点糊成一坨
    expect(cellShapeOf(twelve, 12, 4)).toBe("dense");
  });

  it("⚠️ `ScheduleTrack` 必须真的调它、数字取 `counts`、四个实参一个都不许换", () => {
    // 2026-12-09 阿平核出来的：上一版这 8 条全绿，但组件里自己手写了
    // `bucket.length > denseMax`，`cellShapeOf` 生产零调用 ⇒ 绿不构成证据。
    // 这个仓库没有 jsdom，渲染断言起不来；能钉住「接线还在」的只有源码文本断言
    // （跟 `wire.test.ts` 守 #1424 接线是同一个手法）。
    const src = readFileSync(new URL("./ScheduleTrack.svelte", import.meta.url), "utf8");
    // ① 真的调了
    expect(src).toMatch(/cellShapeOf\(bucket,\s*dayCount,\s*denseMax\)/);
    // ② 数字用 dayCount（来自 days[i].counts），不是 bucket.length
    expect(src).toMatch(/schedule\.dense\(dayCount\)/);
    expect(src).not.toMatch(/schedule\.dense\(bucket\.length\)/);
    // ③ dayCount 的来源必须是 counts 兜底，而不是恒等于 bucket.length
    expect(src).toMatch(/counts\?\.\[alarm\.id\]\s*\?\?\s*bucket\.length/);
    // ④ 降级块的 tooltip 传的是 dayCount，不是 bucket.length
    //    2026-12-09 阿平指出这条没有判据守着：把调用改回 `denseTip(bucket, bucket.length)`，
    //    8 files / 77 passed 全绿 ⇒ 这个谎将来谁碰一下就会静默复活。
    //    跟 ①②③ 是同一件事：文案说得比数据狠，而判据没量到文案。
    expect(src).toMatch(/denseTip\(bucket,\s*dayCount\)/);
    expect(src).not.toMatch(/denseTip\(bucket,\s*bucket\.length\)/);
    // ⑤ 但 ④ 只咬了「传参」，咬不住「函数体」—— 阿平 2026-12-09 又核出两种 body 绕法
    //    （恒说截断 / `<` 改成 `<=`）同样 77 passed 全绿。所以逻辑搬进了 `layout.denseTipOf`
    //    （下面有 3 条真行为判据），这里守它**真的被调**，不许在组件里手写一份。
    //
    //    ⚠️ 只切 `denseTip` 这一段来量：整文件 `not.toMatch` 会连注释一起拦
    //    （我自己撞过：227 行那句注释里就写着 `bucket.length < count`）。
    const from = src.indexOf("function denseTip");
    expect(from).toBeGreaterThan(-1);
    const body = src.slice(from, src.indexOf("\n  }", from));
    // ⑤ 2026-12-09 阿平第三次核：上一版止于 `count,`，**后两个实参一个字符都没量** ——
    //    把文案换成 `state.missed`（类型合法）或 `""`，80 passed 全绿，浮层上就写成
    //    「错过了 · 09:00 – 10:00」。四个实参必须逐个钉住，少一个就是一个静默缺口。
    //
    //    ⚠️ 这条是**文本断言**，边界说清楚：它挡得住有人换实参，挡不住有人连断言一起改。
    //    真行为判据是上面 `denseTipOf` 那 3 条 —— 而这个仓库没有 jsdom（组件渲染起不来），
    //    「组件传的是哪句 i18n」这一层在当前设施下没有行为判据，只能靠文本 + review。
    expect(body).toMatch(/return denseTipFrom\(bucket,\s*count,\s*t\(\),\s*stamp\)/);
    expect(body).not.toMatch(/bucket\.length\s*<\s*count/);
  });
});

describe("denseTipOf —— 降级块那句 tooltip（**真跑**，不是钉文本）", () => {
  /*
   * 2026-12-09 阿平又核出一个缺口：上面 ④ 只钉得住「调用点传了什么」，
   * 钉不住「函数体里那句截断语该不该说」。他两种 body 绕法实测都是 77 passed：
   *
   *   B1  函数体退回旧版（恒说「只显示了一部分」）—— **我修掉的那个谎原样复活**
   *   B2  `points.length < count` 写成 `<= count`（相等时也说被截）
   *
   * 所以逻辑搬进了 `layout.ts`（纯函数，文案与格式化器都由调用方给），
   * 这三条才能拿真输入跑一遍。B1 / B2 都会红在下面第二、三条上。
   */
  const three = [pt("a", T0 + 1), pt("a", T0 + 2), pt("a", T0 + 3)];
  const fmt = (at: number) => `T${at - T0}`; // 绝对时间不重要，只求能看出首尾
  const L = "点只显示了一部分";

  it("没点 ⇒ 空串（调用方 `{#if}` 不渲染浮层，不会出空白黑框）", () => {
    expect(denseTipOf([], 0, L, fmt)).toBe("");
  });

  it("⚠️ 点是全的（length === count）⇒ **不带**截断语（B2：`<` 写成 `<=` 就红在这条）", () => {
    const out = denseTipOf(three, 3, L, fmt);
    expect(out).toBe("T1 – T3");
    expect(out).not.toContain(L);
  });

  it("⚠️ 被截过（length < count）⇒ **带**截断语（B1：恒说 / 恒不说 都红在这条）", () => {
    const out = denseTipOf(three, 500, L, fmt);
    expect(out).toContain(L);
    expect(out).toContain("T1 – T3");
  });
});

describe("⭐ 过去的点不许被丢掉（`once` 在过去格里也必须画）", () => {
  /*
   * 阿平 2026-12-08 拍的板：「once 在过去格子里要画，而且分响过 / 错过」。
   *
   * 这里要钉死的是**界面层不按时间过滤**这件事 —— 形状层只管「有几个」，
   * 「响没响」是 `isMissed` 的事。两者混在一起就会出现
   * 「过去的点被悄悄丢掉，看起来跟那天没安排一样」（UI 说谎）。
   */
  it("`indexPoints` 一视同仁：过去 / 现在的点都进索引", () => {
    const past = pt("a", T0 + 3600);
    const future = pt("a", T0 + 20 * 3600);
    const d = day(T0, [past, future]);
    const idx = indexPoints([d]);
    expect(idx.get("a")?.[0]?.length, "过去的点被丢了").toBe(2);
  });

  it("`placePoints` 不筛时间 —— 过去和未来的点都拿到位置", () => {
    const d = day(T0, [pt("a", T0 + 3600), pt("a", T0 + 20 * 3600)]);
    expect(placePoints(d.points, d, DOT_GAP).length).toBe(2);
  });
});

describe("⭐ `fired` —— 「到了但没响」必须能看见", () => {
  const NOW = T0 + 12 * 3600; // 中午

  it("过去的点：响过 ⇒ 不是 missed", () => {
    expect(isMissed(pt("a", T0 + 3600, true, true), NOW)).toBe(false);
  });

  it("过去的点：没响 ⇒ missed", () => {
    expect(isMissed(pt("a", T0 + 3600, true, false), NOW)).toBe(true);
  });

  it("**未来**的点 fired=false 是正常的，不算 missed", () => {
    // 这条最容易写错：`!fired` 单独用 ⇒ 所有未来的点都会被标成「错过」。
    expect(isMissed(pt("a", T0 + 20 * 3600, true, false), NOW)).toBe(false);
  });

  it("边界：正好等于 now **不算**错过，过去一秒才算（`<` 不是 `<=`）", () => {
    // 阿平 2026-12-08 指出的：`<=` 会让「正好落在现在」的点判成错过 ——
    // 那一刻调度器可能正在处理它，判「没响」是假阳性。
    expect(isMissed(pt("a", NOW, true, false), NOW), "正好现在不该判错过").toBe(false);
    expect(isMissed(pt("a", NOW - 1, true, false), NOW), "过去一秒才是错过").toBe(true);
    expect(isMissed(pt("a", NOW + 1, true, false), NOW)).toBe(false);
  });

  it("跟 enabled 无关 —— 禁用闹钟里过去的点没响，也是 missed", () => {
    expect(isMissed(pt("a", T0 + 3600, false, false), NOW)).toBe(true);
  });

  it("⚠️ `fired` **缺失** ≠ `fired: false`（少了字段不等于「没响」）", () => {
    // 三态：true（响了）/ false（确定没响）/ 缺失（**不知道**）。
    // 把缺失当成 false ⇒ 界面上凭空多出一片「错过」的红圈 —— 而那不是事实。
    // 这条压着 `isMissed` 里的 `=== false` 不许退回 `!p.fired`。
    const noField = { alarmId: "a", agentId: "t2", at: T0 + 3600, enabled: true } as unknown as AlarmPoint;
    expect("fired" in noField).toBe(false);
    expect(isMissed(noField, NOW)).toBe(false);

    // 对照：同样位置，明确 `false` 才算错过
    expect(isMissed(pt("a", T0 + 3600, true, false), NOW)).toBe(true);
  });
});

describe("cellShape —— 三档画法的阈值", () => {
  it("≤4 是真点（边界两侧都咬住）", () => {
    expect(cellShape(0)).toBe("dots");
    expect(cellShape(1)).toBe("dots");
    expect(cellShape(DOT_MAX)).toBe("dots");
    expect(cellShape(DOT_MAX + 1)).toBe("ticks");
  });

  it("5–24 是刻度条", () => {
    expect(cellShape(TICK_MAX)).toBe("ticks");
    expect(cellShape(TICK_MAX + 1)).toBe("dense");
  });

  it("96 个（每 15 分钟）落到 dense —— 这是那条真实的高频闹钟", () => {
    expect(cellShape(96)).toBe("dense");
  });
});

describe("timeFraction —— 格内纵向比例", () => {
  it("格顶 0、正午一半、格底之前接近 1", () => {
    const d = day(T0);
    expect(timeFraction(T0, d)).toBe(0);
    expect(timeFraction(T0 + 43200, d)).toBeCloseTo(0.5, 6);
  });

  it("⚠️ 分母是 endAt-startAt：23 小时的那天，同样的钟点不会跟 24 小时那天算成一样", () => {
    const short = day(T0, [], T0 + 23 * 3600); // 夏令时「拨快」那天
    expect(timeFraction(T0 + 23 * 3600 - 1, short)).toBeCloseTo(1, 3);
    // 06:00 在 23 小时的那天是 6/23，在 24 小时那天是 6/24
    expect(timeFraction(T0 + 6 * 3600, short)).not.toBeCloseTo(0.25, 3);
    expect(timeFraction(T0 + 6 * 3600, short)).toBeCloseTo(6 / 23, 6);
  });

  it("点跑到格外面（后端给错边界）夹到 0/1，不给 NaN、不抛", () => {
    const d = day(T0);
    expect(timeFraction(T0 - 10, d)).toBe(0);
    expect(timeFraction(T0 + 86400 + 10, d)).toBe(1);
  });

  it("坏数据（end ≤ start）退化成 0，不是 NaN", () => {
    const bad: ScheduleDay = { startAt: T0, endAt: T0, points: [], counts: {}, truncated: false };
    const f = timeFraction(T0 + 1, bad);
    expect(Number.isNaN(f)).toBe(false);
    expect(f).toBe(0);
  });
});

describe("todayIndex / nowPosition —— 「今天」是哪一格", () => {
  const days = [day(T0), day(T0 + 86400), day(T0 + 2 * 86400)];

  it("落在第 2 格（边界含头不含尾）", () => {
    expect(todayIndex(days, T0 + 86400)).toBe(1);
    expect(todayIndex(days, T0 + 2 * 86400 - 1)).toBe(1);
    // 正好是下一格的 startAt ⇒ 属于下一格
    expect(todayIndex(days, T0 + 2 * 86400)).toBe(2);
  });

  it("不在任何一格 ⇒ -1，红线位置是 null（不退化到第一格）", () => {
    expect(todayIndex(days, T0 - 1)).toBe(-1);
    expect(nowPosition(days, T0 - 1)).toBeNull();
  });

  it("红线位置是「第 i 格 + 格内比例」", () => {
    expect(nowPosition(days, T0 + 43200)).toBeCloseTo(0.5, 6);
    expect(nowPosition(days, T0 + 86400 + 43200)).toBeCloseTo(1.5, 6);
  });
});

describe("placePoints —— 一格里的点竖排", () => {
  const d = day(T0);

  it("按时刻升序，index 指回原数组（顺序乱了也能对上）", () => {
    const pts = [pt("a", T0 + 80000), pt("a", T0 + 1000), pt("a", T0 + 40000)];
    const placed = placePoints(pts, d, 0);
    expect(placed.map((p) => p.index)).toEqual([1, 2, 0]);
    expect(placed.map((p) => p.fraction)).toEqual([
      pts[1].at - T0,
      pts[2].at - T0,
      pts[0].at - T0,
    ].map((s) => s / 86400));
  });

  it("凑在同一秒的两个点会挤开 —— 不叠成一个（用户会以为只有一个）", () => {
    const pts = [pt("a", T0 + 3600), pt("a", T0 + 3600)];
    const placed = placePoints(pts, d, 0.1);
    expect(placed).toHaveLength(2);
    expect(placed[1].fraction - placed[0].fraction).toBeGreaterThanOrEqual(0.1 - 1e-9);
  });

  it("间隔被挤满时尾巴回推，顺序不变、不越界", () => {
    const pts = [pt("a", T0 + 86000), pt("a", T0 + 86100), pt("a", T0 + 86200)];
    const placed = placePoints(pts, d, 0.1);
    const fs = placed.map((p) => p.fraction);
    for (let i = 1; i < fs.length; i++) expect(fs[i]).toBeGreaterThanOrEqual(fs[i - 1]);
    for (const f of fs) {
      expect(f).toBeGreaterThanOrEqual(0);
      expect(f).toBeLessThanOrEqual(1);
    }
  });

  it("空格给空数组", () => {
    expect(placePoints([], d, 0.1)).toEqual([]);
  });
});

describe("indexPoints —— 按闹钟切好每格的点", () => {
  const days = [day(T0, [pt("a", T0 + 1), pt("b", T0 + 2)]), day(T0 + 86400, [pt("a", T0 + 86400 + 3)])];

  it("每条闹钟都拿到与 days 等长的槽（没点的格是空数组，不是缺项）", () => {
    const idx = indexPoints(days);
    const a = idx.get("a")!;
    expect(a).toHaveLength(2);
    expect(a[0]).toHaveLength(1);
    expect(a[1][0].at).toBe(T0 + 86400 + 3);
    const b = idx.get("b")!;
    expect(b[0]).toHaveLength(1);
    expect(b[1]).toEqual([]);
  });

  it("没有任何点的闹钟不在索引里（调用方要按 `?? []` 兜）", () => {
    expect(indexPoints(days).get("c")).toBeUndefined();
  });
});

describe("rowHasPointsInRange —— 空行 vs 没数据", () => {
  it("全是空数组 ⇒ false（一次都不响）", () => {
    expect(rowHasPointsInRange([[], []])).toBe(false);
  });

  it("任意一格有点 ⇒ true", () => {
    expect(rowHasPointsInRange([[pt("a", T0)], []])).toBe(true);
  });
});

describe("denseTipFrom —— 「组件传的是哪句 i18n」这一层（假 t，无 jsdom）", () => {
  /*
   * 2026-12-09 阿平第四次核：⑤ 收紧到四个实参之后，文本断言挡住了「换实参」，
   * 但「挑哪句文案」本身仍在组件里，只能用正则守。把 `tr` 传进纯函数后，
   * 这里喂一个**带诱饵键的假 t**：真去读错键 ⇒ 输出里出现诱饵文案 / undefined ⇒ 红。
   */
  const three = [pt("a", T0 + 1), pt("a", T0 + 2), pt("a", T0 + 3)];
  const fmt = (at: number) => `T${at - T0}`;
  const fake = {
    schedule: {
      dayTruncated: "TRUNC",
      state: { missed: "WRONG_KEY" },
    },
  };

  it("⚠️ 截断语取 `schedule.dayTruncated`，不是别的键、也不是空串", () => {
    const out = denseTipFrom(three, 500, fake, fmt);
    expect(out).toBe("TRUNC · T1 – T3");
    expect(out).not.toContain("WRONG_KEY");
  });

  it("没被截 ⇒ 不带截断语", () => {
    expect(denseTipFrom(three, 3, fake, fmt)).toBe("T1 – T3");
  });

  it("⚠️ 换值复验：截断语和时刻都必须跟着入参走（挡硬编码）", () => {
    /*
     * 上面那条的假值恰好叫 "TRUNC" —— 如果实现里写死 `"TRUNC"`，它照样绿。
     * **夹具的值本身成了判据的盲区**（t3 2026-12-09 实测：硬编码 "TRUNC" 82 passed 全绿）。
     * 所以这里换一个完全不同的假值 + 换一个完全不同的 fmt，两个都必须跟着变；
     * 连「硬编码整串 `"TRUNC · T1 – T3"`」也被这条挡住。
     */
    const other = { schedule: { dayTruncated: "其他截断语" } };
    const fmt2 = (at: number) => `A${at}`;
    const out = denseTipFrom(three, 500, other, fmt2);
    expect(out).toBe(`其他截断语 · A${T0 + 1} – A${T0 + 3}`);
    expect(out).not.toContain("TRUNC");
  });
});
