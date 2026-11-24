/**
 * ⭐ **「有调用在飞」那句话**（#858）—— 单位换算有**两份**，这里钉住它们不漂。
 *
 * ## 为什么要测一个「只是拼字符串」的函数
 *
 * `inFlight` 不是纯文案：它把毫秒换成「秒 / 分 / 时」。而项目里这条换算
 * **必然有两份实现**（zh / en 的单位词本身不同，没法共用一份）。
 * 「同一件事写两份实现，改一份必漏一份」—— 这条我踩过。
 *
 * ⇒ 判据不是「中文里有没有『秒』」，而是**两边算出来的数字序列必须一样**。
 * 那才是「语义相同」，而「看起来都有秒」会被一次改动骗过去。
 *
 * ## ⚠️ 断的是字面量，不是常量
 *
 * 这里写 `\"5 秒\"` 而不是拼一个 helper 出来 —— 拿「结果」比「生成它的函数」
 * 是自证（同 `locale-prefs.test.ts` 里那条注释）。
 */

import { describe, expect, it } from "vitest";

import { en } from "./messages/en";
import { zh } from "./messages/zh";

/** 把一段文案里的数字抠出来 —— 用来比「两种语言算的是不是一个东西」 */
function numbers(s: string): string[] {
  return s.match(/\d+/g) ?? [];
}

describe("mcp.inFlight（#858）", () => {
  it("秒级：五个秒就写五个秒", () => {
    expect(zh.mcp.inFlight(1, 5)).toContain("5 秒");
    expect(en.mcp.inFlight(1, 5)).toContain("5s");
    // ⚠️ 数字那一刻不能写成「0 分 5 秒」—— 那是把简单的东西说复杂
    expect(zh.mcp.inFlight(1, 5)).not.toContain("分");
  });

  it("跨过一分钟就换成分，而且余数不丢", () => {
    expect(zh.mcp.inFlight(1, 60)).toContain("1 分 0 秒");
    expect(zh.mcp.inFlight(1, 340)).toContain("5 分 40 秒");
    expect(en.mcp.inFlight(1, 340)).toContain("5m 40s");
  });

  it("跨过一小时就换成小时", () => {
    expect(zh.mcp.inFlight(1, 3661)).toContain("1 小时 1 分");
    expect(en.mcp.inFlight(1, 3661)).toContain("1h 1m");
  });

  it("⭐ 两份实现在同一输入下算出**同样的数字**", () => {
    // ⚠️ 反向控制的思路：如果某天真有人只改了一边（比如 zh 用 60、en 用 100），
    //    只断言「都有数字」会全绿，这个才会红。
    for (const secs of [0, 1, 59, 60, 61, 3599, 3600, 3661, 86399, 86400]) {
      expect(numbers(zh.mcp.inFlight(2, secs))).toEqual(
        numbers(en.mcp.inFlight(2, secs)),
      );
    }
  });

  it("⚠️ 边界要真的在两侧不同 —— 否则上面那条「一致」是空过", () => {
    // 这条是给上一条做的**正向控制**：证明 59/60 和 3599/3600 确实产生不同输出。
    // 不然「两份一致」也可以由「两份都永远输出同一句话」满足。
    expect(zh.mcp.inFlight(1, 59)).not.toEqual(zh.mcp.inFlight(1, 60));
    expect(zh.mcp.inFlight(1, 3599)).not.toEqual(zh.mcp.inFlight(1, 3600));
    expect(en.mcp.inFlight(1, 59)).not.toEqual(en.mcp.inFlight(1, 60));
    expect(en.mcp.inFlight(1, 3599)).not.toEqual(en.mcp.inFlight(1, 3600));
  });

  it("⚠️ 不说「卡住」—— 慢 ≠ 坏（#832）", () => {
    // 这是**产品判据**，不是文案洁癖：一个会成功的慢调用不能被这句话说成故障。
    for (const s of [zh.mcp.inFlight(1, 50), en.mcp.inFlight(1, 50)]) {
      expect(s).not.toMatch(/卡|故障|失败|stuck|failed|error/i);
    }
  });

  it("调用数要真的进去，单复数各自对", () => {
    expect(zh.mcp.inFlight(3, 5)).toContain("3 个调用在飞");
    expect(en.mcp.inFlight(3, 5)).toContain("3 calls");
    expect(en.mcp.inFlight(1, 5)).toContain("1 call ");
  });
});
