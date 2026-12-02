/**
 * **心跳（自动检查循环）** 和 **角标接线** 的测试。
 *
 * ## 为什么测 store 不测组件
 *
 * 定时器在 `App.svelte` 的 `onMount` 里只是接线，逻辑全在
 * `store.svelte.ts` 的 `startAutoCheckLoop()`。这仓库没有组件级测试基建
 * （`vitest` 只跑 `src/**\/*.test.ts`，没有 testing-library），
 * **组件里的定时器钉不住** —— 所以跟 `mcp/store-polling.test.ts` 一样，
 * 把循环抽成 store 的方法，这里用假定时器跑。
 *
 * ## 这里钉的是哪几类**静默**错
 *
 * | 错法 | 症状 | 对应用例 |
 * |---|---|---|
 * | tick 间隔写成 == 检查间隔 | 「30 分钟」实际变成 60 分钟，不报错 | 「30 分钟到点」 |
 * | tick 里直接发请求 | 一天 288 次 × N 用户，把分发点打成攻击 | 「5 分钟 tick 不发请求」 |
 * | `discard()` 顺手清掉「知道有新版本」 | 用户点「以后再说」后角标灭，彻底不知道新版还在 | 「discard 之后角标仍亮」 |
 * | 装上新版后不清 `dismissedVersion` | 角标永远亮（假提醒，比不提醒更坏） | 「up-to-date 熄灯」 |
 *
 * ⚠️ 老实说一句：这些用例是**对着新实现**写的。红是谁给的？不是「在旧代码上跑红」
 * 给的（旧代码只有一次性 `setTimeout`，跑不出循环），而是**变异注入**给的 ——
 * 四个变异各自红在自己那条上，记录在 PR body 里。
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  /** 每次 IPC 命令名，按调用顺序 */
  calls: [] as string[],
  /** `updateCheck` 要返回的内容（每个用例自己摆） */
  checkResult: null as unknown,
  /** 内存版 localStorage —— node 环境没有真的 */
  storage: new Map<string, string>(),
}));

vi.mock("$lib/ipc", () => ({
  // ⚠️ 必须为 true：store 里 `const supported = isTauri`，false 时
  //    `startAutoCheckLoop()` 直接返回 noop，整个测试就没对象可测了。
  isTauri: true,
  ipc: {
    call: async (cmd: string) => {
      h.calls.push(cmd);
      if (cmd === "updateCheck") return h.checkResult;
      return {};
    },
    listen: async () => () => {},
  },
}));

import { createUpdateStore } from "./store.svelte";

const LAST_AUTO_KEY = "legion.update.lastAutoCheckAt";
const DISMISSED_KEY = "legion.update.dismissedVersion";

const checkCalls = () => h.calls.filter((c) => c === "updateCheck").length;

const SEC = 1000;
const MIN = 60 * SEC;

beforeEach(() => {
  vi.useFakeTimers();
  h.calls.length = 0;
  h.storage.clear();
  h.checkResult = { kind: "up_to_date", current: "0.6.5" };

  // node 环境没有 localStorage；`globalThis` 上加一个内存版，
  // 让 store 里那套 read/write 走真路径（而不是被 try/catch 吞成 null）。
  (globalThis as unknown as { localStorage: Storage }).localStorage = {
    getItem: (k: string) => h.storage.get(k) ?? null,
    setItem: (k: string, v: string) => void h.storage.set(k, v),
    removeItem: (k: string) => void h.storage.delete(k),
    clear: () => h.storage.clear(),
    key: () => null,
    get length() {
      return h.storage.size;
    },
  } as Storage;
});

afterEach(() => {
  vi.useRealTimers();
  delete (globalThis as unknown as { localStorage?: Storage }).localStorage;
});

