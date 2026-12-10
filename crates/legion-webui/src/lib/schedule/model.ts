/**
 * 闹钟（schedule）的类型 —— **后端的形状照抄，不自己发明**。
 *
 * 权威定义在 `crates/legion-core/src/domain/schedule.rs`，那份带 serde 测试。
 * 这里改了而那边没改 ⇒ 打开界面就是空的，而且**不报错**（JSON 里字段名对不上，
 * Svelte 只是渲染 `undefined`）。
 *
 * > 改这里的字段名之前，先改 Rust 那边的 `#[serde(rename)]`。
 *
 * ## ⚠️ 三个「跟 todo 不一样」的地方
 *
 * 1. **时间一律是 epoch 秒（number），不是 RFC3339 字符串**。
 *    todo 存字符串是因为「给人看」；闹钟的时间要参与区间比较，存串就得每拍解析一遍。
 * 2. **`trigger` 是带 tag 的联合类型**（`kind` 是判别式），不是几个可选字段平铺。
 *    加第 5 种触发方式时，TS 的 `switch` 会因为没处理新 `kind` 而**报错** ——
 *    这是故意的：漏一个分支比渲染出一个空行糟。
 * 3. **「哪一天」这件事必须问后端**。见 {@link ScheduleDay} 的 `endAt`。
 */

/** 一天里的某个钟点（本地墙钟）—— 不是时间戳。 */
export type TimeOfDay = {
  /** 0–23 */
  hour: number;
  /** 0–59 */
  minute: number;
};

/** 星期 —— 跟 Rust 的 `Weekday` 同一个序列化形状（小写三字母）。 */
export type Weekday = "mon" | "tue" | "wed" | "thu" | "fri" | "sat" | "sun";

/**
 * **什么时候响**。
 *
 * ⚠️ `daily` / `weekly` 的 `at` 是**墙钟**（本地 9 点，飞到别的时区还是 9 点 ——
 * 酒店叫醒的语义）；`every` 的 `anchor` 是**绝对时间戳**。两种锚定不能混：
 * 跨夏令时那天，混了就会多跑或少跑一次。
 */
export type Trigger =
  /** 响一次，那个时刻。 */
  | { kind: "once"; at: number }
  /** 每天这个钟点。 */
  | { kind: "daily"; at: TimeOfDay }
  /** 每周这几天的这个钟点。`days: [mon..fri]` 就是「工作日」。 */
  | { kind: "weekly"; days: Weekday[]; at: TimeOfDay }
  /**
   * 每隔 `everySecs`，从 `anchor` 起算。
   * ⚠️ 最细 60 秒（比这更细的是 watchdog 的活，不是闹钟）。
   */
  | { kind: "every"; everySecs: number; anchor: number };

/**
 * **活性窗口** —— 什么时期内允许响。
 *
 * 跟 `enabled` 是**同构的两个开关**：一个是「用户手动关」，一个是「时间到了自然关」。
 */
export type AlarmWindow = {
  /** 起点（含），缺省 = 创建时刻。 */
  startAt: number;
  /** 终点（含）。`null` = 永不结束。 */
  endAt: number | null;
};

/** 一条闹钟。 */
export type Alarm = {
  /** 形如 `s1a2b3c4d5e6f`（前缀 `s` 跟 todo 的 `t` 分开，一眼看出模块）。 */
  id: string;
  /**
   * **泳道** —— 被唤醒谁（agent id，如 `"t2"`）。
   *
   * ⚠️ 它跟 {@link createdBy} 是**两层**，可以不同：总管替用户给阿证挂闹钟 ⇒
   * `createdBy = "agent:chief"`、`agentId = "t1"`。
   */
  agentId: string;
  /** **谁建的** —— `"user"` 或 `"agent:<名字>"`。平台注入，前端只读。 */
  createdBy: string;
  name: string;
  /** 到点要让 agent 做什么。**原文展示，不摘要** —— 它本身就是全部信息。 */
  prompt: string;
  /** 用户开关。⚠️ **不影响点数**：禁用行的点照样画，只是压暗/空心。 */
  enabled: boolean;
  trigger: Trigger;
  window: AlarmWindow;
  /** 建的时刻（epoch 秒）。 */
  createdAt: number;
  /** 上次真响了是何时。`null` = 从没响过。界面显示「上次何时响过」。 */
  lastFiredAt: number | null;
  /** 最近一次响的 **occurrence 时刻**（不是「现在」）。界面用不上，调度器用。 */
  lastFiredKey: number | null;
};

