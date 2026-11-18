/**
 * 充值纯逻辑的单测（#655）。
 *
 * 每个用例对应一条**会让用户损失真钱或误判的**判据 —— 不是覆盖率凑数。
 */
import { describe, expect, it } from "vitest";
import {
  formatCredits,
  remainingParts,
  isRetryable,
  parsePaymentError,
  payErrorAction,
  pollDelayMs,
  remainingMs,
  samePriceUnit,
  shouldKeepPolling,
  type PaymentPlan,
} from "./payment";

const plan = (
  code: string,
  credits: number,
  amountYuan: string,
  unitPriceYuan: string,
): PaymentPlan => ({
  code,
  name: code,
  credits,
  amountCents: 0,
  amountYuan,
  unitPriceYuan,
});

describe("samePriceUnit —— 全档同价才折叠", () => {
  it("三档单价相同 → 给出统一单价", () => {
    const note = samePriceUnit([
      plan("starter", 500, "¥50", "¥0.10"),
      plan("standard", 1000, "¥100", "¥0.10"),
      plan("pro", 3000, "¥300", "¥0.10"),
    ]);
    // 逻辑只给数据；文案是 i18n 的事（t().topup.samePrice）
    expect(note).toEqual({ unit: "¥0.10" });
  });

  it("⚠️ 有差异 → null（必须逐档显示，不能折叠成一句）", () => {
    const note = samePriceUnit([
      plan("starter", 500, "¥50", "¥0.10"),
      plan("pro", 3000, "¥240", "¥0.08"), // 买多有优惠
    ]);
    expect(note).toBeNull();
  });

  it("只有一个档位 → 谈不上「相同」，返回 null", () => {
    expect(samePriceUnit([plan("only", 500, "¥50", "¥0.10")])).toBeNull();
  });

  it("空列表 → null（不崩）", () => {
    expect(samePriceUnit([])).toBeNull();
  });

  it("⚠️ 单价串缺失 → null（不拿空串冒充「相同」）", () => {
    expect(
      samePriceUnit([plan("a", 1, "¥1", ""), plan("b", 2, "¥2", "")]),
    ).toBeNull();
  });
});

describe("pollDelayMs —— 退避节奏", () => {
  it("前一分钟 2 秒一次（刚付完最重要）", () => {
    expect(pollDelayMs(0)).toBe(2000);
    expect(pollDelayMs(59_000)).toBe(2000);
  });

  it("一分钟后降到 10 秒（别打太勤）", () => {
    expect(pollDelayMs(60_000)).toBe(10_000);
    expect(pollDelayMs(29 * 60_000)).toBe(10_000);
  });

  it("⭐ 30 分钟内的总请求数远少于「2 秒 × 30 分钟」", () => {
    // 关键判据：照抄 issue 的「2 秒 / 上限 5 分钟」会既漏又浪费。
    // 这里只验节奏比：退避后单位时间请求数明显下降。
    const fast = pollDelayMs(0);
    const slow = pollDelayMs(10 * 60_000);
    expect(slow).toBeGreaterThan(fast * 3);
  });
});

describe("shouldKeepPolling —— 三条停止条件", () => {
  const now = Date.parse("2026-11-18T15:30:00+08:00");
  const iso = (offsetSec: number) =>
    new Date(now + offsetSec * 1000).toISOString();

  it("还没过期 → 继续", () => {
    expect(shouldKeepPolling(1000, iso(600), now)).toBe(true);
  });

  it("⚠️ 已过期 → 停（再查也不会变 paid）", () => {
    expect(shouldKeepPolling(1000, iso(-1), now)).toBe(false);
  });

  it("⚠️ 拿不到过期时间 → 用保守上限，绝不无限轮询", () => {
    expect(shouldKeepPolling(1000, null, now)).toBe(true);
    // 超过 30 分钟保守上限就停
    expect(shouldKeepPolling(31 * 60_000, null, now)).toBe(false);
  });

  it("⚠️ 过期时间格式不认识 → 不当作已过期（否则刚下的单立刻停）", () => {
    expect(shouldKeepPolling(1000, "不是时间", now)).toBe(true);
  });

  it("⭐ 不照抄 5 分钟上限：第 6 分钟仍在轮询（订单 30 分钟才过期）", () => {
    expect(shouldKeepPolling(6 * 60_000, iso(1400), now)).toBe(true);
  });
});

