import { describe, expect, it } from "vitest";

import { pendingSecsLeft } from "./mock-adapter";

/**
 * **#1237 ⑤**：快通道里「授权剩余时间」必须**真的在减**。
 *
 * # 这条守的病
 *
 * `mock-adapter` 里那个 `expiresInSecs: 300` 原来是写死的常量 —— 轮询十次都是 300。
 * 不影响生产代码，但看的人（包括我自己）会以为「剩余时间在减」这一格验过了，
 * 其实在快通道里**永远看不出它是不是真的在减**。
 *
 * 纯函数 `pendingSecsLeft` 就是那件事的全部逻辑，所以判据只打它：
 * 不 import 整个 mock 场景、不碰 fake timers、不依赖执行速度。
 */
describe("pendingSecsLeft", () => {
  const T0 = 1_700_000_000_000;

  it("刚开始时是满额 300 秒", () => {
    expect(pendingSecsLeft(T0, T0)).toBe(300);
  });

  it("⭐ 时间走过去，剩余秒数就少下去（这就是「在减」）", () => {
    expect(pendingSecsLeft(T0, T0 + 1_000)).toBe(299);
    expect(pendingSecsLeft(T0, T0 + 2_000)).toBe(298);
    expect(pendingSecsLeft(T0, T0 + 30_000)).toBe(270);
  });

  it("不满一秒的间隔不跳数（Math.floor，不是 round）", () => {
    // 999ms 还没到 1 秒 ⇒ 不该变成 299
    expect(pendingSecsLeft(T0, T0 + 999)).toBe(300);
  });

  it("⛔ 过了 300 秒也不会变成负数", () => {
    expect(pendingSecsLeft(T0, T0 + 300_000)).toBe(0);
    expect(pendingSecsLeft(T0, T0 + 999_000)).toBe(0);
  });

  it("ttl 可以覆盖（判据用，别把 300 这个数写死在逻辑里）", () => {
    expect(pendingSecsLeft(T0, T0 + 5_000, 60)).toBe(55);
  });
});