/**
 * 一条闹钟的一个点。
 *
 * ⚠️ 点由**后端算**（`Alarm::occurrences`），前端不自己算日期 —— 见
 * {@link ScheduleDay}。
 */
export type AlarmPoint = {
  alarmId: string;
  agentId: string;
  /** 触发时刻（epoch 秒）。 */
  at: number;
  /** 这条闹钟此刻是否启用 —— 决定画实心点还是空心点。 */
  enabled: boolean;
  /**
   * ⭐ **这个点真响过没有**（后端算的：`alarm.lastFiredKey === at`）。
   *
   * ## 为什么不能自己拿 `at < now` 猜
   *
   * 过去的点有**两件不同的事**，而它们长得一样：
   *
   * | 情况 | 该画成 | 用户在问什么 |
   * |---|---|---|
   * | 响过了 | 实心点 | 「它提醒过我了」 |
   * | 到了但**没响**（legion 没在跑） | 空心 + 叉 | 「它错过了」 |
   *
   * 第二种必须让人看见 —— 「不补偿」是拍过的板，代价就是会有真错过的点。
   * 画成跟「响过了」一样 ⇒ 用户以为闹钟从不丢；画成空白 ⇒ 用户以为没设过。
   *
   * ⚠️ 前端**推不出**这个：`at < now` 只能推出「过去了」，
   * 推不出「响了没」—— 那是调度器的事实。
   */
  fired: boolean;
};

/**
 * ⭐ **一个本地日格子** —— 后端按**本地时区**切好边界，前端只画。
 *
 * ## ⚠️ 为什么 `endAt` 必须从后端来，不能在本地算 `startAt + 86400`
 *
 * | 错法 | 后果 |
 * |---|---|
 * | `ts % 86400` | 那是 **UTC** 日边界。UTC+8 会看到「今天的闹钟」被分到昨天那格 |
 * | 固定 `86400` 当一天 | **跨夏令时那天是 23 或 25 小时**，格子越错越多，一年后歪出去一整天 |
 *
 * 这条判据在 Rust 侧已经落成 `local_day_bounds`（有跨 DST 的测试）。
 * **前端不许有第二份实现** —— 两边算出来的边界差一秒，点就会掉进相邻的格子，
 * 而界面上看起来完全正常。
 */
export type ScheduleDay = {
  /** 本地日 00:00（epoch 秒）。 */
  startAt: number;
  /** 次日本地 00:00（epoch 秒）。⚠️ 不是 `startAt + 86400`。 */
  endAt: number;
  /** 这一格里的点，按时刻升序。 */
  points: AlarmPoint[];
  /**
   * ⭐ **每条闹钟在这一格里真响了几次**（`alarmId → 次数`）。
   *
   * ## ⚠️ 为什么不是 `count: number`（整格合计）
   *
   * 我第一版就是这么想的，被 t3 跑场景照出来了 —— 他照着整格合计画，
   * 屏幕上每一行的每一格都显示同一个数（`111×`）：
   *
   * ```
   * 每日复盘  111×      ← 一天只响一次
   * 0.8 发布  111×      ← once，总共响一次
   * ```
   *
   * **因为格子是「一条闹钟 × 一天」，而总数挂在「天」上、没有「哪条」这个维度。**
   * 它当时编译过、tsc 过、31 条纯函数单测全绿 —— 纯函数判据看不见这个。
   *
   * ## ⚠️ 它跟 `points` **可能不一致，而且这是设计**
   *
   * | 情况 | `points` | `counts[id]` |
   * |---|---|---|
   * | 正常 | 给全 | == 该 id 在 `points` 里的个数 |
   * | 整格超过上限（200 点） | **被截** | **仍是真实次数** |
   *
   * ⇒ 两者不相等时**必须降级成数字角标**（用 `counts[id]`，不是 `points.length`），
   * 不能按点画 —— 那会画成「这条一天只响 3 次」，比空白更难发现。
   *
   * 稀疏：只含有响的闹钟。某条这天不响 ⇒ 这里没有它（读的时候 `?? 0`）。
   */
  counts: Record<string, number>;
  /** 这一格的点被上限截断了（`>200 次` 那种高频闹钟）。 */
  truncated: boolean;
};

