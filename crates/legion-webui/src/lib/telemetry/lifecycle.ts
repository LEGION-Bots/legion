/**
 * **应用生命周期事件** —— `app_started` / `heartbeat` / `app_closed`（issue #1292）。
 *
 * ## 为什么单独一个文件
 *
 * 同 `env.ts` 的手法：这里**只有纯逻辑 + 注入的时钟/定时器**，零 IPC、零 DOM、零 `window`。
 * ⇒ 能覆盖「跨小时」「跨天」「重复 stop」这些靠手动点是点不出来的边界（本文件的测试
 * 全是假时钟，跑起来 0 毫秒）。
 *
 * 存 DOM 钩子的那半截在 `bindExit()` 末尾 —— 它也只认注入的 `PageLike`，
 * 所以照样能在 node 里测，不需要 jsdom。
 *
 * ## 事件名与口径**照文档，不照脑补**
 *
 * | 事件 | 时机 | props | 出处 |
 * |---|---|---|---|
 * | `app_started` | 启动完成 | — | `docs/telemetry.md` L685 |
 * | `heartbeat` | 定时 | `duration_sec` | ten 的 #1292（文档里还没有这一行，见下） |
 * | `app_closed` | 优雅退出 | `duration_sec` = **本次运行总时长** | `docs/telemetry.md` L686 |
 *
 * ⚠️ **`heartbeat` 是这一版新增的**，文档 §5.2 A 里原先只有 `app_started` / `app_closed`。
 * 加它的理由（ten 在 #1292 里给的反例）：应用常驻不关时，`app_started` 一天只落一条，
 * 「今天到底有没有人用」就看不见 —— 11-29 那天 dgc 账本 0 条、`refresh_tokens` 3 次
 * 就是这个盲区。文档要补一行，补之前**先让代码和人不一致**是最糟的，所以这里写清楚
 * 「代码先有了」。
 *
 * ## ⚠️ `duration_sec` 在两种事件里**口径不同**（同一个 key 两义，分析时必须按 event 分开）
 *
 * | 事件 | `duration_sec` 是什么 | 服务端怎么用 |
 * |---|---|---|
 * | `heartbeat` | **这一跳的增量**（距上次上报过了多少秒） | **求和** ⇒ 当天总时长 |
 * | `app_closed` | **本次运行的总时长**（自 `app_started` 起） | 直接读，不求和 |
 *
 * 为什么心跳用增量：ten 拍的口径是「加法」。若每跳都上报「自启动以来的总时长」，
 * 那么「开 10 小时」在按天聚合时取最大值只有 10 小时，取最后一次也还是 10 小时 ——
 * 一天里关掉再开三次，三次的总量就丢了。增量求和能同时表达「长会话」和「多会话」。
 *
 * 为什么不把心跳也改成 `app_closed` 那种总量：`app_closed` 的总量是**文档定死的**
 * （L686「本次运行时长」），改它就是改文档。两个事件各自守住自己的出处。
 *
 * ## ⭐⭐ 退出时**补最后一跳**，让「心跳之和 == 总时长」从推测变成恒等式
 *
 * 不补的话：最后一跳之后到关窗那段（最多一个间隔）只存在 `app_closed` 里，
 * ⇒ 按天求和心跳的得到的总比 `app_closed` 小，**差多少取决于关窗时机**。
 * 这种「永远对不上账」的数字会一直被人拿来互相质疑（“你算多了”“你算少了”），
 * 而谁都拿不出证据。
 *
 * ⇒ `stop()` 里先补齐尾跳再报 `app_closed`。代价是每次运行**多一条事件**，
 * 换来的是一条可以被断言的不变式：
 *
 * ```
 * sum(heartbeat.duration_sec) === app_closed.duration_sec
 * ```
 *
 * （跨天也一样：尾巴归在关窗那一刻所属的那天，而不是凭空蒸发。）
 *
 * ## 红线：这里不碰任何用户内容
 *
 * 三个事件加起来只有 `duration_sec` 一个字段，连窗口标题、agent 名、模型名都没有
 * （`docs/telemetry.md` §2：只报元数据）。
 */

