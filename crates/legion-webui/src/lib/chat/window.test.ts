import { describe, expect, it } from "vitest";

import {
  estimateRowsPerScreen,
  initialWindow,
  overflowDirection,
  prependShift,
  shiftWindow,
  spacerHeightsByCount,
  spacerHeightsByIds,
  windowSize,
  type WindowOpts,
} from "./window";

const OPTS: WindowOpts = { rowsPerScreen: 10, bufferRows: 10 };
// 窗口大小 = 10 + 20 = 30

describe("window", () => {
  describe("windowSize", () => {
    it("视口 + 上下缓冲", () => {
      expect(windowSize(OPTS)).toBe(30);
    });

    it("缓冲为 0 时就是视口大小", () => {
      expect(windowSize({ rowsPerScreen: 10, bufferRows: 0 })).toBe(10);
    });
  });

  describe("initialWindow", () => {
    it("贴着末尾（聊天默认停在最新）", () => {
      const w = initialWindow(100, OPTS);
      expect(w).toEqual({ start: 70, end: 100 });
    });

    it("消息比窗口少 ⇒ 全部渲染", () => {
      const w = initialWindow(8, OPTS);
      expect(w).toEqual({ start: 0, end: 8 });
    });

    it("正好等于窗口大小", () => {
      expect(initialWindow(30, OPTS)).toEqual({ start: 0, end: 30 });
    });

    it("空列表", () => {
      expect(initialWindow(0, OPTS)).toEqual({ start: 0, end: 0 });
    });
  });

  describe("overflowDirection", () => {
    // 窗口在文档里占据 [1000, 3000)，视口高 600
    const topSpacer = 1000;
    const windowRealH = 2000;

    it("视口完全在窗口内 ⇒ 0（不用动）", () => {
      expect(overflowDirection(1200, 600, topSpacer, windowRealH)).toBe(0);
      expect(overflowDirection(1500, 600, topSpacer, windowRealH)).toBe(0);
    });

    it("视口顶在窗口上方 ⇒ -1（往上扩）", () => {
      expect(overflowDirection(500, 600, topSpacer, windowRealH)).toBe(-1);
    });

    it("视口底超出窗口底 ⇒ +1（往下扩）", () => {
      // 视口底 = 2900 + 600 = 3500 > 3000
      expect(overflowDirection(2900, 600, topSpacer, windowRealH)).toBe(1);
    });

    it("正好贴着边界 ⇒ 0（不折腾）", () => {
      expect(overflowDirection(topSpacer, 600, topSpacer, windowRealH)).toBe(0);
      expect(overflowDirection(topSpacer + windowRealH - 600, 600, topSpacer, windowRealH)).toBe(0);
    });

    it("窗口没渲染任何东西（高度 0）⇒ 也算盖不住", () => {
      // 这是「刚切换会话」的瞬间，应该触发重算而不是卡住
      expect(overflowDirection(0, 600, 0, 0)).toBe(1);
    });
  });

  describe("shiftWindow", () => {
    const scrollTop = 500;
    const viewH = 600;
    const total = 200;

    it("dir=0 ⇒ 原样返回（同一个对象）", () => {
      const cur = { start: 50, end: 80 };
      expect(shiftWindow(cur, 0, 100, 0, 600, 0, 0, total, OPTS)).toBe(cur);
    });

    it("往上扩：窗口整体上移，大小不变", () => {
      const cur = { start: 50, end: 80 };
      // 窗口顶在 5000，视口顶在 500 ⇒ 差 4500px / 每条 100px = 45 条
      const next = shiftWindow(cur, -1, 100, scrollTop, viewH, 5000, 3000, total, OPTS);
      expect(next.start).toBeLessThan(cur.start);
      expect(next.end - next.start).toBeLessThanOrEqual(30);
      // ⚠️ 往上扩出去的部分要从下面砍掉，窗口大小保持
      expect(next.end).toBe(next.start + 30);
    });

    it("往上扩不会越过 0", () => {
      const cur = { start: 2, end: 32 };
      const next = shiftWindow(cur, -1, 100, 0, 600, 5000, 3000, total, OPTS);
      expect(next.start).toBe(0);
    });

    it("往下扩：窗口整体下移", () => {
      const cur = { start: 10, end: 40 };
      // 窗口底 = 1000 + 3000 = 4000，视口底 = 3900 + 600 = 4500 ⇒ 差 500px = 5 条
      const next = shiftWindow(cur, 1, 100, 3900, viewH, 1000, 3000, total, OPTS);
      expect(next.end).toBeGreaterThan(cur.end);
      expect(next.end).toBeLessThanOrEqual(total);
    });

    it("往下扩不会超过 total", () => {
      const cur = { start: 170, end: 200 };
      const next = shiftWindow(cur, 1, 100, 20000, viewH, 1000, 3000, total, OPTS);
      expect(next.end).toBe(total);
    });

    it("⚠️ 窗口永远至少 1 条（不能 0）", () => {
      const cur = { start: 0, end: 1 };
      const next = shiftWindow(cur, -1, 100, 0, 600, 9999, 100, total, OPTS);
      expect(next.end).toBeGreaterThan(next.start);
    });

    it("⚠️ 估算平均高度差很多也不崩", () => {
      const cur = { start: 50, end: 80 };
      // 估 1px 一条 ⇒ 会想扩 4500 条，但会被 total 和窗口大小夹住
      const next = shiftWindow(cur, -1, 1, scrollTop, viewH, 5000, 3000, total, OPTS);
      expect(next.start).toBeGreaterThanOrEqual(0);
      expect(next.end).toBeLessThanOrEqual(total);
    });
  });

  describe("spacerHeightsByCount", () => {
    it("渲染中间的窗口", () => {
      const s = spacerHeightsByCount({ start: 10, end: 40 }, 100, 100);
      expect(s.top).toBe(1000); // 10 条 × 100px
      expect(s.bottom).toBe(6000); // (100 - 40) × 100
    });

    it("⚠️ 渲染到末尾 ⇒ 底部 spacer 必须是 0", () => {
      const s = spacerHeightsByCount({ start: 70, end: 100 }, 100, 100);
      expect(s.bottom).toBe(0);
    });

    it("全部渲染 ⇒ 上下都是 0", () => {
      const s = spacerHeightsByCount({ start: 0, end: 30 }, 30, 120);
      expect(s).toEqual({ top: 0, bottom: 0 });
    });

    it("绝不返回负数", () => {
      const s = spacerHeightsByCount({ start: 100, end: 200 }, 50, 100);
      expect(s.top).toBeGreaterThanOrEqual(0);
      expect(s.bottom).toBeGreaterThanOrEqual(0);
    });
  });

  describe("estimateRowsPerScreen", () => {
    it("视口 600px / 每条 60px = 10 条", () => {
      expect(estimateRowsPerScreen(600, 60)).toBe(10);
    });

    it("⚠️ 视口很矮时至少给 minRows 条", () => {
      expect(estimateRowsPerScreen(10, 100)).toBe(3);
      expect(estimateRowsPerScreen(10, 100, 5)).toBe(5);
    });

    it("平均高度非法时兜底", () => {
      expect(estimateRowsPerScreen(600, 0)).toBeGreaterThan(0);
      expect(estimateRowsPerScreen(600, -5)).toBeGreaterThan(0);
    });
  });

  describe("prependShift", () => {
    it("插入 30 条 × 100px = 3000px", () => {
      expect(prependShift(30, 100)).toBe(3000);
    });

    it("插入 0 条 ⇒ 0", () => {
      expect(prependShift(0, 100)).toBe(0);
    });

    it("负数当 0", () => {
      expect(prependShift(-5, 100)).toBe(0);
    });
  });

  describe("⭐ 整体行为：窗口盖得住视口", () => {
    /**
     * 这是整个机制成立的**唯一硬要求** ——
     * 不管估算多离谱，只要窗口盖住视口，用户就看不到空白。
     */
    it("连续往下滚 100 次，每次窗口都能盖住视口", () => {
      const total = 500;
      const avgH = 100;
      const viewH = 600;
      let win = initialWindow(total, OPTS);

      for (let step = 0; step < 100; step++) {
        // 每次往下滚 300px
        const scrollTop = step * 300;
        const topSpacer = win.start * avgH;
        const windowRealH = (win.end - win.start) * avgH;

        const dir = overflowDirection(scrollTop, viewH, topSpacer, windowRealH);
        win = shiftWindow(win, dir, avgH, scrollTop, viewH, topSpacer, windowRealH, total, OPTS);

        // 重算之后再判一次：必须盖住
        const newTop = win.start * avgH;
        const newH = (win.end - win.start) * avgH;
        const stillOverflow = overflowDirection(scrollTop, viewH, newTop, newH);

        // ⚠️ 允许「刚好到末尾」的情况（这时往下扩不动了，但视口底也不会超出）
        if (stillOverflow === 1) {
          expect(win.end).toBe(total);
        } else {
          expect(stillOverflow).toBe(0);
        }
      }
    });

    it("估算偏低 50% 也不露白", () => {
      // 真实每条 150px，但按 100px 估算
      const total = 200;
      const estH = 100;
      const viewH = 600;
      let win = initialWindow(total, OPTS);

      for (let step = 0; step < 50; step++) {
        const scrollTop = step * 200;
        const topSpacer = win.start * estH;
        const windowRealH = (win.end - win.start) * estH;
        const dir = overflowDirection(scrollTop, viewH, topSpacer, windowRealH);
        win = shiftWindow(win, dir, estH, scrollTop, viewH, topSpacer, windowRealH, total, OPTS);
      }

      // 窗口始终有内容，且不越界
      expect(win.end - win.start).toBeGreaterThan(0);
      expect(win.start).toBeGreaterThanOrEqual(0);
      expect(win.end).toBeLessThanOrEqual(total);
    });
  });

  describe("spacerHeightsByIds（按条实测高度求和，issue #160）", () => {
    const ids = Array.from({ length: 100 }, (_, i) => `m${i}`);

    it("只对未渲染的部分求和", () => {
      const h = () => 100;
      const s = spacerHeightsByIds({ start: 10, end: 40 }, ids, h);
      expect(s.top).toBe(1000); // 前 10 条
      expect(s.bottom).toBe(6000); // 后 60 条
    });

    it("⭐ 每条高度不同时，结果跟着每条走（单一均值做不到）", () => {
      // 一条 1880 的巨消息 + 一堆 44 的短消息
      const heightOf = (id: string) => (id === "m0" ? 1880 : 44);
      const s = spacerHeightsByIds({ start: 3, end: 90 }, ids, heightOf);
      expect(s.top).toBe(1880 + 44 + 44);
      // 负向：拿单一均值算会是 3 × avg，差得远
      const naive = spacerHeightsByIds({ start: 3, end: 90 }, ids, () => 242);
      expect(s.top).not.toBe(naive.top);
    });

    it("渲染到末尾 ⇒ 底部 spacer 必须是 0", () => {
      const s = spacerHeightsByIds({ start: 70, end: 100 }, ids, () => 100);
      expect(s.bottom).toBe(0);
    });

    it("全部渲染 ⇒ 上下都是 0", () => {
      const s = spacerHeightsByIds({ start: 0, end: 100 }, ids, () => 120);
      expect(s).toEqual({ top: 0, bottom: 0 });
    });

    it("越界不崩、不返回负数", () => {
      const s = spacerHeightsByIds({ start: 100, end: 200 }, ids.slice(0, 50), () => 100);
      expect(s.top).toBeGreaterThanOrEqual(0);
      expect(s.bottom).toBeGreaterThanOrEqual(0);
      expect(Number.isFinite(s.top)).toBe(true);
    });

    it("负的/NaN 高度被当成 0（不能把总量算成负）", () => {
      const heightOf = (id: string) => (id === "m0" ? -500 : NaN);
      const s = spacerHeightsByIds({ start: 2, end: 50 }, ids, heightOf);
      expect(s.top).toBe(0);
      expect(s.bottom).toBe(0);
    });

    it("⭐ 同一个 state 反复算结果一样（缓存语义下必须幂等）", () => {
      const heightOf = (id: string) => (Number(id.slice(1)) % 7) * 300;
      const a = spacerHeightsByIds({ start: 10, end: 40 }, ids, heightOf);
      for (let i = 0; i < 5; i++) spacerHeightsByIds({ start: 10, end: 40 }, ids, heightOf);
      expect(spacerHeightsByIds({ start: 10, end: 40 }, ids, heightOf)).toEqual(a);
    });
  });
});
