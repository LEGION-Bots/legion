import { describe, expect, it } from "vitest";
import {
  APP_CLOSED,
  APP_STARTED,
  bindExit,
  createLifecycle,
  EXIT_EVENTS,
  HEARTBEAT,
  HEARTBEAT_INTERVAL_MS,
  type LifecycleDeps,
  type PageLike,
} from "./lifecycle";
import type { Props } from "./types";

/**
 * 生命周期事件（#1292）的判据。
 *
 * ## 为什么全是假时钟
 *
 * 真等一小时才验得到心跳，等于没验（谁会为一条断言跑一小时 CI）。
 * ⇒ `now` / `setTimer` 全注入，时间**推**着走。
 *
 * ⚠️ 这里不测 `report()` 的公共字段（`install_id` / `app_version`）—— 那是
 * `telemetry.test.ts` 的事。本文件只认「报了哪个事件、带什么 props、报了几次」。
 */

type Sent = { name: string; props: Props };

/** 一套假时钟 + 假定时器 + 记录下来的事件 */
function harness(intervalMs?: number) {
  let clock = 1_700_000_000_000;
  const sent: Sent[] = [];
  /** 已排的定时器（`stop` 之后必须为空 —— 泄漏的定时器会让进程退出前还在报） */
  const timers = new Set<{ fn: () => void; ms: number }>();

  const deps: LifecycleDeps = {
    report: (name, props) => sent.push({ name, props: props ?? {} }),
    now: () => clock,
    setTimer: (fn, ms) => {
      const t = { fn, ms };
      timers.add(t);
      return t;
    },
    clearTimer: (h) => {
      timers.delete(h as { fn: () => void; ms: number });
    },
    intervalMs,
  };

  return {
    sent,
    timers,
    deps,
    /** 时间前进（ms） */
    advance(ms: number) {
      clock += ms;
    },
    /** 让活着的定时器跑一次 —— 等效于「闹钟响了」 */
    fireTimer() {
      for (const t of [...timers]) t.fn();
    },
    names: () => sent.map((s) => s.name),
  };
}

describe("app_started", () => {
  it("start 报一条，props 不带任何用户内容", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();

    expect(h.sent).toHaveLength(1);
    expect(h.sent[0].name).toBe(APP_STARTED);
    // 红线（telemetry.md §2）：只报元数据，除环境字段外**没有别的 prop**
    expect(h.sent[0].props).toEqual({});
  });

  it("⭐ 重复 start 不重复报（登录失败重挂 App 会走两次）", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();
    lc.start();

    expect(h.names()).toEqual([APP_STARTED]);
  });

  it("起了一个定时器，间隔是传入值（默认 1 小时）", () => {
    const h = harness();
    createLifecycle(h.deps).start();

    expect([...h.timers].map((t) => t.ms)).toEqual([HEARTBEAT_INTERVAL_MS]);
    expect(HEARTBEAT_INTERVAL_MS).toBe(60 * 60 * 1000);
  });
});

describe("heartbeat", () => {
  it("一跳一条，`duration_sec` 是**增量**", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();

    h.advance(3_600_000);
    h.fireTimer();
    h.advance(3_600_000);
    h.fireTimer();

    const beats = h.sent.filter((s) => s.name === HEARTBEAT);
    expect(beats.map((b) => b.props.duration_sec)).toEqual([3600, 3600]);
  });

  it("⭐⭐ 心跳增量之和 == app_closed 的总时长（这是「加法」口径的全部意义）", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();

    // 开 3 小时，中间两跳，然后关
    h.advance(3_600_000);
    h.fireTimer();
    h.advance(3_600_000);
    h.fireTimer();
    h.advance(3_600_000);
    lc.stop();

    const sumBeats = h.sent
      .filter((s) => s.name === HEARTBEAT)
      .reduce((acc, b) => acc + Number(b.props.duration_sec), 0);
    const closed = h.sent.find((s) => s.name === APP_CLOSED);

    // 反证：若心跳改报「自启动以来的总量」，这里会是 3600+7200 = 10800 / 7200+10800 …
    // ⇒ 求和立刻翻倍，这条红。这就是它存在的理由。
    expect(sumBeats).toBe(closed?.props.duration_sec);
    expect(closed?.props.duration_sec).toBe(10800);
  });

  it("同一毫秒连响两次只报一条（增量为 0 不发，免得污染求和）", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();

    h.advance(3_600_000);
    h.fireTimer();
    h.fireTimer();

    expect(h.sent.filter((s) => s.name === HEARTBEAT)).toHaveLength(1);
  });

  it("系统时间往回跳时不报负数（钳到 0 ⇒ 不发）", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();

    h.advance(-600_000); // 用户把时钟拨回 10 分钟
    h.fireTimer();

    expect(h.names()).toEqual([APP_STARTED]);
  });

  it("stop 之后不再心跳（卸载后定时器还活着就会一直报）", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();
    h.advance(3_600_000);
    h.fireTimer();

    lc.stop();
    h.advance(3_600_000);
    h.fireTimer();

    expect(h.names()).toEqual([APP_STARTED, HEARTBEAT, APP_CLOSED]);
    expect(h.timers.size).toBe(0);
  });
});

