import { describe, expect, it } from "vitest";
import {
  QUOTA_LOW_RATIO,
  SIGNED_OUT,
  ageBucket,
  formatCredits,
  llmAuthAction,
  forAgent,
  quotaLevel,
  quotaRatio,
  shouldWarnQuota,
  type AccountInfo,
} from "./model";

/** 造一个"已登录、正常"的账户，按需覆盖字段 */
function acct(over: Partial<AccountInfo> = {}): AccountInfo {
  return {
    signedIn: true,
    name: "煊",
    email: "xuan@tachikoma.local",
    provider: "GitHub",
    balance: 12480,
    usedToday: 1240,
    usedThisMonth: 2520,
    monthlyQuota: 5000,
    deviceCount: 3,
    ...over,
  };
}

describe("quotaRatio —— 本月用了多少", () => {
  it("正常算比例", () => {
    expect(quotaRatio(acct())).toBeCloseTo(0.504, 3);
  });

  it("没有额度上限时给 null，不是 0", () => {
    expect(quotaRatio(acct({ monthlyQuota: null }))).toBeNull();
  });

  it("没有用量时给 null", () => {
    expect(quotaRatio(acct({ usedThisMonth: null }))).toBeNull();
  });

  it("额度为 0 时给 null（不能除零）", () => {
    expect(quotaRatio(acct({ monthlyQuota: 0 }))).toBeNull();
  });

  it("超额时不画出界（封顶 100%）", () => {
    expect(quotaRatio(acct({ monthlyQuota: 1000, usedThisMonth: 1500 }))).toBe(1);
  });
});

describe("quotaLevel —— 三态判定", () => {
  it("未登录 → unknown（不是 ok，也不是 out）", () => {
    expect(quotaLevel(SIGNED_OUT)).toBe("unknown");
  });

  it("正常 → ok", () => {
    expect(quotaLevel(acct())).toBe("ok");
  });

  it("比例到阈值 → low", () => {
    const a = acct({ usedThisMonth: 4600, monthlyQuota: 5000 });
    expect(quotaRatio(a)!).toBeGreaterThanOrEqual(QUOTA_LOW_RATIO);
    expect(quotaLevel(a)).toBe("low");
  });

  it("比例刚好到 1 → out", () => {
    expect(quotaLevel(acct({ usedThisMonth: 5000, monthlyQuota: 5000 }))).toBe("out");
  });

  it("余额归零 → out（哪怕本月还没用满）", () => {
    expect(quotaLevel(acct({ balance: 0 }))).toBe("out");
  });

  it("余额为负（欠费）也算 out", () => {
    expect(quotaLevel(acct({ balance: -50 }))).toBe("out");
  });

  it("额度信息缺失（但已登录）→ unknown，不瞎猜", () => {
    expect(quotaLevel(acct({ monthlyQuota: null }))).toBe("unknown");
  });

  it("余额 0 优先于额度信息缺失", () => {
    expect(quotaLevel(acct({ balance: 0, monthlyQuota: null }))).toBe("out");
  });
});

describe("shouldWarnQuota —— 该不该为额度打扰用户", () => {
  it("ok / unknown 都不打扰", () => {
    expect(shouldWarnQuota(acct())).toBe(false);
    expect(shouldWarnQuota(SIGNED_OUT)).toBe(false);
  });

  it("low / out 要提醒", () => {
    expect(shouldWarnQuota(acct({ usedThisMonth: 4700, monthlyQuota: 5000 }))).toBe(true);
    expect(shouldWarnQuota(acct({ balance: 0 }))).toBe(true);
  });
});

describe("formatCredits —— 千分位与占位", () => {
  it("加千分位", () => {
    expect(formatCredits(12480)).toBe("12,480");
    expect(formatCredits(320)).toBe("320");
    expect(formatCredits(0)).toBe("0");
  });

  it("null 给占位符，不冒充 0", () => {
    expect(formatCredits(null)).toBe("—");
    expect(formatCredits(null, "未登录")).toBe("未登录");
  });
});

