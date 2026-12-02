import { describe, expect, it } from "vitest";
import type { UpdateFailure, UpdateStatus } from "$lib/ipc/contract";
import {
  AUTO_CHECK_INTERVAL_MS,
  IDLE,
  alarming,
  formatBytes,
  formatReleaseDate,
  fromRust,
  progressPercent,
  retryable,
  shouldAutoCheck,
  wantsAttention,
} from "./model";

describe("fromRust —— 每一种 kind 都要能对上", () => {
  it("up_to_date ⇒ up-to-date（带当前版本）", () => {
    expect(fromRust({ kind: "up_to_date", current: "0.6.1" })).toEqual({
      phase: "up-to-date",
      current: "0.6.1",
    });
  });

  it("available ⇒ available（版本 / 日期 / notes 全带过来）", () => {
    expect(
      fromRust({
        kind: "available",
        current: "0.6.1",
        version: "0.6.2",
        date: 1796190000,
        notes: "- 新增自动更新",
      }),
    ).toEqual({ phase: "available", version: "0.6.2", date: 1796190000, notes: "- 新增自动更新" });
  });

  it("available 的 notes 为 null 时**保留 null**（不是空串）", () => {
    const s = fromRust({
      kind: "available",
      current: "0.6.1",
      version: "0.6.2",
      date: null,
      notes: null,
    });
    expect(s).toEqual({ phase: "available", version: "0.6.2", date: null, notes: null });
  });

  it("downloaded ⇒ downloaded", () => {
    expect(fromRust({ kind: "downloaded", version: "0.6.2", size: 17_825_792 })).toEqual({
      phase: "downloaded",
      version: "0.6.2",
      size: 17_825_792,
    });
  });

  it("installed ⇒ installed", () => {
    expect(fromRust({ kind: "installed", version: "0.6.2" })).toEqual({
      phase: "installed",
      version: "0.6.2",
    });
  });

  it("cancelled ⇒ cancelled（**不是 failed**）", () => {
    expect(fromRust({ kind: "cancelled" })).toEqual({ phase: "cancelled" });
  });

  it("failed ⇒ failed，原因和原文都留着", () => {
    expect(fromRust({ kind: "failed", reason: "network", message: "timeout" })).toEqual({
      phase: "failed",
      reason: "network",
      message: "timeout",
    });
  });
});

describe("⭐ 失败绝不冒充「已是最新」（这功能最贵的 bug）", () => {
  const failures: UpdateFailure[] = [
    "not_configured",
    "network",
    "bad_signature",
    "unsupported_platform",
    "install_failed",
    "unknown",
  ];

  it.each(failures)("失败原因 %s 映射出来**不是** up-to-date", (reason) => {
    const s = fromRust({ kind: "failed", reason, message: "boom" });
    expect(s.phase).toBe("failed");
    expect(s.phase).not.toBe("up-to-date");
  });

  it("cancelled 也不冒充 up-to-date", () => {
    expect(fromRust({ kind: "cancelled" }).phase).not.toBe("up-to-date");
  });

  /**
   * ⚠️ 这一条守的是「Rust 加了新变体、前端没跟上」。
   * 老实现里 `switch` 没有 default ⇒ 返回 undefined ⇒ 界面炸或者显示空白。
   * 现在的实现返回 `failed/unknown` —— **往安全的方向错**。
   */
  it("未知 kind（Rust 加了新变体）⇒ failed/unknown，不是 undefined", () => {
    const weird = { kind: "some_new_kind_from_the_future" } as unknown as UpdateStatus;
    const s = fromRust(weird);
    expect(s.phase).toBe("failed");
    if (s.phase === "failed") expect(s.reason).toBe("unknown");
  });
});

describe("shouldAutoCheck —— 24h 节流", () => {
  const HOUR = 60 * 60 * 1000;

  it("从没查过 ⇒ 查", () => {
    expect(shouldAutoCheck(null, 1_000_000)).toBe(true);
  });

  it("差 1 小时 ⇒ 不查", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now - 1 * HOUR, now)).toBe(false);
  });

  it("差 23h59m59s ⇒ 不查（边界内）", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now - (AUTO_CHECK_INTERVAL_MS - 1000), now)).toBe(false);
  });

  it("正好 24h ⇒ 查（`>=` 边界，含等号）", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now - AUTO_CHECK_INTERVAL_MS, now)).toBe(true);
  });

  it("差 25h ⇒ 查", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now - 25 * HOUR, now)).toBe(true);
  });

  it("时钟被往回调（now < lastCheckAt）⇒ 不查（宁可少查）", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now + 5 * HOUR, now)).toBe(false);
  });

  it("存进去的是垃圾（NaN）⇒ 当作没查过", () => {
    expect(shouldAutoCheck(Number.NaN, 1_000_000)).toBe(true);
  });
});