/** `legion_schedule_list` / 面板的完整返回。 */
export type ScheduleBoard = {
  alarms: Alarm[];
  /** 按本地日切好的格子，升序（前一格 `endAt` = 后一格 `startAt`）。 */
  days: ScheduleDay[];
  /**
   * 读不出来的行 —— **空才是正常的**。
   *
   * 非空说明库里有坏数据（比如 trigger_json 被手改过）。界面要如实显示
   * 「N 条读不出来」，不能装作它们不存在：装作不存在 ⇒ 用户以为自己
   * 删错了，会重新建一条一模一样的。
   */
  skipped: { id: string; error: string }[];
};

/** 面板的时间范围 —— 定死这几个，不做日/周/月/年四视图。
 *
 * ⚠️ `lastWeek`（“近一周” = 今天往前数 7 天 + 今天，**8** 格）
 * 已经不是界面入口了 —— 2026-12-09 煊把它换成了 `thisWeek`（自然周，**7** 格）。
 * 类型里留着是因为 Rust 侧 `parse_range` 还认它（旧客户端 / 工具口）。
 */
export type ScheduleRange = "thisWeek" | "lastWeek" | "today" | "nextMonth";

/**
 * ⭐ 默认范围 —— **只有这一处**，`store` 和面板都引它。
 *
 * 曾经两边各写一个初值：面板 `"nextMonth"`、store `"today"`。
 * 那不只是「多一个常量」—— 面板挂载时的 `$effect` 会 `setRange(nextMonth)`
 * 去纠正 store，于是每次打开面板都多一次请求（用 `today` 取一遍、再用
 * `nextMonth` 覆盖）。同一件事两个初值，就得靠一次多余的往返去弥合。
 */
export const DEFAULT_RANGE: ScheduleRange = "nextMonth";

// ─────────────────────── 写入口的形状（IPC / 工具共用）───────────────────────

/**
 * 建一条闹钟的输入 —— 跟 Rust 的 `AlarmInput` 一一对应。
 *
 * ## ⚠️ `createdBy` 由**入口**填，不是这里填
 *
 * | 入口 | 谁盖 |
 * |---|---|
 * | 界面（这条 IPC） | 壳盖成 `"user"` |
 * | `legion_schedule_create` 工具 | 执行体从上下文取（`agent:<名字>`） |
 *
 * ⇒ 字段留着只是为了两边形状对得上；**传了也会被覆盖**。
 * （让它由参数决定等于能冒名建 —— 而 `notOwner` 那道闸就建立在 `createdBy` 上。）
 */
export type AlarmInputPayload = {
  /** 泳道：挂在哪个 agent 上（裸 id，如 `"t2"`，**不带** `agent:` 前缀）。 */
  agentId: string;
  name: string;
  prompt: string;
  trigger: Trigger;
  /**
   * 窗口起点（epoch 秒）。`undefined` / `null` = **创建时刻**
   * （权威判据：「不可能早于闹钟被创建」）。
   */
  windowStart?: number | null;
  /** 窗口终点（epoch 秒）。`null` = 永不结束。 */
  windowEnd?: number | null;
  enabled: boolean;
  /** ⚠️ 壳会覆盖它 —— 见上面那张表。 */
  createdBy?: string;
};

// ─────────────────────── 新建表单的草稿 → 写入契约（纯函数）───────────────────────

/**
 * 新建闹钟 dialog 的可编辑状态 —— **全部用字符串**，方便序列化 / 单测。
 *
 * 日期 `YYYY-MM-DD`、时间 `HH:mm`（24 小时制）。trigger 四种的字段都摊平放这里，
 * 只有 `kind` 选中的那组会被 {@link draftToPayload} 读 —— 切来切去不丢各自填的值。
 */
export type AlarmDraft = {
  agentId: string;
  name: string;
  prompt: string;
  enabled: boolean;
  kind: Trigger["kind"];
  onceDate: string;
  onceTime: string;
  dailyTime: string;
  weeklyDays: Weekday[];
  weeklyTime: string;
  everySecs: number;
  /** 每隔的单位换算系数：秒=1 / 分=60 / 时=3600。everySecs 已经是最终秒数。 */
  everyUnit: number;
  everyAnchorDate: string;
  everyAnchorTime: string;
  windowStartDay: string;
  windowEndDay: string;
};

