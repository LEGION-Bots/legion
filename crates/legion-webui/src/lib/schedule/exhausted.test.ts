/**
 * `isExhausted` 判据 —— 「这个闹钟未来还会不会再触发」。
 *
 * ## 为什么与 `enabled` 完全无关
 *
 * 煊 2026-12-09 拍板：`enabled=false` 只代表**没启用**，不代表**这个闹钟已经用过**。
 * 用户手动关掉一条还没到点的闹钟，随时能再打开 —— 它没耗尽。
 * 所以判据只看**时间上还有没有触发的可能**，一个字都不读 `enabled`。
 *
 * ## 耗尽的两条路
 *
 * | 类型 | 什么时候耗尽 |
 * |---|---|
 * | `once` | 触发时刻 `at` 已过（严格 `< now`）——一次性的，过了就不会再来 |
 * | 重复（daily/weekly/every） | 活性窗口 `endAt` 已过 ——窗口关了就不会再响 |
 *
 * `endAt === null`（永不结束）的重复闹钟**永不耗尽**。
 * 还没到 `startAt` 的（未生效）也不算耗尽 —— 将来会生效。
 */

import { describe, expect, it } from "vitest";
import type { Alarm, Trigger } from "./model";
import { isExhausted } from "./model";

const NOW = 1_800_000_000; // 一个固定的「现在」，避开测试运行时刻

function alarm(trigger: Trigger, overrides: Partial<Alarm> = {}): Alarm {
  return {
    id: "s_test",
    agentId: "t3",
    createdBy: "user",
    name: "测试",
    prompt: "测试",
    enabled: true,
    trigger,
    window: { startAt: NOW - 86400, endAt: null },
    createdAt: NOW - 86400,
    lastFiredAt: null,
    lastFiredKey: null,
    ...overrides,
  };
}

describe("isExhausted —— 时间上还有没有触发的可能", () => {
  describe("once", () => {
    it("触发时刻已过 ⇒ 耗尽（这是真机上那条响完的演示闹钟）", () => {
      expect(isExhausted(alarm({ kind: "once", at: NOW - 60 }), NOW)).toBe(true);
    });

    it("触发时刻正好是现在 ⇒ 不算耗尽（严格小于）", () => {
      expect(isExhausted(alarm({ kind: "once", at: NOW }), NOW)).toBe(false);
    });

    it("触发时刻还没到 ⇒ 不耗尽", () => {
      expect(isExhausted(alarm({ kind: "once", at: NOW + 3600 }), NOW)).toBe(false);
    });

    it("⭐ 手动关掉但时刻没到 ⇒ 仍不耗尽（enabled 一个字都不读）", () => {
      const a = alarm({ kind: "once", at: NOW + 3600 }, { enabled: false });
      expect(isExhausted(a, NOW)).toBe(false);
    });

    it("⭐ 启用的、时刻已过 ⇒ 耗尽（不看 enabled 的另一个方向）", () => {
      const a = alarm({ kind: "once", at: NOW - 60 }, { enabled: true });
      expect(isExhausted(a, NOW)).toBe(true);
    });
  });

  describe("重复类型看窗口 endAt", () => {
    const kinds: Trigger[] = [
      { kind: "daily", at: { hour: 9, minute: 0 } },
      { kind: "weekly", days: ["mon"], at: { hour: 9, minute: 0 } },
      { kind: "every", everySecs: 7200, anchor: NOW - 86400 },
    ];

    for (const t of kinds) {
      it(`${t.kind}: 窗口结束时刻已过 ⇒ 耗尽`, () => {
        const a = alarm(t, { window: { startAt: NOW - 86400, endAt: NOW - 60 } });
        expect(isExhausted(a, NOW)).toBe(true);
      });

      it(`${t.kind}: 窗口正好在现在结束 ⇒ 不耗尽（endAt 含）`, () => {
        const a = alarm(t, { window: { startAt: NOW - 86400, endAt: NOW } });
        expect(isExhausted(a, NOW)).toBe(false);
      });
    }

    it("endAt = null（永不结束）⇒ 永不耗尽", () => {
      const a = alarm({ kind: "daily", at: { hour: 9, minute: 0 } });
      expect(isExhausted(a, NOW)).toBe(false);
    });

    it("窗口还没结束 ⇒ 不耗尽", () => {
      const a = alarm({ kind: "every", everySecs: 7200, anchor: NOW - 86400 }, {
        window: { startAt: NOW - 86400, endAt: NOW + 86400 },
      });
      expect(isExhausted(a, NOW)).toBe(false);
    });

    it("⭐ 手动关掉但窗口没结束 ⇒ 不耗尽", () => {
      const a = alarm({ kind: "daily", at: { hour: 9, minute: 0 } }, {
        enabled: false,
        window: { startAt: NOW - 86400, endAt: NOW + 86400 },
      });
      expect(isExhausted(a, NOW)).toBe(false);
    });

    it("还没到 startAt（未生效）⇒ 不耗尽", () => {
      const a = alarm({ kind: "daily", at: { hour: 9, minute: 0 } }, {
        window: { startAt: NOW + 3600, endAt: NOW + 86400 },
      });
      expect(isExhausted(a, NOW)).toBe(false);
    });
  });
});
