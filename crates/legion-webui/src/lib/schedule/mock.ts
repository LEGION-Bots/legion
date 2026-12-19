/**
 * 闹钟的**假后端** —— 快通道（`npm run dev`，没有 Tauri 壳）时用。
 *
 * # ⚠️ 这不是「第二份实现」，是**假数据**
 *
 * `scheduleBoard` 的真实现只有一份：`crates/legion-core/src/schedule.rs::board`
 * （那边有跨 DST 的测试钉着）。这里只负责「在没有 Rust 的时候把界面画出来」。
 *
 * ⇒ 判据：
 *
 * | 关心的事 | 谁说了算 |
 * |---|---|
 * | 生产里某个点落在哪一天 | **Rust**（`local_day_bounds`） |
 * | 快通道里屏幕长什么样 | 这里 |
 *
 * 所以这段代码**故意**只覆盖四种 trigger 的常见情形：跨夏令时的 23/25 小时那天、
 * 「本地时刻不存在」那种边界，它一概不管 —— 那些只在真后端里才对。
 * 谁要是把这里的算术搬进组件 ⇒ 就是把「界面自己算日期」那类 bug 请回来。
 *
 * # 怎么手动改它
 *
 * ```js
 * __MOCK_SCHEDULE__.add({ name: "临时试一下", ... })
 * ```
 */

import type {
  Alarm,
  AlarmInputPayload,
  AlarmPatchInput,
  AlarmPoint,
  AlarmWindow,
  ScheduleBoard,
  ScheduleDay,
  ScheduleRange,
  Trigger,
  WriteOutcome,
} from "./model";
// ⭐ 宣传片演示夹具（`?promo=1`，2026-12-19）—— 见 `../ipc/promo-fixture.ts` 的 `promoAlarms()`。
import { promoActive, promoAlarms } from "../ipc/promo-fixture";

// ─────────────────────── 假数据 ───────────────────────

/** 本地某天的 00:00（epoch 秒）。 */
function localMidnight(ts: number): number {
  const d = new Date(ts * 1000);
  d.setHours(0, 0, 0, 0);
  return Math.floor(d.getTime() / 1000);
}

/** 往后 / 往前挪 n 个**本地日**。
 *
 * ⚠️ 用 `setDate` 而不是 `+86400`：`setDate` 是按本地日历走的，
 * 跨夏令时那天它会自动给出 23 或 25 小时 —— 跟 `local_day_bounds` 同一个语义。
 * `+86400` 在那种天会歪一小时，一年歪一天。
 */
function shiftDays(ts: number, n: number): number {
  const d = new Date(ts * 1000);
  d.setDate(d.getDate() + n);
  return Math.floor(d.getTime() / 1000);
}

function nowSecs(): number {
  return Math.floor(Date.now() / 1000);
}

let seq = 0;
function newId(): string {
  seq += 1;
  return `smock${String(seq).padStart(4, "0")}`;
}

/** 一条假闹钟（`lastFired*` 由 `seed()` 末尾按点阵回填，不在构造时定）。 */
function makeAlarm(
  agentId: string,
  name: string,
  prompt: string,
  trigger: Trigger,
  opts: { enabled?: boolean; windowStart?: number; windowEnd?: number | null } = {},
): Alarm {
  const now = nowSecs();
  return {
    id: newId(),
    agentId,
    createdBy: "user",
    name,
    prompt,
    enabled: opts.enabled ?? true,
    trigger,
    window: { startAt: opts.windowStart ?? now, endAt: opts.windowEnd ?? null },
    createdAt: now,
    lastFiredAt: null,
    lastFiredKey: null,
  };
}

/**
 * 初始假数据 —— 覆盖四种 trigger，且**三条泳道**（面板的分组表头才有东西可画）。
 *
 * 三条泳道各自验一件不同的事：有昵称的（`adai`）、没昵称的（`er`）、
 * **已经不存在了的**（`yue`）—— 最后一条验「回落显示 id」，而且那是真会发生的状态。
 *
 * ⚠️ 窗口一律从「今天 00:00」起：从 `now` 起的话，今天已经过去的那些点
 * 会落在窗口外（那是**对的**语义，但快通道里一打开就看见半天空网格，容易被当成 bug）。
 */
