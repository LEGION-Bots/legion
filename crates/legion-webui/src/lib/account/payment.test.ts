/**
 * 充值纯逻辑的单测（#655）。
 *
 * 每个用例对应一条**会让用户损失真钱或误判的**判据 —— 不是覆盖率凑数。
 */
import { describe, expect, it } from "vitest";
import {
  formatCredits,
  remainingParts,
  resultKindOf,
  hasTimezoneMarker,
  isRetryable,
  parsePaymentError,
  payErrorAction,
  payErrorMessage,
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

  it("⭐ 5xx 可重试；4xx 都不能重试，但 400 和 409 的出路不同（#1365）", () => {
    expect(
      isRetryable({ kind: "rejected", status: 503, message: "" }),
    ).toBe(true);
    expect(
      isRetryable({ kind: "rejected", status: 400, message: "" }),
    ).toBe(false);
    expect(
      payErrorAction({ kind: "rejected", status: 503, message: "" }),
    ).toBe("retry");

    // ⚠️ 400 单独一个值：它**不能重试**（同样的请求再发还是 400），
    //    但重开 dialog 重拉 `/plans` 可能换掉输入。
    //    绑的是**整个 400 类**：dgc 下单路径今天有 `UnknownPlanError`（档位不存在）
    //    + `PlanNotAvailableError`（不在本区域）两个子类，将来还可能新增。
    expect(
      payErrorAction({ kind: "rejected", status: 400, message: "" }),
    ).toBe("refreshPlans");

    // ⚠️ 409 没有出路 —— 重拉 `/plans` 返回还是那四档（`/plans` 不看运营开关），
    //    重传还是 409。把它俩合回一个 `giveUp`，那一屏就只能说一句对一边为假的话。
    expect(
      payErrorAction({ kind: "rejected", status: 409, message: "" }),
    ).toBe("giveUp");

    // 422（请求体形状不对，我们自己 bug）—— 重拉价目表更不相关
    expect(
      payErrorAction({ kind: "rejected", status: 422, message: "" }),
    ).toBe("giveUp");
  });

  /**
   * ⭐⭐ **409 = 「能力现在没开」，不是「服务端暂时不行」。**
   *
   * dgc `451f344`（2026-12-04）把运营开关关闭从 503 改成了 409
   * `CHECKOUT_DISABLED`。判据靠的**只有状态码**，不认 `code` 字段 ——
   * 但这里把生产真实响应体原样拿进来当夹具，因为下一任改中间件时
   * 最先坏的就是「body 形状变了、状态码没变」。
   *
   * ⚠️ 这条拉不住的是「有人把 409 改回 5xx」—— 那就回到「用户无限重试」
   * 的那个 bug。见 `payErrorAction` 注释。
   */
  it("409 CHECKOUT_DISABLED ⇒ 不给重试（生产原样响应）", () => {
    const prod = {
      kind: "rejected" as const,
      status: 409,
      message:
        '{"detail":"该支付方式暂未开放，开放后我们会在客户端里通知你","code":"CHECKOUT_DISABLED"}',
    };
    expect(isRetryable(prod)).toBe(false);
    expect(payErrorAction(prod)).toBe("giveUp");
    expect(payErrorMessage(prod)).toBe(
      "该支付方式暂未开放，开放后我们会在客户端里通知你",
    );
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

describe("payErrorMessage —— 服务端原话给人看", () => {
  it("⭐ FastAPI 的 `detail` 包一剥，但只剥一层", () => {
    expect(
      payErrorMessage({
        kind: "rejected",
        status: 409,
        message: '{"detail":"该支付方式暂不可用"}',
      }),
    ).toBe("该支付方式暂不可用");
  });

  it("⚠️ 剥不出来必须原样返回 —— 宁可难看，不可丢失（#640）", () => {
    // 纯文本正文
    expect(
      payErrorMessage({ kind: "rejected", status: 503, message: "upstream down" }),
    ).toBe("upstream down");
    // 是 JSON 但没有 detail
    expect(
      payErrorMessage({ kind: "rejected", status: 502, message: '{"msg":"bad gateway"}' }),
    ).toBe('{"msg":"bad gateway"}');
    // detail 不是字符串
    expect(
      payErrorMessage({ kind: "rejected", status: 400, message: '{"detail":{"why":"x"}}' }),
    ).toBe('{"detail":{"why":"x"}}');
    // 空白正文 —— 空串，不是 undefined，也不是 "null"
    expect(payErrorMessage({ kind: "rejected", status: 500, message: "   " })).toBe("");
  });

  it("网络 / 坏响应带上原始原因", () => {
    expect(payErrorMessage({ kind: "net", why: "连接超时" })).toBe("连接超时");
    expect(payErrorMessage({ kind: "bad_response", why: "不是 JSON" })).toBe("不是 JSON");
  });

  it("⚠️ 未登录 / 不支持没有「服务端原话」这回事 —— 空串，由界面自己的文案管", () => {
    expect(payErrorMessage({ kind: "not_logged_in" })).toBe("");
    expect(payErrorMessage({ kind: "unsupported" })).toBe("");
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

describe("resultKindOf —— 结果态判定（实机踩过的 bug）", () => {
  it("paid / expired / refunded / unknown 原样透传", () => {
    expect(resultKindOf({ kind: "paid" }, true)).toBe("paid");
    expect(resultKindOf({ kind: "expired" }, true)).toBe("expired");
    expect(resultKindOf({ kind: "refunded" }, true)).toBe("refunded");
    expect(resultKindOf({ kind: "unknown", raw: "held" }, true)).toBe("unknown");
  });

  it("⚠️⚠️ pending + 已停在结果态 ⇒ 必须显示「已过期」，不是「未知状态」", () => {
    // 这是那条真 bug：轮询因 expires_at 到了而停，但服务端 status 仍是 pending。
    // 直接取 status.kind 会让 pending 落进模板的 else（unknown 分支），
    // 界面显示「服务器返回了一个我们还认不出的状态（—）」—— 指错方向。
    expect(resultKindOf({ kind: "pending" }, true)).toBe("expired");
  });

  it("⚠️ pending + 还在轮询 ⇒ 仍然是 pending（不能提前说过期）", () => {
    expect(resultKindOf({ kind: "pending" }, false)).toBe("pending");
  });

  it("没有订单 ⇒ pending（不崩）", () => {
    expect(resultKindOf(null, false)).toBe("pending");
    expect(resultKindOf(null, true)).toBe("pending");
  });

  it("⭐ 结果态永远不返回 pending —— 否则模板会掉进兜底分支", () => {
    const all: Parameters<typeof resultKindOf>[0][] = [
      { kind: "paid" },
      { kind: "expired" },
      { kind: "refunded" },
      { kind: "unknown", raw: "x" },
      { kind: "pending" },
    ];
    for (const st of all) {
      const k = resultKindOf(st, true);
      expect(k, `状态 ${JSON.stringify(st)} 在结果态算出 pending`).not.toBe("pending");
    }
  });
});

describe("hasTimezoneMarker — 时间串必须带时区", () => {
  it("带 Z 的算有标记", () => {
    expect(hasTimezoneMarker("2026-11-18T10:08:10Z")).toBe(true);
    expect(hasTimezoneMarker("2026-11-18T10:08:10.509168Z")).toBe(true);
  });

  it("带偏移量的算有标记", () => {
    expect(hasTimezoneMarker("2026-11-18T10:08:10+08:00")).toBe(true);
    expect(hasTimezoneMarker("2026-11-18T10:08:10-05:00")).toBe(true);
    expect(hasTimezoneMarker("2026-11-18T10:08:10+0800")).toBe(true);
  });

  it("无标记的算没有 — 这正是那次 8 小时偏差的来源", () => {
    // dgc 修之前返回的就是这个形状：语义是 UTC，但 JS 会按本地解析
    expect(hasTimezoneMarker("2026-11-18T10:08:10.509168")).toBe(false);
    expect(hasTimezoneMarker("2026-11-18T10:08:10")).toBe(false);
  });

  it("null / 空串不算", () => {
    expect(hasTimezoneMarker(null)).toBe(false);
    expect(hasTimezoneMarker("")).toBe(false);
  });
});