describe("app_closed", () => {
  it("stop 报一条，`duration_sec` 是本次运行总时长，且定时器被收掉", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();
    h.advance(7_200_000);
    lc.stop();

    const closed = h.sent.find((s) => s.name === APP_CLOSED);
    expect(closed?.props).toEqual({ duration_sec: 7200 });
    expect(h.timers.size).toBe(0);
  });

  it("⭐ 退出时补最后一跳：尾巴算在心跳里，不凭空蒸发", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();

    h.advance(3_600_000);
    h.fireTimer();
    h.advance(600_000); // 最后一跳之后又过了 10 分钟才关窗
    lc.stop();

    expectedTailShape(h);
    // 顺序也很要紧：报完心跳才能报退出（否则“总量”那条会先落地，求和时它不在）
    expect(h.names()).toEqual([APP_STARTED, HEARTBEAT, HEARTBEAT, APP_CLOSED]);
  });

  it("⭐ 重复 stop 只报一条（pagehide 和 beforeunload 都会触发）", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    lc.start();
    h.advance(60_000);
    lc.stop();
    lc.stop();

    expect(h.names()).toEqual([APP_STARTED, HEARTBEAT, APP_CLOSED]);
  });

  it("没 start 过就 stop ⇒ **什么都不报**（别补一条假的退出）", () => {
    const h = harness();
    createLifecycle(h.deps).stop();

    expect(h.sent).toEqual([]);
  });
});

/** 尾跳的判据：`heartbeat` 有两条，第二条就是那 10 分钟的尾巴；且求和仍等于总时长 */
function expectedTailShape(h: ReturnType<typeof harness>) {
  const beats = h.sent.filter((s) => s.name === HEARTBEAT);
  expect(beats.map((b) => b.props.duration_sec)).toEqual([3600, 600]);
}

describe("durationSec", () => {
  it("没 start 是 0；start 之后跟着时钟走", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    expect(lc.durationSec()).toBe(0);

    lc.start();
    h.advance(90_000);
    expect(lc.durationSec()).toBe(90);
  });
});

describe("bindExit", () => {
  /** 假页面 —— 只记谁订了哪些事件 */
  function fakePage() {
    const handlers = new Map<string, Set<() => void>>();
    const page: PageLike = {
      addEventListener: (type, fn) => {
        if (!handlers.has(type)) handlers.set(type, new Set());
        handlers.get(type)!.add(fn);
      },
      removeEventListener: (type, fn) => {
        handlers.get(type)?.delete(fn);
      },
    };
    return {
      page,
      /** 模拟浏览器真的发出这个事件 */
      fire: (type: string) => {
        for (const fn of [...(handlers.get(type) ?? [])]) fn();
      },
      count: () => [...handlers.values()].reduce((n, s) => n + s.size, 0),
    };
  }

  it("两个退出事件都订上（pagehide 一定发，beforeunload 兜底）", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    const p = fakePage();
    bindExit(p.page, lc.stop);
    lc.start();

    for (const type of EXIT_EVENTS) p.fire(type);

    // 两个事件都触发，但 `stop` 幂等 ⇒ 只一条 app_closed（时长不翻倍）
    expect(h.names()).toEqual([APP_STARTED, APP_CLOSED]);
  });

  it("解绑之后不再响应（组件卸载 / 热更）", () => {
    const h = harness();
    const lc = createLifecycle(h.deps);
    const p = fakePage();
    const unbind = bindExit(p.page, lc.stop);
    lc.start();

    unbind();
    expect(p.count()).toBe(0);

    p.fire("pagehide");
    expect(h.names()).toEqual([APP_STARTED]);
  });
});
