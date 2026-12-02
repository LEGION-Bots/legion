import { describe, expect, it } from "vitest";
import type { UpdateFailure, UpdateStatus } from "$lib/ipc/contract";
import {
  AUTO_CHECK_INTERVAL_MS,
  FIRST_CHECK_DELAY_MS,
  HEARTBEAT_INTERVAL_MS,
  IDLE,
  alarming,
  formatBytes,
  formatReleaseDate,
  fromRust,
  hasPendingUpdate,
  progressPercent,
  retryable,
  shouldAutoCheck,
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

describe("shouldAutoCheck —— 30 分钟节流", () => {
  const MIN = 60 * 1000;

  it("从没查过 ⇒ 查", () => {
    expect(shouldAutoCheck(null, 1_000_000)).toBe(true);
  });

  it("差 1 分钟 ⇒ 不查", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now - 1 * MIN, now)).toBe(false);
  });

  it("差 29m59s ⇒ 不查（边界内）", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now - (AUTO_CHECK_INTERVAL_MS - 1000), now)).toBe(false);
  });

  it("正好 30 分钟 ⇒ 查（`>=` 边界，含等号）", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now - AUTO_CHECK_INTERVAL_MS, now)).toBe(true);
  });

  it("差 31 分钟 ⇒ 查", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now - 31 * MIN, now)).toBe(true);
  });

  it("时钟被往回调（now < lastCheckAt）⇒ 不查（宁可少查）", () => {
    const now = 1_000_000_000;
    expect(shouldAutoCheck(now + 5 * MIN, now)).toBe(false);
  });

  it("存进去的是垃圾（NaN）⇒ 当作没查过", () => {
    expect(shouldAutoCheck(Number.NaN, 1_000_000)).toBe(true);
  });

  /**
   * ⭐ 字面量断言 —— **不从被测常量自己推期望值**。
   *
   * 上面几条的边界都是拿 `AUTO_CHECK_INTERVAL_MS` 算的（它们守的是比较逻辑，
   * 不是那个值）。如果这个常量被人改回 24h，那些用例会一起跟着改、一起绿。
   * 这一条写死算，只守「用户拍板的那个数」。
   */
  it("⭐ 间隔就是 30 分钟（字面量）", () => {
    expect(AUTO_CHECK_INTERVAL_MS).toBe(30 * 60 * 1000);
  });
});

describe("心跳 —— tick 必须短于检查间隔", () => {
  it("tick 就是 5 分钟（字面量）", () => {
    expect(HEARTBEAT_INTERVAL_MS).toBe(5 * 60 * 1000);
  });

  /**
   * ⭐ 这条守的是一类**静默错**：tick 间隔 == 检查间隔。
   *
   * tick 在 `写 lastAutoCheckAt` 之后才到点，差值 = 间隔 − 网络耗时 < 间隔
   * ⇒ `>=` 不成立 ⇒ 跳过一次，实际变成两倍间隔。不报错、不变红。
   * 所以这里不测「等于多少」，测「**严格小于**」。
   */
  it("⭐ tick 严格小于检查间隔（相等会把实际间隔撑成两倍）", () => {
    expect(HEARTBEAT_INTERVAL_MS).toBeLessThan(AUTO_CHECK_INTERVAL_MS);
  });

  it("首次延迟晚于首屏（≥ 1 秒），但不会拖到自己变成一次心跳", () => {
    expect(FIRST_CHECK_DELAY_MS).toBeGreaterThanOrEqual(1000);
    expect(FIRST_CHECK_DELAY_MS).toBeLessThan(HEARTBEAT_INTERVAL_MS);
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

describe("hasPendingUpdate —— 角标什么时候亮", () => {
  const available = { phase: "available", version: "0.6.6", date: null, notes: null } as const;

  it("available / downloaded ⇒ 亮", () => {
    expect(hasPendingUpdate(available, null)).toBe(true);
    expect(hasPendingUpdate({ phase: "downloaded", version: "0.6.6", size: 1 }, null)).toBe(true);
  });

  it("installed / installing ⇒ **不**亮（已经做完了，该给的是重启按钮）", () => {
    expect(hasPendingUpdate({ phase: "installed", version: "0.6.6" }, "0.6.6")).toBe(false);
    expect(hasPendingUpdate({ phase: "installing", version: "0.6.6" }, "0.6.6")).toBe(false);
  });

  /**
   * ⭐ 这一条守的正是「以后再说」之后那个洞：
   * `discard()` 把 state 清成 idle，但 `knownVersion` 留着 ⇒ 角标继续亮。
   * 改之前只看相位，那一刻角标就熄了，用户彻底不知道新版还在。
   */
  it("⭐ 「以后再说」之后（state=idle 但 knownVersion 还在）⇒ **仍然亮**", () => {
    expect(hasPendingUpdate(IDLE, "0.6.6")).toBe(true);
  });

  it("idle 且没有 knownVersion ⇒ 灭", () => {
    expect(hasPendingUpdate(IDLE, null)).toBe(false);
  });

  /**
   * ⭐ 装上新版重启后，`knownVersion` 可能还没清（内存已归零，但之前那次 `discard`
   * 记在 localStorage 里的版本号可能还没被覆盖）。
   * `up-to-date` 必须在模型层就把角标压下去 —— **不靠调用方记得清**。
   * 否则就是假提醒，比不提醒更坏。
   */
  it("⭐ up-to-date ⇒ 灭（哪怕 knownVersion 还残留）", () => {
    expect(hasPendingUpdate({ phase: "up-to-date", current: "0.6.6" }, "0.6.6")).toBe(false);
  });

  it("检查失败（failed）但之前确实发现过新版 ⇒ 亮（新版确实还在）", () => {
    expect(hasPendingUpdate({ phase: "failed", reason: "network", message: "x" }, "0.6.6")).toBe(
      true,
    );
    expect(hasPendingUpdate({ phase: "failed", reason: "network", message: "x" }, null)).toBe(
      false,
    );
  });

  it("checking / cancelled ⇒ 看 knownVersion 说话", () => {
    expect(hasPendingUpdate({ phase: "checking" }, "0.6.6")).toBe(true);
    expect(hasPendingUpdate({ phase: "cancelled" }, null)).toBe(false);
  });
});