function seed(): Alarm[] {
  // ⭐ 宣传片夹具（`?promo=1`）：整套泳道 / 闹钟换那套演示数据。
  if (promoActive()) return promoSeed();

  // 下面的中文是**假闹钟名 / 假 prompt**（假后端返回的数据），不是 UI 文案 ——
  // 真界面上显示的是从库里读出来的**用户数据**，那本来就不该翻译。
  // 豁免在 `scripts/check-i18n.mjs` 的 `EXEMPT_FILES`（跟 `todo/mock.ts` 同性质）。
  //
  // ⚠️ 这里曾经用过**区块级豁免**（带起止标记的那种），撤掉的原因不是审美：
  //    那两个标记夹着整个 `seed()` 的函数体，按标记切容易把代码一起切掉
  //    （t3 拷贝这份文件时就切掉过整个函数体）。文件级豁免没有这个形状。
  //
  //    （注释里刻意不写那对标记的字面量 —— 闸门是靠字面量识别的，
  //      注释里出现会被后来的读者当成「这里还在用区块豁免」。）
  const today = localMidnight(nowSecs());
  const every = 2 * 3600;

  // ⚠️ 下面的 agentId **必须**是快通道 roster 里真有的 id
  //    （`lib/ipc/mock-adapter.ts` 的 `mockAgents`：`adai` / `er`）。
  //
  //    不是为了好看：`agentId` 在 roster 里找不到 ⇒ 分组表头回落成 id ⇒
  //    **「表头显示昵称」这个功能在 `npm run dev` 下等于不存在**，只有真机能看出来。
  //    原来这里写的是 `t2` / `t1`（那是**真磁盘**上的 id），探针打出来表头一直是
  //    `t1`/`t2`，功能做了也验不出来（t3 2026-12-08 起 CDP 才抓到）。
  //
  //    同一个病之前踩过一次：宽表夹具只要 436px、容器装得下 ⇒ 溢出判据有盲区。
  //    ⇒ 判据：**标本要比病例更狠，不能更温和。**
  //
  //    漂了会被 `mock.test.ts` 那条「夹具的 agentId ⊆ 快通道 roster」拦住。
  const adai = "adai"; // 快通道里这个 agent **有**昵称「阿呆」⇒ 验「昵称真取到了」
  const er = "er"; // 这个的 name 就是 id ⇒ 验「没昵称时显示的就是它自己的名字」
  // ⭐ 再故意留一条指向**已删 agent** 的闹钟：`mock-adapter.ts` 里 2026-10-25
  //    记着「小月 / yue」早从磁盘和夹具删了。真库里这就是会发生的事 ——
  //    闹钟还指着那个已经走掉的 agent。界面该回落显示 `yue`（**不是空白、不是崩**）。
  const gone = "yue";

  const list = [
    makeAlarm(adai, "晨间巡检", "看一眼评论区有没有新反馈，有就归纳成三条给我。", {
      kind: "daily",
      at: { hour: 9, minute: 0 },
    }, { windowStart: today }),
    makeAlarm(adai, "攒稿提醒", "把今天攒的零散想法整理成一段，追加到「今日草稿」。", {
      kind: "every",
      everySecs: every,
      anchor: today,
    }, { windowStart: today }),
    makeAlarm(adai, "周报", "汇总这周的合并 / 关闭的单子，写一份周报草稿。", {
      kind: "weekly",
      days: ["fri"],
      at: { hour: 17, minute: 0 },
    }, { windowStart: today }),
    makeAlarm(adai, "0.8 发布", "检查发布清单，跑一遍 release skill。", {
      kind: "once",
      at: shiftDays(today, 7) + 10 * 3600,
    }, { windowStart: today }),
    makeAlarm(adai, "旧提醒（已禁用）", "这条是为了让面板上能看到「禁用行」长什么样。", {
      kind: "daily",
      at: { hour: 12, minute: 0 },
    }, { windowStart: today, enabled: false }),
    makeAlarm(er, "复查清单", "过一遍昨天的失败用例，看有没有变成偶发。", {
      kind: "weekly",
      days: ["mon", "tue", "wed", "thu", "fri"],
      at: { hour: 9, minute: 30 },
    }, { windowStart: today }),
    // 已删 agent 留下的闹钟 —— 见上面 `gone` 的说明。
    makeAlarm(gone, "小月的日报", "这条挂在已经不存在的 agent 上，只为了证明回落显示 id 不崩。", {
      kind: "daily",
      at: { hour: 18, minute: 0 },
    }, { windowStart: today }),
    // ⭐ 一条**已耗尽**的闹钟 —— 专门给「显示已耗尽」开关当病例。
    //    它是 once、触发时刻在前天（已过），但 enabled=true：
    //    正好演示「耗尽 ≠ 禁用」——不是被关掉的，是时间上再也不会响。
    //    默认隐藏；打开面板顶部开关才出现（快通道里能被 CDP 真点验证）。
    //    ⚠️ 标本比病例更狠：没有这一条，开关点了行数不变，功能在快通道里等于不存在。
    makeAlarm(adai, "一次性发布（已耗尽）", "这条一次性的触发时刻已经过去，再也不会响。", {
      kind: "once",
      at: shiftDays(today, -2) + 10 * 3600,
    }, { windowStart: shiftDays(today, -3) }),
  ];

  // 第一条（晨间巡检 · 每天 09:00）刻意留成「今天那次没响」—— 面板上那一个红圈。
  missedDemo.clear();
  missedDemo.add(list[0].id);

  // 让 `lastFiredKey` / `lastFiredAt` 跟点阵说同一件事。
  // ⚠️ 不这么做的话夹具自己内部就矛盾：点画成「响过」，而闹钟头上写着「从未响过」。
  //    `lastFiredAt` 比 `lastFiredKey` 晚几秒 —— 那正是两个字段的区别
  //    （一个是哪个点，一个是什么时候处理完的）。
  const now = nowSecs();
  for (const a of list) {
    if (missedDemo.has(a.id)) continue;
    const past = pointsBetween(a.trigger, a.window.startAt, now).filter((t) => t < now);
    const last = past[past.length - 1];
    if (last !== undefined) {
      a.lastFiredKey = last;
      a.lastFiredAt = last + 3;
    }
  }
  return list;
}