import type { Props } from "./types";

/**
 * 心跳间隔：**1 小时**（ten 在 #1292 里倾向的值，默认照办）。
 *
 * ## 为什么不是更密 / 更疏
 *
 * - 更密（如 5 分钟）：DAU 的精度不需要 —— 一天最多多 12 倍事件量，换不来新信息
 * - 更疏（如 6 小时）：**跨天的边界会漏**。留一整夜开着机、第二天早上才关的用户，
 *   6 小时可能正好跨过零点 ⇒ 那天被判成「没人用」，正是要消灭的盲区
 *
 * 1 小时 ⇒ 一天最多 24 条/台，量级可以忽略（对比 2137 次 LLM 调用）。
 */
export const HEARTBEAT_INTERVAL_MS = 60 * 60 * 1000;

/** 生命周期事件名 —— 集中一处，免得三处字符串各写各的 */
export const APP_STARTED = "app_started";
export const HEARTBEAT = "heartbeat";
export const APP_CLOSED = "app_closed";

/**
 * 注入的依赖。
 *
 * ⚠️ `report` / `now` / `setTimer` **全部注入**，不在里面直接调 `Date.now()` /
 * `setInterval()`：那样就只能等真时间过去才测得到心跳。
 */
export type LifecycleDeps = {
  /** 统一出口（`reporter.report`）—— 这里不管 install_id / 环境字段，那在 `report.ts` */
  report: (name: string, props?: Props) => void;
  /** 毫秒时钟 */
  now: () => number;
  /** 起一个周期定时器（真环境是 `setInterval`） */
  setTimer: (fn: () => void, ms: number) => unknown;
  /** 停掉定时器（真环境是 `clearInterval`） */
  clearTimer: (handle: unknown) => void;
  /** 心跳间隔，默认 {@link HEARTBEAT_INTERVAL_MS}（测试传小值） */
  intervalMs?: number;
};

export type Lifecycle = {
  /** 报 `app_started` 并起心跳定时器。**幂等**：重复调用不重复报。 */
  start: () => void;
  /** 手动打一跳（定时器回调；测试里直接调，不用等时钟） */
  beat: () => void;
  /**
   * 报 `app_closed` 并停表。**幂等** —— 见下面「为什么必须幂等」。
   */
  stop: () => void;
  /** 自启动以来的秒数（调试 / 断言用；没 start 过返回 0） */
  durationSec: () => number;
};

/**
 * 造一个生命周期跟踪器。
 *
 * ## 为什么 `start` / `stop` 都必须幂等
 *
 * | 场景 | 不幂等会怎样 |
 * |---|---|
 * | `pagehide` + `beforeunload` 都会在关窗时触发 | **两条 `app_closed`** ⇒ 时长翻倍，DAU 不受影响但时长统计直接错 |
 * | 登录成功 / 退出登录会卸载再挂载 `App` | 两次 `app_started` ⇒ 同一进程被算成两次启动 |
 * | 定时器回调与卸载撞在同一毫秒 | `stop` 之后那一跳还报到 | `beat` 里 `stopped` 挡掉 |
 *
 * ⇒ 状态只有「没开始 / 跑着 / 停了」三态，**所有函数都先看状态**。
 *
 * ⚠️ 没 `start` 过就 `stop`：**什么都不报**（不补一条假的 `app_closed`）。
 * 外部浏览器 viewer 窗口就走这条路 —— 它没有 `start`，也就不该有 `app_closed`。
 */