describe("forAgent —— agent 能拿到的字段", () => {
  it("不含邮箱与设备数（隐私：agent 用不上）", () => {
    const g = forAgent(acct()) as Record<string, unknown>;
    expect(g).not.toHaveProperty("email");
    expect(g).not.toHaveProperty("deviceCount");
    expect(g).not.toHaveProperty("provider");
  });

  it("含余额 / 用量 / 额度 / 三态", () => {
    const g = forAgent(acct());
    expect(g.balance).toBe(12480);
    expect(g.usedThisMonth).toBe(2520);
    expect(g.monthlyQuota).toBe(5000);
    expect(g.quotaLevel).toBe("ok");
    expect(g.signedIn).toBe(true);
  });

  it("未登录时如实给 null，不编造", () => {
    const g = forAgent(SIGNED_OUT);
    expect(g.signedIn).toBe(false);
    expect(g.balance).toBeNull();
    expect(g.name).toBeNull();
    expect(g.quotaLevel).toBe("unknown");
  });
});

/**
 * `ageBucket` —— 给「旧余额」标注时间用（#618）。
 *
 * 为什么值得单测：它是**边界密集**的纯分档函数（1 分钟 / 1 小时 / 1 天），
 * 而调用它的界面又只在「拉取失败」时才显示 —— 平时肉眼根本看不到，
 * 回归了也不会有人发现。
 */
describe("ageBucket", () => {
  it("不到 1 分钟 = justNow", () => {
    expect(ageBucket(0)).toEqual({ kind: "justNow" });
    expect(ageBucket(59_999)).toEqual({ kind: "justNow" });
  });

  it("分钟档（1 分钟整是边界）", () => {
    expect(ageBucket(60_000)).toEqual({ kind: "minutes", n: 1 });
    expect(ageBucket(59 * 60_000)).toEqual({ kind: "minutes", n: 59 });
  });

  it("小时档（60 分钟整是边界）", () => {
    expect(ageBucket(60 * 60_000)).toEqual({ kind: "hours", n: 1 });
    expect(ageBucket(23 * 3_600_000)).toEqual({ kind: "hours", n: 23 });
  });

  it("天档（24 小时整是边界）", () => {
    expect(ageBucket(24 * 3_600_000)).toEqual({ kind: "days", n: 1 });
    expect(ageBucket(10 * 24 * 3_600_000)).toEqual({ kind: "days", n: 10 });
  });

  // ⚠️ 时钟回拨 / 脏数据不能显示成「刚刚」—— 那会把异常说成新鲜
  it("负数 / NaN / null 一律给 null（不冒充「刚刚」）", () => {
    expect(ageBucket(-1)).toBeNull();
    expect(ageBucket(Number.NaN)).toBeNull();
    expect(ageBucket(Number.POSITIVE_INFINITY)).toBeNull();
    expect(ageBucket(null)).toBeNull();
  });
});

/**
 * `llmAuthAction` —— 401 归因决定「该由谁动手」（#621）。
 *
 * ## 为什么这组测试是**安全网**而不是覆盖率
 *
 * New API 对「积分耗尽」和「令牌失效」返回**完全相同**的 401。
 * 判错方向的后果不是显示难看，是**死循环**：
 *
 * ```
 * 余额不足 → 显示「重新登录」→ 用户重登 → dgc 的 key 永不更换
 *          → 拿回同一把 → 还是 401 → 再重登 → ...
 * ```
 *
 * ⇒ 这三条断言钉死「没钱 ≠ 令牌坏」。
 */
describe("llmAuthAction", () => {
  it("⭐ 余额耗尽 → topUp（**绝不能**是 relogin）", () => {
    const a = llmAuthAction({ kind: "quota_exhausted", balance: 0 });
    expect(a).toBe("topUp");
    expect(a).not.toBe("relogin");
  });

  it("⭐ 镜像滞后 → wait（刚充值，让用户等，不是让他重登）", () => {
    const a = llmAuthAction({ kind: "mirror_lagging", remain_quota: 0 });
    expect(a).toBe("wait");
    expect(a).not.toBe("relogin");
  });

  it("令牌真无效 → relogin（只有这一种才该重登）", () => {
    expect(llmAuthAction({ kind: "key_invalid" })).toBe("relogin");
  });

  it("诊断不出来 → inspect（不给任何具体引导，别瞎指方向）", () => {
    expect(llmAuthAction({ kind: "unknown", why: "网络断了" })).toBe("inspect");
  });

  it("四种 kind 全覆盖，没有落空的分支", () => {
    const kinds = [
      llmAuthAction({ kind: "quota_exhausted", balance: 0 }),
      llmAuthAction({ kind: "mirror_lagging", remain_quota: 0 }),
      llmAuthAction({ kind: "key_invalid" }),
      llmAuthAction({ kind: "unknown", why: "x" }),
    ];
    expect(new Set(kinds).size).toBe(4);
  });
});