/**
 * 宣传片夹具（`?promo=1`）的闹钟种子 —— 数据在 `../ipc/promo-fixture.ts::promoAlarms()`。
 *
 * 窗口一律从「今天 00:00」起（同默认 seed）；`lastFired*` 也按点阵回填，
 * 否则夹具自己就矛盾（点画成响过、闹钟头上却写着从未响过）。
 *
 * ⚠️ 这里**不去填 `missedDemo`** —— 演示画面里不需要那个「到了没响」的红圈。
 */
function promoSeed(): Alarm[] {
  const today = localMidnight(nowSecs());
  const list = promoAlarms(today).map((s) =>
    makeAlarm(s.agentId, s.name, s.prompt, s.trigger, { enabled: s.enabled, windowStart: today }),
  );
  missedDemo.clear();

  const now = nowSecs();
  for (const a of list) {
    const past = pointsBetween(a.trigger, a.window.startAt, now).filter((t) => t < now);
    const last = past[past.length - 1];
    if (last !== undefined) {
      a.lastFiredKey = last;
      a.lastFiredAt = last + 3;
    }
  }
  return list;
}

/**
 * 夹具里**刻意留成「到了但没响」**的那几条。
 *
 * ## 为什么夹具要假装「响过」
 *
 * 第一版我把所有点的 `fired` 都写成 `false`，注释是「假后端不跑调度器 ⇒ 没响过」——
 * 技术上如实，但**打开快通道满屏红圈**：现在 10 点，攒稿提醒一行今天有 6 个红圈。
 * 拿去做产品呈现，会被当成「这功能坏了」。
 *
 * 夹具的职责是**长得像生产**，不是把「它没真的跑」这件事演出来。生产里过去
 * 的点绝大多数是响过的 ⇒ 夹具就该大多 `fired: true`。
 *
 * ## 但为什么留例外
 *
 * 「错过」是**真的会发生的状态**（不补偿的代价），如果夹具里一个都没有，
 * 那这个分支在界面上永远没人看见过 —— 要么写错了没人知道，要么产品评审时
 * 想不起来它长什么样。
 *
 * ⇒ 留一条，让面板上**始终有一个红圈**。
 */
/**
 * `Date.getDay()` 的顺序（周日 = 0）→ 后端的 `Weekday` 序列化值。
 *
 * ⚠️ **必须声明在 `seed()` 之前。** `let alarms = seed()` 是模块顶层就执行的，
 * 而 `seed()` 现在要用 `pointsBetween()` → 用到这个常量。
 * 留在函数后面 ⇒ 撞 TDZ（`Cannot access 'WEEKDAY_KEYS' before initialization`）
 * ⇒ **整个 mock 模块加载失败**，快通道白屏。
 *
 * 这个错 `tsc` 和 `svelte-check` 都看不见（它们不执行代码），
 * 是 `mock.test.ts` 一跑就炸出来的。挪的时候别挪回去。
 */
const WEEKDAY_KEYS = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"] as const;

const missedDemo = new Set<string>();

let alarms: Alarm[] = seed();

/** 测试用：把假数据恢复到初始状态。 */
export function resetScheduleMock(): void {
  alarms = seed();
}

