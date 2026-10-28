import { describe, expect, it } from "vitest";

import {
  anchorDrift,
  AT_BOTTOM_EPS,
  buildOffsets,
  computeRange,
  distanceToBottom,
  estimateHeight,
  indexAt,
  isAtBottom,
  prependCompensation,
  spacerHeights,
} from "./virtual";

describe("virtual", () => {
  describe("buildOffsets", () => {
    it("长度是 items + 1，最后一项是总高", () => {
      const o = buildOffsets([20, 30, 25, 40]);
      expect(o).toEqual([0, 20, 50, 75, 115]);
      expect(o).toHaveLength(5); // 4 条 + 1
      expect(o[o.length - 1]).toBe(115);
    });

    it("空数组 ⇒ [0]", () => {
      expect(buildOffsets([])).toEqual([0]);
    });

    it("单条", () => {
      expect(buildOffsets([42])).toEqual([0, 42]);
    });

    it("0 高度的项不破坏结构", () => {
      expect(buildOffsets([0, 10, 0, 5])).toEqual([0, 0, 10, 10, 15]);
    });
  });

  describe("indexAt", () => {
    const offsets = buildOffsets([20, 30, 25, 40]); // [0,20,50,75,115]

    it("scrollTop=0 ⇒ 0（不是 -1）", () => {
      expect(indexAt(offsets, 0)).toBe(0);
    });

    it("落在某条中间 ⇒ 返回那条", () => {
      expect(indexAt(offsets, 10)).toBe(0); // 在 a(0~20)
      expect(indexAt(offsets, 25)).toBe(1); // 在 b(20~50)
      expect(indexAt(offsets, 60)).toBe(2); // 在 c(50~75)
    });

    it("正好在边界 ⇒ 返回新的那条", () => {
      expect(indexAt(offsets, 20)).toBe(1);
      expect(indexAt(offsets, 50)).toBe(2);
    });

    it("超过总高 ⇒ 最后一条的下标（不是越界）", () => {
      expect(indexAt(offsets, 9999)).toBe(3);
    });

    it("空列表 ⇒ 0", () => {
      expect(indexAt([0], 100)).toBe(0);
    });
  });

  describe("computeRange", () => {
    it("视口 100px，无 overscan", () => {
      const offsets = buildOffsets([50, 50, 50, 50, 50, 50]); // 0,50,100,...
      const r = computeRange(offsets, 0, 100, 0, 6);
      expect(r.start).toBe(0);
      // bottom = 100 ⇒ 渲染前两条就够（第 3 条的顶在 100，不 < 100）
      expect(r.end).toBe(2);
    });

    it("overscan 会多渲染上下几条", () => {
      const offsets = buildOffsets([50, 50, 50, 50, 50, 50]);
      const r = computeRange(offsets, 150, 100, 60, 6);
      // top = 90 ⇒ start = 1（第 1 条的顶在 50，第 2 条在 100）
      expect(r.start).toBe(1);
      // bottom = 150 + 100 + 60 = 310 ⇒ 到第 6 条（顶 250 < 310）
      expect(r.end).toBe(6);
    });

    it("⚠️ 至少渲染一条（end > start）", () => {
      // 极端：视口 0 高
      const offsets = buildOffsets([50, 50]);
      const r = computeRange(offsets, 0, 0, 0, 2);
      expect(r.end).toBeGreaterThan(r.start);
    });

    it("空列表 ⇒ {0,0}", () => {
      expect(computeRange([0], 0, 100, 0, 0)).toEqual({ start: 0, end: 0 });
    });

    it("滚到最底 ⇒ end 不超过 count", () => {
      const offsets = buildOffsets([50, 50, 50]);
      const r = computeRange(offsets, 100, 100, 300, 3);
      expect(r.end).toBeLessThanOrEqual(3);
      expect(r.end).toBe(3);
    });
  });

  describe("spacerHeights", () => {
    const offsets = buildOffsets([20, 30, 25, 40]); // 总 115

    it("渲染中间一段", () => {
      const s = spacerHeights(offsets, { start: 1, end: 3 });
      expect(s.top).toBe(20); // 第 1 条的顶
      expect(s.bottom).toBe(115 - 75); // 总高 - 第 3 条的顶
    });

    it("全部渲染 ⇒ 上下都是 0", () => {
      const s = spacerHeights(offsets, { start: 0, end: 4 });
      expect(s).toEqual({ top: 0, bottom: 0 });
    });

    it("⚠️ 绝不返回负数（测量回填时总高可能暂时变小）", () => {
      const s = spacerHeights([0, 10], { start: 0, end: 5 });
      expect(s.bottom).toBeGreaterThanOrEqual(0);
      expect(s.top).toBeGreaterThanOrEqual(0);
    });
  });

  describe("prependCompensation", () => {
    it("插入 2 条 ⇒ 补这两条的总高", () => {
      // 插入 2 条（高度 30 + 40），原来那些往后挪 70
      const after = buildOffsets([30, 40, 20, 25, 15]);
      expect(prependCompensation(after, 2)).toBe(70);
    });

    it("插入 0 条 ⇒ 0", () => {
      expect(prependCompensation(buildOffsets([10, 20]), 0)).toBe(0);
    });

    it("⚠️ 插入数超过总条数 ⇒ 取总高，不越界", () => {
      const after = buildOffsets([10, 20]); // 总 30
      expect(prependCompensation(after, 99)).toBe(30);
    });
  });

  describe("anchorDrift", () => {
    it("锚点没动 ⇒ 0", () => {
      expect(anchorDrift(120, 120)).toBe(0);
    });

    it("锚点往下移了 26 ⇒ 要往回补 26", () => {
      expect(anchorDrift(120, 146)).toBe(26);
    });

    it("锚点往上移了 ⇒ 负值", () => {
      expect(anchorDrift(120, 100)).toBe(-20);
    });
  });

  describe("estimateHeight", () => {
    it("一行的高度", () => {
      const h = estimateHeight(10, { charsPerLine: 40, lineHeight: 20, gap: 16 });
      expect(h).toBe(1 * 20 + 16);
    });

    it("多行按行数算", () => {
      const h = estimateHeight(100, { charsPerLine: 20, lineHeight: 20, gap: 16 });
      expect(h).toBe(5 * 20 + 16); // 100/20 = 5 行
    });

    it("⚠️ 空文本也算一行（不是 0）", () => {
      const h = estimateHeight(0, { charsPerLine: 40, lineHeight: 20, gap: 16 });
      expect(h).toBe(20 + 16);
    });

    it("气泡类带额外内边距", () => {
      const h = estimateHeight(0, { charsPerLine: 40, lineHeight: 20, gap: 16, boxPadding: 20 });
      expect(h).toBe(20 + 20 + 16);
    });
  });

  describe("到底判定", () => {
    it("正好到底 ⇒ true", () => {
      expect(isAtBottom(900, 1000, 100)).toBe(true);
    });

    it("⚠️ 子像素误差也算到底（容差 2px）", () => {
      expect(isAtBottom(899, 1000, 100)).toBe(true); // 差 1
      expect(AT_BOTTOM_EPS).toBe(2);
    });

    it("差得多 ⇒ false", () => {
      expect(isAtBottom(800, 1000, 100)).toBe(false);
    });

    it("距离算出来不会是负的", () => {
      // 内容比视口短时 scrollHeight - scrollTop - clientHeight 可能是负的
      expect(distanceToBottom(0, 50, 100)).toBe(0);
    });
  });
});