export function createLifecycle(deps: LifecycleDeps): Lifecycle {
  const { report, now, setTimer, clearTimer, intervalMs = HEARTBEAT_INTERVAL_MS } = deps;

  /** 启动时刻（ms）；`null` = 还没 start */
  let startedAt: number | null = null;
  /** 上一跳的时刻（ms）—— 增量从这里算 */
  let lastBeatAt = 0;
  /** 定时器句柄（`stop` 要能收掉它，否则卸载后还在报） */
  let timer: unknown = null;
  /** 已经停过了 —— `stop` / `beat` 的幂等闸 */
  let stopped = false;

  function start(): void {
    if (startedAt !== null) return;
    startedAt = now();
    lastBeatAt = startedAt;
    // ⚠️ 先报再起定时器：起定时器抛错（极端环境）不该让启动事件丢
    report(APP_STARTED);
    timer = setTimer(beat, intervalMs);
  }

  function beat(): void {
    if (startedAt === null || stopped) return;
    flushBeat();
  }

  /**
   * 把「距上一跳的增量」报出去。
   *
   * ⚠️ **不看 `stopped`** —— `stop()` 要用它补最后一跳（见文件头「恒等式」那段）。
   * 增量为 0（同一毫秒 / 假时钟没动）就不发：报一条 `duration_sec: 0` 只会污染求和。
   */
  function flushBeat(): void {
    const at = now();
    const delta = secsBetween(lastBeatAt, at);
    if (delta <= 0) return;
    report(HEARTBEAT, { duration_sec: delta });
    lastBeatAt = at;
  }

  function stop(): void {
    if (stopped || startedAt === null) return;
    stopped = true;
    if (timer !== null) {
      clearTimer(timer);
      timer = null;
    }
    // ⭐ 先补尾跳再报退出 —— 顺序重要：恒等式要求尾巴算在心跳里
    flushBeat();
    report(APP_CLOSED, { duration_sec: secsBetween(startedAt, now()) });
  }

  function durationSec(): number {
    return startedAt === null ? 0 : secsBetween(startedAt, now());
  }

  return { start, beat, stop, durationSec };
}

/**
 * 两个毫秒时刻之间的**整秒数**，负数钳到 0。
 *
 * ⚠️ 用 `round` 而不是 `floor`：心跳每跳恰好 3600.0s，浮点误差会变成 3599
 * （`round` 吸收 ±0.5s 的抖动）。反过来，用户改系统时间导致 `now` 往回跳时，
 * 钳到 0 比报负数好 —— 负时长会让求和出现「总时长比运行时长还短」。
 */
function secsBetween(from: number, to: number): number {
  return Math.max(0, Math.round((to - from) / 1000));
}

/**
 * 只用到 `addEventListener` / `removeEventListener` 的形状。
 *
 * 刻意**不写 `Window`**：那样就只能在浏览器里构造测试。注入这个窄类型，
 * 测试里给个假对象即可（同 `install-id.ts` 的 `IdStorage`）。
 */
export type PageLike = {
  addEventListener: (type: string, fn: () => void) => void;
  removeEventListener: (type: string, fn: () => void) => void;
};

/**
 * 页面卸载时该听哪两个事件。
 *
 * | 事件 | 为什么留着 |
 * |---|---|
 * | `pagehide` | Chromium（WebView2）关窗时**一定**发；进 bfcache 也发 |
 * | `beforeunload` | 老路径 / 异常关窗时的兜底 |
 *
 * ⚠️ **不监听 `visibilitychange`**：最小化和切 tab 都会让页面变 `hidden`，
 * 那不是「关了」。把它当退出会凭空砍掉一截时长。
 */
export const EXIT_EVENTS = ["pagehide", "beforeunload"] as const;

/**
 * 把 `stop` 挂到页面卸载钩子上，返回解绑函数。
 *
 * ⚠️ 两个事件都会调 `stop`，靠 `createLifecycle` 的幂等闸吸收
 * （**不是**在这里做「只跑一次」的标记 —— 两个地方各管一次就成两份真相）。
 *
 * @returns 解绑函数（组件卸载 / 热更时用）
 */
export function bindExit(page: PageLike, stop: () => void): () => void {
  const onExit = () => stop();
  for (const type of EXIT_EVENTS) page.addEventListener(type, onExit);
  return () => {
    for (const type of EXIT_EVENTS) page.removeEventListener(type, onExit);
  };
}