// ─────────────────────── 展开算术（只是形状）───────────────────────

/** 窗口是否允许这个点响。 */
function allows(w: AlarmWindow, at: number): boolean {
  return at >= w.startAt && (w.endAt === null || at <= w.endAt);
}

/**
 * 一条闹钟在 `[from, to)` 里会响哪几次。
 *
 * ⚠️ **故意简化**（见文件头）：只处理常见情形，DST / 「本地时刻不存在」一概不管。
 * 真实现是 `Alarm::occurrences`（左开右闭、窗口夹紧、DST 两条规则）。
 *
 * ⚠️ 这里**不再自设「一条一天最多 96 个点」的上限**（2026-12-09 阿平改）：
 * 96 < 整格上限 200 ⇒ `counts` 永远等于 `points` 个数、`truncated` 永远 false，
 * 快通道**结构上**造不出「真 1440 次 / 只画 200 点」这个形状 ——
 * 而界面上那句「点只显示了一部分」正是长在这个形状上的。上限统一交给整格那道。
 */
function pointsBetween(trigger: Trigger, from: number, to: number): number[] {
  const out: number[] = [];
  if (to <= from) return out;

  switch (trigger.kind) {
    case "once": {
      if (trigger.at >= from && trigger.at < to) out.push(trigger.at);
      break;
    }
    case "every": {
      const step = Math.max(60, trigger.everySecs);
      // 从 anchor 起算，跳到 >= from 的第一个点
      let at = trigger.anchor;
      if (at < from) {
        at += Math.ceil((from - at) / step) * step;
      }
      for (; at < to; at += step) out.push(at);
      break;
    }
    case "daily":
    case "weekly": {
      const days = trigger.kind === "weekly" ? trigger.days : null;
      let cursor = localMidnight(from);
      while (cursor < to) {
        const d = new Date(cursor * 1000);
        const at = cursor + trigger.at.hour * 3600 + trigger.at.minute * 60;
        const okDay = days === null || days.includes(WEEKDAY_KEYS[d.getDay()]);
        if (okDay && at >= from && at < to) out.push(at);
        cursor = shiftDays(cursor, 1);
      }
      break;
    }
  }
  return out;
}

/** 三个范围各切成哪些本地日（`[start, end)` 的 epoch 秒）。 */
function daysForRange(range: ScheduleRange, now: number): [number, number][] {
  const today = localMidnight(now);
  const out: [number, number][] = [];
  let first = today;
  let count = 1;
  if (range === "thisWeek") {
    // 本周 = 自然周周一到周日（7 格）。
    // ⚠️ `getDay()` 是周日 = 0，而我们要周一 = 0 ⇒ `(d + 6) % 7`。
    //    写反的后果：周一会算成周日，整块窗口偏一天，而列都在、看不出错。
    const back = (new Date(today * 1000).getDay() + 6) % 7;
    first = shiftDays(today, -back);
    count = 7;
  } else if (range === "lastWeek") {
    first = shiftDays(today, -7);
    count = 8;
  } else if (range === "nextMonth") {
    count = 31;
  }
  for (let i = 0; i < count; i += 1) {
    const start = shiftDays(first, i);
    out.push([start, shiftDays(first, i + 1)]);
  }
  return out;
}

/**
 * 一天最多给界面多少个点 —— **跟 Rust 的 `MAX_POINTS_PER_DAY` 同一个数**。
 *
 * ⚠️ 以前这里只有一条「每条闹钟一天最多 96 个点」的算术上限：96 < 200 ⇒
 * `counts` 永远等于 `points` 个数、`truncated` 永远 false，快通道**结构上**造不出
 * 「真 1440 次 / 只画 200 点」这个形状 —— 而界面上那句「点只显示了一部分」
 * 正是长在这个形状上的（它已经撒谎过两次）。上限现在统一交给整格这道。
 */
const MAX_POINTS_PER_DAY = 200;

// ─────────────────────── 命令 ───────────────────────

