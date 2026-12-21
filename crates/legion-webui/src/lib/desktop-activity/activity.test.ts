import { describe, expect, it } from "vitest";
import {
  activityMode,
  activityNotice,
  activityProgress,
  activitySecondsLeft,
  type ActivitySnapshot,
} from "./activity";

/**
 * 电脑操控活跃检测的纯函数（#1688）。
 *
 * 这几条管的是「两个 deadline 怎么算成画面」—— 算错不会报错，只会让条画成错的颜色。
 */

const snap = (p: Partial<ActivitySnapshot>): ActivitySnapshot => ({
  agentId: "yan",
  ttlSecs: 30,
  agentRemainingMs: 0,
  userRemainingMs: 0,
  ...p,
});

describe("activityMode", () => {
  it("两个都 0 ⇒ off", () => {
    expect(activityMode(snap({}))).toBe("off");
  });

  it("只有 agentRemaining > 0 ⇒ 蓝", () => {
    expect(activityMode(snap({ agentRemainingMs: 1000 }))).toBe("blue");
  });

  it("userRemaining > 0 ⇒ 绿，即使 agent 也还活着（绿优先）", () => {
    expect(activityMode(snap({ agentRemainingMs: 5000, userRemainingMs: 1000 }))).toBe("green");
  });
});

describe("activityProgress", () => {
  it("off ⇒ 0", () => {
    expect(activityProgress("off", 5000, 30)).toBe(0);
  });

  it("剩余 / 阈值（按毫秒）", () => {
    expect(activityProgress("blue", 15_000, 30)).toBe(0.5);
    expect(activityProgress("green", 6000, 10)).toBe(0.6);
  });

  it("超出 / 负数都被夹到 0..1（进度条宽度不能溢出）", () => {
    expect(activityProgress("blue", 999_999, 30)).toBe(1);
    expect(activityProgress("blue", -5, 30)).toBe(0);
  });

  it("ttlSecs 是 0 也不除 0", () => {
    expect(Number.isFinite(activityProgress("blue", 1000, 0))).toBe(true);
  });
});

describe("activitySecondsLeft", () => {
  it("向上取整（剩 0.2s 也要显示 1，不显示 0 卡住）", () => {
    expect(activitySecondsLeft(200)).toBe(1);
    expect(activitySecondsLeft(1000)).toBe(1);
    expect(activitySecondsLeft(1001)).toBe(2);
  });

  it("负数 ⇒ 0", () => {
    expect(activitySecondsLeft(-100)).toBe(0);
  });
});

describe("activityNotice —— 只有两条切换要给 agent 发话", () => {
  it("蓝 → 绿：用户接管", () => {
    expect(activityNotice("blue", "green")).toBe("userTookOver");
  });

  it("绿 → 蓝：用户归还", () => {
    expect(activityNotice("green", "blue")).toBe("userReturned");
  });

  it("其余一律不发（→off / off→蓝 / 绿→off / off→绿）", () => {
    expect(activityNotice("blue", "off")).toBeNull();
    expect(activityNotice("green", "off")).toBeNull();
    expect(activityNotice("off", "blue")).toBeNull();
    expect(activityNotice("off", "green")).toBeNull();
    expect(activityNotice("blue", "blue")).toBeNull();
  });
});