describe("startAutoCheckLoop —— 心跳", () => {
  it("启动后 8 秒首查一次（不是立刻）", async () => {
    const store = createUpdateStore();
    const stop = store.startAutoCheckLoop();

    await vi.advanceTimersByTimeAsync(8 * SEC - 1);
    expect(checkCalls()).toBe(0);

    await vi.advanceTimersByTimeAsync(1);
    expect(checkCalls()).toBe(1);

    stop();
  });

  /**
   * ⭐ 这条守的是「tick 别发请求」。
   * tick 只读一次 localStorage；没到 30 分钟就该**什么都不做**。
   */
  it("⭐ 5 分钟 tick 一次，但**不发请求**（tick ≠ 真检查）", async () => {
    const store = createUpdateStore();
    const stop = store.startAutoCheckLoop();

    await vi.advanceTimersByTimeAsync(8 * SEC);
    expect(checkCalls()).toBe(1);

    // 走两个 tick（10 分钟），不该有新的请求
    await vi.advanceTimersByTimeAsync(5 * MIN);
    expect(checkCalls()).toBe(1);
    await vi.advanceTimersByTimeAsync(5 * MIN);
    expect(checkCalls()).toBe(1);

    stop();
  });

  /**
   * ⭐ **用户要验的就是这一条**：装上新版之后不用重启，30 分钟真的再看一次。
   *
   * ⚠️ 时间点要算准，别写成「30 分钟一到就查」：
   *   - 首查在 t=8s，写戳 ≈ 8s；
   *   - 30 分钟那个 tick 在 t=30min，此时差值 = 30min − 8s < 30min ⇒ **跳过**；
   *   - 真正查第二次是 t=35min 那个 tick。
   *
   * 这 8 秒的落差点恰好也是判据：**tick 间隔如果被写成 30 分钟**，
   * 那么 t=35min 根本没有 tick ⇒ 本用例红（实际间隔变成 60 分钟）。
   */
  it("⭐ 30 分钟后真的再查一次（落点 35 分钟那个 tick）", async () => {
    const store = createUpdateStore();
    const stop = store.startAutoCheckLoop();

    await vi.advanceTimersByTimeAsync(8 * SEC);
    expect(checkCalls()).toBe(1);

    // 走到 t=30min：差 29m52s，还不到
    await vi.advanceTimersByTimeAsync(30 * MIN - 8 * SEC);
    expect(checkCalls()).toBe(1);

    // 再走 5 分钟（到 t=35min 那个 tick）⇒ 查第二次
    await vi.advanceTimersByTimeAsync(5 * MIN);
    expect(checkCalls()).toBe(2);

    // 再一轮：t=65min 那个 tick ⇒ 第三次
    await vi.advanceTimersByTimeAsync(30 * MIN);
    expect(checkCalls()).toBe(3);

    stop();
  });

  it("stop() 之后不再查（否则组件重挂会堆出第二个循环）", async () => {
    const store = createUpdateStore();
    const stop = store.startAutoCheckLoop();

    await vi.advanceTimersByTimeAsync(8 * SEC);
    expect(checkCalls()).toBe(1);

    stop();
    await vi.advanceTimersByTimeAsync(3 * 60 * MIN);
    expect(checkCalls()).toBe(1);
  });

  it("上一轮检查还没过 30 分钟（localStorage 里有戳）⇒ 心跳不查", async () => {
    // 假装 10 分钟前刚查过
    h.storage.set(LAST_AUTO_KEY, String(Date.now() - 10 * MIN));
    const store = createUpdateStore();
    const stop = store.startAutoCheckLoop();

    await vi.advanceTimersByTimeAsync(8 * SEC);
    expect(checkCalls()).toBe(0);

    stop();
  });
});

describe("角标接线（hasPendingUpdate 跟 state 一起维护）", () => {
  it("查到新版本 ⇒ 亮", async () => {
    h.checkResult = {
      kind: "available",
      current: "0.6.5",
      version: "0.6.6",
      date: null,
      notes: null,
    };
    const store = createUpdateStore();
    await store.check(true);
    expect(store.hasPendingUpdate).toBe(true);
  });

  /**
   * ⭐ 这条就是「以后再说」之后的那个洞：
   * `discard()` 把 state 清成 idle，但角标必须**继续亮**。
   * 否则 30 分钟后自动检查发现 `dismissed === version` ⇒ 不弹窗，
   * 相位又回到 idle ⇒ 用户彻底不知道新版还在。
   */
  it("⭐ 「以后再说」之后：state 回到 idle，但角标**仍然亮**", async () => {
    h.checkResult = {
      kind: "available",
      current: "0.6.5",
      version: "0.6.6",
      date: null,
      notes: null,
    };
    const store = createUpdateStore();
    await store.check(true);
    expect(store.hasPendingUpdate).toBe(true);

    await store.discard();
    expect(store.state.phase).toBe("idle");
    expect(h.storage.get(DISMISSED_KEY)).toBe("0.6.6"); // 「以后再说」记下来了
    expect(store.hasPendingUpdate).toBe(true); // ← 角标不灭
  });

  it("⭐ 装上新版后查成 up-to-date ⇒ 角标灭，且 dismissedVersion 被清", async () => {
    h.storage.set(DISMISSED_KEY, "0.6.6");
    h.checkResult = { kind: "up_to_date", current: "0.6.6" };

    const store = createUpdateStore();
    await store.check(true);

    expect(store.hasPendingUpdate).toBe(false);
    expect(h.storage.has(DISMISSED_KEY)).toBe(false);
  });

  it("一开始什么都没查过 ⇒ 不亮（不冒充有事发生）", () => {
    const store = createUpdateStore();
    expect(store.hasPendingUpdate).toBe(false);
  });
});
