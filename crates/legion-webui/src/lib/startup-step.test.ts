import { describe, it, expect, vi } from "vitest";
import { startupStep } from "./startup-step";

/**
 * 这组测试锁的是一条**行为性质**：启动链里一步失败，不该拖垮后续。
 *
 * 为什么值得单独测：这类代码写错的表现不是崩溃，是「界面白屏 / 消息不刷新，
 * 但控制台没有一句能看懂的话」。没有测试，回归时肉眼看不出来。
 */
describe("startupStep", () => {
  it("正常时把结果跑出来、不报告", async () => {
    const onError = vi.fn();
    let ran = false;

    await startupStep(
      "扫目录",
      async () => {
        ran = true;
      },
      onError,
    );

    expect(ran).toBe(true);
    expect(onError).not.toHaveBeenCalled();
  });

  // ⭐ 核心断言：**失败不抛**
  // 抛出去就是 Uncaught (in promise)，onMount 里没人接得住
  it("失败时**不抛**（否则就是 Uncaught in promise）", async () => {
    const onError = vi.fn();

    await expect(
      startupStep(
        "订阅 agent:stream",
        async () => {
          throw new Error("IPC 断了");
        },
        onError,
      ),
    ).resolves.toBeUndefined();
  });

  it("失败时报告里带**步骤名**和原始错误（排查要能回答「哪一步」）", async () => {
    const onError = vi.fn();
    const boom = new Error("IPC 断了");

    await startupStep(
      "订阅 murmur",
      async () => {
        throw boom;
      },
      onError,
    );

    expect(onError).toHaveBeenCalledTimes(1);
    const [message, error] = onError.mock.calls[0];
    expect(message).toContain("订阅 murmur");
    expect(error).toBe(boom);
  });

  // ⭐ 这条才是「不拖垮整条链」的实证 —— 不是只看一步不抛
  it("前一步失败后，后续步骤**照常执行**", async () => {
    const onError = vi.fn();
    const order: string[] = [];

    const steps: Array<[string, () => Promise<unknown>]> = [
      ["订阅 agent:stream", async () => { order.push("chat"); throw new Error("挂了"); }],
      ["订阅 murmur", async () => { order.push("murmur"); }],
      ["拉取历史", async () => { order.push("history"); }],
    ];

    for (const [what, run] of steps) await startupStep(what, run, onError);

    expect(order).toEqual(["chat", "murmur", "history"]);
    expect(onError).toHaveBeenCalledTimes(1);
  });

  it("同步抛错（不是 rejected promise）也接得住", async () => {
    const onError = vi.fn();

    await expect(
      startupStep(
        "接线事件总线",
        () => {
          throw new Error("同步炸了");
        },
        onError,
      ),
    ).resolves.toBeUndefined();
    expect(onError).toHaveBeenCalledTimes(1);
  });
});
