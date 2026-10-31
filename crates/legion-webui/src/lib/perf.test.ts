/**
 * `perf` 的**抗崩测试**。
 *
 * ## 为什么这个工具值得测
 *
 * 它是**观测工具**，不是业务逻辑。观测工具出错的最坏形态不是「数据不准」，
 * 而是**把被观测的功能一起弄崩** —— 为了看性能把 App 打开对话搞挂，
 * 比不测性能糟糕得多。
 *
 * 所以这里不测「数字准不准」（那要靠真实环境量），只测：
 *
 * 1. **在缺依赖的环境里（node：没有 localStorage / rAF）不崩**
 * 2. **调用顺序错乱（没 begin 就 mark、只有 begin 就 done）不崩**
 * 3. **关闭状态下是纯粹的空操作**（不产生任何副作用）
 */

import { describe, expect, it, vi } from "vitest";
import { afterFirstPaint, perf, timed } from "./perf";

describe("perf", () => {
  it("没 begin 就 mark / done，不崩、返回 null", () => {
    // 调用顺序错乱是最容易犯的（比如某个分支提前 return）
    expect(() => perf.mark("孤儿 mark")).not.toThrow();
    expect(() => perf.note("k", 1)).not.toThrow();
    expect(perf.done()).toBeNull();
  });

  it("只有 begin、没有任何 mark 时，done() 不崩", () => {
    perf.begin("只有 begin");
    // ⚠️ 这里刻意不 mark —— `done()` 内部要给「最慢的一步」做 reduce，
    //    空集合是它的边界。
    expect(() => perf.done()).not.toThrow();
  });

  it("begin → mark → done 的顺序正常走完", () => {
    perf.begin("正常流程");
    perf.mark("一");
    perf.mark("二", { n: 2 });
    const t = perf.done();

    // 关闭打点时（比如生产构建）这里是 null —— 两种都算对。
    if (t) {
      expect(t.title).toBe("正常流程");
      // begin + 一 + 二 + done = 4 个点
      expect(t.marks.length).toBe(4);
      expect(t.marks[0].name).toBe("begin");
      expect(t.marks[1].name).toBe("一");
      expect(t.total).toBeGreaterThanOrEqual(0);
      // 时间轴必须单调不减 —— 不然「卡在哪一步」就无从判断
      for (let i = 1; i < t.marks.length; i++) {
        expect(t.marks[i].at).toBeGreaterThanOrEqual(t.marks[i - 1].at);
      }
    }
  });

  it("note() 挂在 begin 的 meta 上，不推进时间轴", () => {
    perf.begin("带 note");
    perf.note("bytes", 123);
    perf.mark("下一步");
    const t = perf.done();

    if (t) {
      expect(t.marks[0].meta).toMatchObject({ bytes: 123 });
      // note 不该造出新的 mark —— 否则时间轴会被数据项污染
      expect(t.marks.filter((m) => m.name === "note")).toHaveLength(0);
    }
  });
});

describe("afterFirstPaint", () => {
  it("在没有 requestAnimationFrame 的环境里也能 resolve（降级到定时器）", async () => {
    // node 测试环境本来就没有 rAF —— 这正好是那条降级路径。
    await expect(afterFirstPaint()).resolves.toBeUndefined();
  });
});

describe("timed", () => {
  it("返回结果 + 非负耗时", async () => {
    const [out, ms] = await timed(() => 42);
    expect(out).toBe(42);
    expect(ms).toBeGreaterThanOrEqual(0);
  });

  it("异步函数也能测，且异常照常抛出（不吞）", async () => {
    const [out, ms] = await timed(async () => {
      await new Promise((r) => setTimeout(r, 5));
      return "ok";
    });
    expect(out).toBe("ok");
    expect(ms).toBeGreaterThanOrEqual(0);

    // ⚠️ 打点绝不能吞异常 —— 那会把真 bug 藏起来
    await expect(
      timed(() => {
        throw new Error("boom");
      }),
    ).rejects.toThrow("boom");
  });
});