describe("progressPercent —— 不知道总量就说不知道", () => {
  it("total 为 null ⇒ null（**不是 0**）", () => {
    expect(progressPercent(1024, null)).toBeNull();
  });

  it("total 为 0 ⇒ null（除零不说成 0%）", () => {
    expect(progressPercent(1024, 0)).toBeNull();
  });

  it("一半 ⇒ 50", () => {
    expect(progressPercent(50, 100)).toBe(50);
  });

  it("超过总量 ⇒ 截到 100", () => {
    expect(progressPercent(120, 100)).toBe(100);
  });

  it("下到 0 ⇒ 0（这是真的 0，跟 null 不同）", () => {
    expect(progressPercent(0, 100)).toBe(0);
  });
});

describe("formatBytes", () => {
  it("小数字给 B", () => {
    expect(formatBytes(512)).toBe("512 B");
  });

  it("17.0 MB（跟线上 msi 的大小对得上）", () => {
    expect(formatBytes(17_825_792)).toBe("17.0 MB");
  });

  it("负数 / NaN ⇒ 破折号，不抛", () => {
    expect(formatBytes(-1)).toBe("—");
    expect(formatBytes(Number.NaN)).toBe("—");
  });
});

describe("formatReleaseDate", () => {
  it("null ⇒ null（不是空串）", () => {
    expect(formatReleaseDate(null)).toBeNull();
  });

  it("给一个确定的时间戳能出 YYYY-MM-DD", () => {
    const out = formatReleaseDate(1796190000);
    expect(out).toMatch(/^\d{4}-\d{2}-\d{2}$/);
  });
});

describe("retryable —— 重试有没有意义（这是行为，不是文案）", () => {
  it("网络 / 未知 / 装不上 ⇒ 可以重试", () => {
    expect(retryable("network")).toBe(true);
    expect(retryable("unknown")).toBe(true);
    expect(retryable("install_failed")).toBe(true);
  });

  it("⭐ 签名不对 ⇒ **不给重试**（重试只会再撞一次，要报给我们）", () => {
    expect(retryable("bad_signature")).toBe(false);
  });

  it("我们配置错了 ⇒ 不给重试", () => {
    expect(retryable("not_configured")).toBe(false);
  });

  it("平台没开通 ⇒ 不给重试", () => {
    expect(retryable("unsupported_platform")).toBe(false);
  });
});

describe("alarming —— 只有签名问题是安全事件", () => {
  it("bad_signature ⇒ 红", () => {
    expect(alarming("bad_signature")).toBe(true);
  });

  it("网络 / 未知 / 装不上 ⇒ 不红（别把抖动渲染成安全警告）", () => {
    expect(alarming("network")).toBe(false);
    expect(alarming("unknown")).toBe(false);
    expect(alarming("install_failed")).toBe(false);
    expect(alarming("not_configured")).toBe(false);
    expect(alarming("unsupported_platform")).toBe(false);
  });
});

describe("wantsAttention —— 什么时候值得提醒", () => {
  it("available / downloaded ⇒ 提醒", () => {
    expect(
      wantsAttention({ phase: "available", version: "0.6.2", date: null, notes: null }),
    ).toBe(true);
    expect(wantsAttention({ phase: "downloaded", version: "0.6.2", size: 1 })).toBe(true);
  });

  it("installed ⇒ **不**提醒（已经做完了，该给的是重启按钮）", () => {
    expect(wantsAttention({ phase: "installed", version: "0.6.2" })).toBe(false);
  });

  it("idle / checking / up-to-date / failed / cancelled ⇒ 不提醒", () => {
    expect(wantsAttention(IDLE)).toBe(false);
    expect(wantsAttention({ phase: "checking" })).toBe(false);
    expect(wantsAttention({ phase: "up-to-date", current: "0.6.2" })).toBe(false);
    expect(wantsAttention({ phase: "failed", reason: "network", message: "x" })).toBe(false);
    expect(wantsAttention({ phase: "cancelled" })).toBe(false);
  });
});