/** 本地墙上时间 → epoch 秒。date/time 都是字符串，按本地时区构造。 */
function wallClock(date: string, time: string, secs = 0): number {
  const [y, m, d] = date.split("-").map(Number) as [number, number, number];
  const [hh, mm] = time.split(":").map(Number) as [number, number];
  return Math.floor(new Date(y!, m! - 1, d!, hh!, mm!, secs).getTime() / 1000);
}

/** 从 `HH:mm` 取墙钟的 {hour, minute}。 */
function timeOfDay(time: string): TimeOfDay {
  const [hour, minute] = time.split(":").map(Number) as [number, number];
  return { hour, minute };
}

/**
 * 表单草稿 → 写入契约。纯函数，无副作用（不调 IPC、不写 store）。
 *
 * ⚠️ 时间语义照 {@link Trigger} 的注释：daily/weekly 的 `at` 是**墙钟**，
 * once / every 的 anchor 是**epoch 秒**。活性窗口按天：起日 00:00:00、
 * 终日 23:59:59 本地时区 —— 把「选了一整天」表达成含两端的闭区间。
 *
 * 窗口三态：两个都空 → 都不传（创建时刻起、永不结束）；只填起日 →
 * endAt=null（永不结束）；都填 → 起日 00:00:00 / 终日 23:59:59。
 *
 * ⚠️ every 的 `anchor` 在 Rust 契约里是**必填 i64**（不像 window_start 有 None），
 * 所以「留空=从现在起」由调用方注入 `nowSecs` 填进去 —— 纯函数不自己读时钟。
 */
export function draftToPayload(d: AlarmDraft, nowSecs = 0): AlarmInputPayload {
  let trigger: Trigger;
  switch (d.kind) {
    case "once":
      trigger = { kind: "once", at: wallClock(d.onceDate, d.onceTime) };
      break;
    case "daily":
      trigger = { kind: "daily", at: timeOfDay(d.dailyTime) };
      break;
    case "weekly":
      trigger = { kind: "weekly", days: d.weeklyDays, at: timeOfDay(d.weeklyTime) };
      break;
    case "every":
      trigger = {
        kind: "every",
        everySecs: d.everySecs,
        anchor: d.everyAnchorDate ? wallClock(d.everyAnchorDate, d.everyAnchorTime) : nowSecs,
      };
      break;
  }

  const payload: AlarmInputPayload = {
    agentId: d.agentId,
    name: d.name.trim(),
    prompt: d.prompt.trim(),
    trigger,
    enabled: d.enabled,
  };
  if (d.windowStartDay) {
    payload.windowStart = wallClock(d.windowStartDay, "00:00", 0);
    payload.windowEnd = d.windowEndDay ? wallClock(d.windowEndDay, "23:59", 59) : null;
  }
  return payload;
}

/**
 * 改一条的 patch —— **只带要改的字段**（`undefined` = 不改）。
 *
 * ⚠️ `window` 是**整体替换**，不是字段级 patch：只有两个字段，
 * 而「把结束时间设回 null」跟「不改结束时间」在字段级 patch 里
 * 需要 `number | null | undefined` 三层 —— 那种类型读起来比整体替换更难对。
 */
export type AlarmPatchInput = {
  name?: string;
  prompt?: string;
  trigger?: Trigger;
  window?: AlarmWindow;
  enabled?: boolean;
};

/**
 * 改 / 删的返回值 —— **三态，不是 boolean**。
 *
 * ## ⚠️ 为什么不能是 `boolean`
 *
 * `false` 有两种意思：**本来就没这条**（`notFound`）和**是别人建的**（`notOwner`）。
 * 合成一个就是**静默失效**：界面会以为 id 写错了，换个 id 再试，
 * 永远不知道自己是被拒了。
 *
 * ⚠️ `kind` 的拼写是跨语言契约（Rust `WriteOutcome` 用
 * `#[serde(rename_all = "camelCase", tag = "kind")]`）——
 * 拼错了不报错，只是 `switch` 掉进 `default` 分支。
 */
export type WriteOutcome =
  /** 成功 —— **带上改完的样子**，调用方不用再读一次库。 */
  | ({ kind: "ok" } & Alarm)
  | { kind: "notFound" }
  /** 真正建它的人：`"user"` / `"agent:<名字>"`。界面要能说清「这是谁建的」。 */
  | { kind: "notOwner"; createdBy: string };

// ─────────────────────── 派生的东西（一份实现，界面和工具共用）───────────────────────