describe("remainingMs / remainingParts —— 倒计时", () => {
  const now = Date.parse("2026-11-18T15:30:00+08:00");

  it("正数剩余", () => {
    const left = remainingMs(
      new Date(now + 1692 * 1000).toISOString(),
      now,
    );
    expect(left).toBe(1692 * 1000);
    expect(remainingParts(left)).toEqual({ minutes: 28, seconds: 12 });
  });

  it("⚠️ 已过期 → null（别显示负数）", () => {
    expect(remainingMs(new Date(now - 1000).toISOString(), now)).toBeNull();
    expect(remainingParts(null)).toBeNull();
    expect(remainingParts(-5)).toBeNull();
  });

  it("不到一分钟 minutes 为 0（界面据此只说秒）", () => {
    expect(remainingParts(45_000)).toEqual({ minutes: 0, seconds: 45 });
  });
});

describe("parsePaymentError —— 兜底不许再抛", () => {
  it("正常 JSON 串能解析", () => {
    const e = parsePaymentError(
      JSON.stringify({ kind: "rejected", status: 503, message: "维护中" }),
    );
    expect(e.kind).toBe("rejected");
    if (e.kind === "rejected") expect(e.status).toBe(503);
  });

  it("⚠️ 不是 JSON → 包成 bad_response，原话留着", () => {
    const e = parsePaymentError("Command failed: something");
    expect(e.kind).toBe("bad_response");
    if (e.kind === "bad_response") {
      expect(e.why).toContain("Command failed");
    }
  });

  it("⚠️ JSON 但不是我们的形状 → 原话留着，不崩", () => {
    const e = parsePaymentError(JSON.stringify({ detail: "别的东西" }));
    expect(e.kind).toBe("bad_response");
  });

  it("null / undefined 也要给出可显示的东西", () => {
    expect(parsePaymentError(null).kind).toBe("bad_response");
    expect(parsePaymentError(undefined).kind).toBe("bad_response");
  });
});

describe("isRetryable / payErrorAction —— 能不能重试", () => {
  it("网络问题可重试", () => {
    expect(isRetryable({ kind: "net", why: "x" })).toBe(true);
    expect(payErrorAction({ kind: "net", why: "x" })).toBe("retry");
  });

  it("⭐ 5xx 可重试，4xx 不行（服务端暂时不行 vs 请求本身不对）", () => {
    expect(
      isRetryable({ kind: "rejected", status: 503, message: "" }),
    ).toBe(true);
    expect(
      isRetryable({ kind: "rejected", status: 400, message: "" }),
    ).toBe(false);
    expect(
      payErrorAction({ kind: "rejected", status: 503, message: "" }),
    ).toBe("retry");
    expect(
      payErrorAction({ kind: "rejected", status: 400, message: "" }),
    ).toBe("giveUp");
  });

  it("⚠️ 未登录不是「重试」，是「去登录」", () => {
    expect(isRetryable({ kind: "not_logged_in" })).toBe(false);
    expect(payErrorAction({ kind: "not_logged_in" })).toBe("relogin");
  });

  it("⚠️ 环境不支持不重试（重试多少次都是同一个结果）", () => {
    expect(isRetryable({ kind: "unsupported" })).toBe(false);
    expect(payErrorAction({ kind: "unsupported" })).toBe("giveUp");
  });
});

describe("formatCredits —— 千分位", () => {
  it("大数带分隔符（别让人数零）", () => {
    expect(formatCredits(1000)).toBe("1,000");
    expect(formatCredits(3000)).toBe("3,000");
  });

  it("小数原样", () => {
    expect(formatCredits(240)).toBe("240");
  });
});
