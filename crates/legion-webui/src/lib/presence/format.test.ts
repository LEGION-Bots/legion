import { describe, expect, it } from "vitest";
import {
  formatDuration,
  MAIL_ATTACH_KEEP_DAYS_PRESETS,
  mailKeepDaysFromValue,
  mailKeepDaysValue,
  MCP_ATTACH_TTL_PRESETS,
  mcpTtlFromValue,
  mcpTtlValue,
  THRESHOLD_PRESETS,
  thresholdIndex,
} from "./format";

/**
 * 在场感知的格式化层（#155）。
 *
 * ⚠️ 这里**不测状态判断** —— 那是 Rust 的事（`evaluate_presence`，20 条单测）。
 * 这里只测「数怎么变成人看的字」，因为它有边界值（59/60、负数），
 * 靠肉眼点不出来。
 */

describe("formatDuration", () => {
  it("60 秒以下用秒", () => {
    expect(formatDuration(0)).toEqual({ value: 0, unit: "s" });
    expect(formatDuration(10)).toEqual({ value: 10, unit: "s" });
    expect(formatDuration(59)).toEqual({ value: 59, unit: "s" });
  });

  it("60 秒起换算成分钟（向上取整到分钟边界）", () => {
    expect(formatDuration(60)).toEqual({ value: 1, unit: "m" });
    expect(formatDuration(90)).toEqual({ value: 1, unit: "m" });
    expect(formatDuration(600)).toEqual({ value: 10, unit: "m" });
    expect(formatDuration(1800)).toEqual({ value: 30, unit: "m" });
  });

  it("小数秒向下取整（不显示「0.7 秒」）", () => {
    expect(formatDuration(0.9)).toEqual({ value: 0, unit: "s" });
    expect(formatDuration(59.9)).toEqual({ value: 59, unit: "s" });
  });

  it("负数钳到 0 —— 显示「-3 秒前」比显示「刚刚」更糟", () => {
    expect(formatDuration(-1)).toEqual({ value: 0, unit: "s" });
    expect(formatDuration(-999)).toEqual({ value: 0, unit: "s" });
  });
});

describe("THRESHOLD_PRESETS", () => {
  it("第一档是 10 秒 —— 验收必需（不然要等 10 分钟才看得到「离开」）", () => {
    expect(THRESHOLD_PRESETS[0]).toBe(10);
  });

  it("严格递增 —— 档位乱序会让设置页的选中态指错", () => {
    for (let i = 1; i < THRESHOLD_PRESETS.length; i++) {
      expect(THRESHOLD_PRESETS[i]).toBeGreaterThan(THRESHOLD_PRESETS[i - 1]);
    }
  });

  it("每一档都在后端允许的 10–1800 范围内（超了会被钳，界面就会和实际不符）", () => {
    for (const s of THRESHOLD_PRESETS) {
      expect(s).toBeGreaterThanOrEqual(10);
      expect(s).toBeLessThanOrEqual(1800);
    }
  });

  it("包含默认值 600（不然默认值在界面上没有选中项）", () => {
    expect(THRESHOLD_PRESETS).toContain(600);
  });
});

describe("thresholdIndex", () => {
  it("已知档位返回下标", () => {
    expect(thresholdIndex(10)).toBe(0);
    expect(thresholdIndex(600)).toBe(4);
    expect(thresholdIndex(1800)).toBe(5);
  });

  it("不在档位里的值返回 -1（设置页据此不选中任何一项，而不是假装选第一个）", () => {
    expect(thresholdIndex(587)).toBe(-1);
    expect(thresholdIndex(0)).toBe(-1);
  });
});

/**
 * MCP attach 的 TTL 档位（#1135）。
 *
 * ⚠️ 这里守的是**哨兵不撞车**：`null`（永久）要被映射成 `"forever"`，
 * 而 ToggleGroup 的 value 是字符串 —— 如果拿 `String(null)`（= `"null"`）
 * 或者 `""` 当哨兵，会跟「认不出来的值」混成同一个，于是
 * 「用户选了永久」和「读到一个坏值」在界面上长得一样。
 */
describe("MCP attach TTL 档位", () => {
  it("第一档是 null（永久），而且它是默认", () => {
    expect(MCP_ATTACH_TTL_PRESETS[0]).toBeNull();
  });

  it("有一档 1 分钟 —— 没有它就没法验收「到期摘掉」", () => {
    expect(MCP_ATTACH_TTL_PRESETS).toContain(60);
  });

  it("秒数都是正整数秒", () => {
    for (const v of MCP_ATTACH_TTL_PRESETS) {
      if (v === null) continue;
      expect(Number.isInteger(v)).toBe(true);
      expect(v).toBeGreaterThan(0);
    }
  });

  it("null ↔ \"forever\" 往返，且哨兵不等于任何数字字符串", () => {
    expect(mcpTtlValue(null)).toBe("forever");
    expect(mcpTtlFromValue("forever")).toBeNull();
    for (const v of MCP_ATTACH_TTL_PRESETS) {
      if (v === null) continue;
      expect(mcpTtlValue(v)).not.toBe("forever");
      expect(mcpTtlFromValue(mcpTtlValue(v))).toBe(v);
    }
  });

  it("认不出来的值归 null（= 永久，跟 Rust 侧「读不出来按永久」同判据）", () => {
    expect(mcpTtlFromValue("")).toBeNull();
    expect(mcpTtlFromValue("   ")).toBeNull();
    expect(mcpTtlFromValue("abc")).toBeNull();
    expect(mcpTtlFromValue("null")).toBeNull();
    // Rust 侧 `Option<u64>` 收不了负数 ⇒ 它也归永久，这里必须一致
    expect(mcpTtlFromValue("-1")).toBeNull();
  });

  it("⭐ 空串必须是 null，不能是 0（Number(\"\") === 0 这条坑）", () => {
    // 「ToggleGroup 取消选中」传的是 ""，它的意思是「没选」（⇒ 默认永久）。
    // 读成 0 的话，Rust 侧 `Duration::from_secs(0)` ⇒ 下一个 turn 就把工具全摘掉。
    expect(mcpTtlFromValue("")).toBeNull();
    // 而字面写 0 是**另一个意思**，要照字面传下去（Rust 当「立刻到期」）
    expect(mcpTtlFromValue("0")).toBe(0);
  });
  it("消息附件保留天数：0 = 永不清理，不是「没设」", () => {
    expect(mailKeepDaysValue(0)).toBe("never");
    expect(mailKeepDaysFromValue("never")).toBe(0);
    // 缺键 / null ⇒ 缺省 30 天 ⇒ 高亮 30 那一档
    expect(mailKeepDaysValue(null)).toBe("30");
    expect(mailKeepDaysFromValue("30")).toBe(30);
    for (const d of MAIL_ATTACH_KEEP_DAYS_PRESETS) {
      expect(mailKeepDaysFromValue(mailKeepDaysValue(d))).toBe(d);
    }
    // 档位里必须有「永不清理」那一档（0）
    expect(MAIL_ATTACH_KEEP_DAYS_PRESETS).toContain(0);
  });

  it("⭐ 附件天数：空串不许读成 0（0 在这里是「永不清理」）", () => {
    expect(mailKeepDaysFromValue("")).toBeNull();
    expect(mailKeepDaysFromValue("   ")).toBeNull();
    expect(mailKeepDaysFromValue("abc")).toBeNull();
    expect(mailKeepDaysFromValue("-1")).toBeNull();
  });
});