/**
 * 按泳道分组 —— 界面「agent 分组表头 + 闹钟行」的数据形状。
 *
 * ## ⚠️ 为什么这是一个纯函数，不是界面里的一段 `{#each}`
 *
 * 两个消费者：面板要画它，工具（`legion_schedule_list` 的分组视图）也要用同一套。
 * 各写一份 ⇒ 「界面上看着在 A 组、工具说是 B 组」那种谁都查不出来的不一致。
 *
 * 组内按**规则里那个时刻**排，不按「下一次触发时刻」排 —— 后者会随「现在」
 * 往后滚，界面会自己跳动。
 */
export function groupByAgent(
  alarms: Alarm[],
): { agentId: string; alarms: Alarm[] }[] {
  const groups = new Map<string, Alarm[]>();
  for (const a of alarms) {
    const list = groups.get(a.agentId);
    if (list) list.push(a);
    else groups.set(a.agentId, [a]);
  }
  return [...groups.entries()]
    .sort(([x], [y]) => x.localeCompare(y))
    .map(([agentId, list]) => ({
      agentId,
      alarms: list.sort(
        (a, b) => sortKey(a) - sortKey(b) || a.name.localeCompare(b.name),
      ),
    }));
}

/**
 * 面板用的分组 —— **`groupByAgent` 再 union 全量 roster**。
 *
 * ## 为什么单独一个函数，不改 `groupByAgent`
 *
 * `groupByAgent` 的语义是「按已有闹钟分组」，还有别的消费者（工具视图 / 测试）。
 * 面板多一条要求：**0 闹钟的 agent 也要出组头**，否则「想给它建第一条闹钟」
 * 没有入口——要先有闹钟才有组、要先有组才能建闹钟，成环（煊 2026-12-10 拍板）。
 * 两种语义混进一个函数会让别的消费者凭空多出空组，所以另开一个纯函数。
 *
 * ## union 不是替换
 *
 * 有闹钟但**不在 roster** 的 agent（已删、没扫到、测试数据）不能丢 ——
 * 它的闹钟还要显示。所以取两边的并集，不是只按 roster 列。
 *
 * 排序与 `groupByAgent` 一致（按 agentId），组内顺序也一致（直接复用它的结果）。
 */
export function groupsWithEmpty(
  alarms: Alarm[],
  agentIds: string[],
): { agentId: string; alarms: Alarm[] }[] {
  const byId = new Map(groupByAgent(alarms).map((g) => [g.agentId, g]));
  const ids = new Set<string>(agentIds);
  for (const id of byId.keys()) ids.add(id);
  return [...ids]
    .sort((a, b) => a.localeCompare(b))
    .map((agentId) => byId.get(agentId) ?? { agentId, alarms: [] });
}

/**
 * ⭐ 这个闹钟在**时间上**还有没有触发的可能 —— 有 ⇒ `false`（还活着），没有 ⇒ `true`（耗尽）。
 *
 * ## 与 `enabled` 完全无关（煊 2026-12-09 拍板）
 *
 * `enabled=false` 只代表**没启用**，不代表**已经用过**。手动关掉一条还没到点的闹钟，
 * 随时能再打开 —— 它没耗尽。所以这里一个字都不读 `enabled`，只看时间。
 * 面板据此默认隐藏耗尽的闹钟；想看的话用「显示已耗尽」开关找回来。
 *
 * ## 两条耗尽的路
 *
 * | 类型 | 耗尽条件 |
 * |---|---|
 * | `once` | 触发时刻 `at` 已过（严格 `< now`）—— 一次性的，过了就不会再来 |
 * | 重复（daily/weekly/every） | 活性窗口 `endAt` 已过 —— 窗口关了就不会再响 |
 *
 * - `endAt === null`（永不结束）的重复闹钟**永不耗尽**。
 * - 还没到 `startAt` 的（未生效）**不算耗尽** —— 将来会生效。
 * - `endAt` 是含端点的：正好等于 `now` 的那一刻还在窗口内，不算耗尽。
 *
 * 纯函数、无副作用，判据在 `exhausted.test.ts`（含 enabled 两个方向的负向注入）。
 */
export function isExhausted(a: Alarm, nowSecs: number): boolean {
  if (a.trigger.kind === "once") return a.trigger.at < nowSecs;
  // 重复类型：只有窗口关了才会耗尽；`null` = 永不结束
  return a.window.endAt !== null && a.window.endAt < nowSecs;
}

/**
 * 行内排序键 —— **一天里的哪个时刻**。
 *
 * `every` 没有「一天里的时刻」⇒ 排在最后（它的点多而均匀，排前面会挤掉别人）。
 */