function board(agentId: string | undefined, range: ScheduleRange): ScheduleBoard {
  const now = nowSecs();
  const lanes = agentId ? alarms.filter((a) => a.agentId === agentId) : alarms;

  const days: ScheduleDay[] = daysForRange(range, now).map(([startAt, endAt]) => {
    const points: AlarmPoint[] = [];
    // ⚠️ `counts` 必须在**截断之前**算 —— 它是真实次数（跟后端同一个口径）。
    //    假实现不截断，所以这里两边永远相等；但形状必须对上，
    //    否则真接口接上去的那一刻界面才开始报错。
    const counts: Record<string, number> = {};
    for (const a of lanes) {
      for (const at of pointsBetween(a.trigger, startAt, endAt)) {
        if (!allows(a.window, at)) continue;
        counts[a.id] = (counts[a.id] ?? 0) + 1;
        points.push({
          alarmId: a.id,
          agentId: a.agentId,
          at,
          enabled: a.enabled,
          // 「响过了」= 已经过去 且 不是那条刻意留成「错过」的（见 `missedDemo`）。
          // ⚠️ 两个条件缺一不可：只写 `!missedDemo.has(...)` 会把**未来**的点
          //    也标成响过，界面就会把未来的点画成实心。
          fired: at < now && !missedDemo.has(a.id),
        });
      }
    }
    points.sort((x, y) => x.at - y.at);
    // ⚠️ 整格上限 200，跟 Rust 的 `MAX_POINTS_PER_DAY` 同一个口径：points 被砍、counts 留真实次数。
    //    两者不相等**是设计**（见 model.ts 里 `ScheduleDay` 那张表），界面据此降级成数字角标。
    const truncated = points.length > MAX_POINTS_PER_DAY;
    if (truncated) points.length = MAX_POINTS_PER_DAY;
    return { startAt, endAt, points, counts, truncated };
  });

  return { alarms: lanes, days, skipped: [] };
}

function patchAlarm(id: string, patch: AlarmPatchInput): WriteOutcome {
  const i = alarms.findIndex((a) => a.id === id);
  if (i < 0) return { kind: "notFound" };
  const cur = alarms[i];
  if (cur.createdBy !== "user") return { kind: "notOwner", createdBy: cur.createdBy };

  const next: Alarm = {
    ...cur,
    ...(patch.name !== undefined ? { name: patch.name } : {}),
    ...(patch.prompt !== undefined ? { prompt: patch.prompt } : {}),
    ...(patch.trigger !== undefined ? { trigger: patch.trigger } : {}),
    ...(patch.window !== undefined ? { window: patch.window } : {}),
    ...(patch.enabled !== undefined ? { enabled: patch.enabled } : {}),
  };
  alarms[i] = next;
  return { kind: "ok", ...next };
}

export const scheduleMockHandlers = {
  scheduleBoard: ({ agentId, range }: { agentId?: string; range: ScheduleRange }) =>
    board(agentId, range),
  listScheduleAlarms: ({ agentId }: { agentId?: string }) => ({
    alarms: agentId ? alarms.filter((a) => a.agentId === agentId) : alarms,
    skipped: [] as { id: string; error: string }[],
  }),
  getScheduleAlarm: ({ id }: { id: string }) => alarms.find((a) => a.id === id) ?? null,

  createScheduleAlarm: ({ input }: { input: AlarmInputPayload }) => {
    const a = makeAlarm(input.agentId, input.name, input.prompt, input.trigger, {
      enabled: input.enabled,
      windowStart: input.windowStart ?? undefined,
      windowEnd: input.windowEnd ?? null,
    });
    alarms = [...alarms, a];
    return a;
  },
  updateScheduleAlarm: ({ id, patch }: { id: string; patch: AlarmPatchInput }) =>
    patchAlarm(id, patch),
  deleteScheduleAlarm: ({ id }: { id: string }): WriteOutcome => {
    const i = alarms.findIndex((a) => a.id === id);
    if (i < 0) return { kind: "notFound" };
    if (alarms[i].createdBy !== "user") {
      return { kind: "notOwner", createdBy: alarms[i].createdBy };
    }
    const [gone] = alarms.splice(i, 1);
    return { kind: "ok", ...gone };
  },
  setScheduleAlarmEnabled: ({ id, enabled }: { id: string; enabled: boolean }) =>
    patchAlarm(id, { enabled }),
};

/** 给 CDP 里手改假数据用（跟 `__MOCK_UPDATE__` 那套先例一致）。 */
export const mockSchedule = {
  get alarms(): Alarm[] {
    return alarms;
  },
  add(input: AlarmInputPayload): Alarm {
    const a = makeAlarm(input.agentId, input.name, input.prompt, input.trigger, {
      enabled: input.enabled,
      windowStart: input.windowStart ?? undefined,
      windowEnd: input.windowEnd ?? null,
    });
    alarms = [...alarms, a];
    return a;
  },
  reset: resetScheduleMock,
};

(globalThis as { __MOCK_SCHEDULE__?: typeof mockSchedule }).__MOCK_SCHEDULE__ = mockSchedule;
