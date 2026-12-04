/**
 * ⭐ **充值下单失败那一屏的三句话不能互相打架**（#1365）。
 *
 * ## 背景：同一屏上曾经有三张嘴
 *
 * `createError` 阶段同时渲染了：
 *
 * | 来源 | 例子 |
 * |---|---|
 * | 服务端原话（`payErrorMessage`） | 「档位 starter 不在你所在的区域出售（请刷新价目表后重试）」 |
 * | `notCharged` | 「钱没有被扣，**可以稍后重试**」 |
 * | `cannotRetry` | 「重试也没用」 |
 *
 * 后两句在同一屏、说相反的事 —— 是 ten 在 #1365 里指出来的那半（他只看到
 * 服务端原话和 `cannotRetry` 打架，`notCharged` 里还藏着第三句）。
 *
 * ## 判据为什么落在这里，而不是落在一个渲染测试里
 *
 * 界面那一层没有 jsdom（仓里就没装），渲染断言跑不了。但**冲突的成因不在
 * 渲染，在文案的分工**：一句通用文案想同时对「网络抖了」「区域不对了」
 * 「收银页没开」都成立，就不可能。
 *
 * ⇒ 所以判据是**分工**，用两条否定式断言钉住：
 * 1. `notCharged` 只陈述事实，**不许带任何建议**；
 * 2. `cannotRetry` **不许承诺「等一等会好」** —— 那个承诺只对 409 成立，
 *    对 400（档位不属于本区域）等到天亮也不会好。
 *
 * ⚠️ 这两条是**底线**，不是完整规格：它们拦「重新长出第三张嘴」，
 * 拦不住「写了一句新的错话」。全文案的正误还得人读。
 */

import { describe, expect, it } from "vitest";

import { en } from "./messages/en";
import { zh } from "./messages/zh";

describe("topup 报错文案的分工（#1365）", () => {
  it("notCharged 只陈述事实 —— 不带「重试 / 稍后 / 晚点」这类建议", () => {
    // 这句话对所有错误类型都渲染（含 giveUp），带上建议就必与其中一类矛盾。
    expect(zh.topup.notCharged).not.toMatch(/重试|稍后|晚点|再试/);
    expect(en.topup.notCharged).not.toMatch(/retry|try again|later|again/i);
  });

  it("cannotRetry 不许承诺「等一等会好」", () => {
    // 400 跨区域是「客户端手里的档位表过期了」，不是「服务端忙着呢」——
    // 时间对它是无效解药，v09 之前那句「晚点再来」在骗人。
    expect(zh.topup.cannotRetry).not.toMatch(/晚点|稍后|过一会|等一会/);
    expect(en.topup.cannotRetry).not.toMatch(/later|in a while|soon/i);
  });

  it("三种结论各有一句话，且互不等同（不许悄悄合回一句）", () => {
    for (const m of [zh, en]) {
      const trio = [m.topup.canRetry, m.topup.cannotRetry, m.topup.needRelogin];
      expect(new Set(trio).size).toBe(3);
      for (const s of trio) expect(s.trim().length).toBeGreaterThan(0);
    }
  });
});