function sortKey(a: Alarm): number {
  switch (a.trigger.kind) {
    case "once":
      return dayMinute(new Date(a.trigger.at * 1000));
    case "daily":
    case "weekly":
      return a.trigger.at.hour * 60 + a.trigger.at.minute;
    case "every":
      return 24 * 60;
  }
}

function dayMinute(d: Date): number {
  return d.getHours() * 60 + d.getMinutes();
}

/**
 * 一条闹钟此刻的状态 —— **三个来源合成一个结论**。
 *
 * 判据：`enabled`（用户开关）· 窗口（时间自然关）· once 已过期（点走过了）
 * 这三件事在界面上长成同一个问题：「它现在还会响吗」。
 * 分三处各判一次 ⇒ 三个地方迟早给出三种答案。
 */
export type AlarmState = "active" | "disabled" | "expired" | "outOfWindow";

export function alarmState(a: Alarm, nowSecs: number): AlarmState {
  if (!a.enabled) return "disabled";
  if (a.trigger.kind === "once" && a.trigger.at <= nowSecs) return "expired";
  if (nowSecs < a.window.startAt) return "outOfWindow";
  if (a.window.endAt !== null && nowSecs > a.window.endAt) return "outOfWindow";
  return "active";
}

// ───────────────────────── 面板该画什么（纯函数） ─────────────────────────

/** 加载状态 —— 与 `store.svelte.ts` 的 `ScheduleLoadState` 同名同义（那边 re-export 它）。 */
export type ScheduleLoadState = "idle" | "loading" | "ready" | "error";

/** 面板顶部提示条：不说 / 正在读 / 读失败。 */
export type ScheduleBanner = "none" | "loading" | "error";

export type PanelData = {
  /** 顶部说什么 */
  banner: ScheduleBanner;
  /** 会不会画网格 */
  draw: boolean;
  /** 画的是不是**上一次**取到的（本次刷新失败）—— 文案要说清，不能当成新鲜的 */
  stale: boolean;
};

/**
 * 真机上「画什么」—— **四种状态×数据属不属于当前范围**，以前是两颗布尔埋在 .svelte 里。
 *
 * ## 为什么不是简单的「失败就空」或「有数据就画」
 *
 * 两个极端都是错的，而且错法不同：
 *
 * | 写法 | 后果 |
 * |---|---|
 * | 失败就空（上一版） | store 特意**保留**旧数据（清空会让用户以为「我的闹钟都没了」），面板却一条不画 —— 用意被界面抵消 |
 * | 有数据就画 | 用户切了范围、新请求失败 ⇒ 画出一张**属于旧范围**的板（列名、日期都是错的）|
 *
 * 分界不在「有没有数据」，在**这份数据属不属于当前这个 range**。
 * 所以入参要 `boardRange`（上游取的 board 是哪次 range 的），不是布尔。
 *
 * ## 为什么是纯函数
 *
 * 四象限 × 三种外部条件 = 十几个组合，埋在组件里只能靠文本盯源码
 * （`wire.test.ts` 早期就是那么做的，只能断言「含某个字符串」）。
 */
export function panelData(args: {
  /** 外层传了 `board`（测试 / 预览模式）—— 数据来自入参，不归它管 */
  hasProp: boolean;
  /** 在真壳里吗；否则是快通道（vite，数据来自 mock handler） */
  inShell: boolean;
  state: ScheduleLoadState;
  /** 手上这份 board 是哪次 `range` 取到的；`null` = 从来没取到过 */
  boardRange: ScheduleRange | null;
  /** 界面当前选的 */
  range: ScheduleRange;
}): PanelData {
  const { hasProp, inShell, state, boardRange, range } = args;
  // 数据不从 store 来 ⇒ 这函数不管
  if (hasProp || !inShell) return { banner: "none", draw: true, stale: false };

  // 手上这份数据是不是按当前范围取的
  const fits = boardRange !== null && boardRange === range;

  if (state === "ready") return { banner: "none", draw: true, stale: false };
  if (state === "error") {
    // 失败：属于当前范围才画（旧但没跑题），否则一条都不能画
    return { banner: "error", draw: fits, stale: fits };
  }
  // idle / loading：**从未成功过**才会停在这里（已 ready 的刷新不降级，见 store）
  return { banner: "loading", draw: false, stale: false };
}
