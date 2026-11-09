import { describe, it, expect } from "vitest";
import {
  MIN_LEFT,
  MIN_CHAT,
  MIN_RIGHT,
  GUTTER,
  STAGE_THRESHOLD,
  WINDOW_THRESHOLD,
  CONTENT_MAX,
  DEFAULT_RIGHT_WIDTH,
  rightLimits,
  degradeLevel,
  clampRightWidth,
  contentWidth,
  chatWidth,
  parseRightWidth,
  parseRightOpen,
} from "./columns";

describe("常量", () => {
  it("stage 门槛 = 聊天 375 + 右 375 + 两条 gutter = 760", () => {
    expect(STAGE_THRESHOLD).toBe(760);
  });

  it("全窗口门槛 = 左 236 + 760 = 996", () => {
    expect(WINDOW_THRESHOLD).toBe(996);
    expect(WINDOW_THRESHOLD).toBe(MIN_LEFT + STAGE_THRESHOLD);
  });

  it("聊天区和右栏的最小值相同（同为 pane，不该有两套标准）", () => {
    expect(MIN_CHAT).toBe(MIN_RIGHT);
    expect(MIN_CHAT).toBe(375);
  });
});

describe("rightLimits —— 右栏的动态边界（stage 口径）", () => {
  it("stage 1677（1920 窗口）：上限 = 1677-375-10 = 1292", () => {
    const l = rightLimits(1677);
    expect(l.upper).toBe(1292);
    expect(l.lower).toBe(375);
  });

  it("stage 727（1598 窗口）：上限 = 727-375-10 = 342 < 375", () => {
    const l = rightLimits(727);
    expect(l.upper).toBe(342);
    expect(l.lower).toBe(342);   // 够不到 375 就吃剩下的
  });

  it("stage 936：上限 551（聊天保 375）", () => {
    const l = rightLimits(936);
    expect(l.upper).toBe(551);
    expect(l.lower).toBe(375);
  });

  it("空间不够时上限为负 → 夹到 0", () => {
    expect(rightLimits(300).upper).toBe(0);
  });

  it("收起时下限是 0", () => {
    expect(rightLimits(936, false).lower).toBe(0);
  });
});

describe("degradeLevel —— 三档降级", () => {
  it("stage >= 760 是三栏正常（0）", () => {
    expect(degradeLevel(760)).toBe(0);
    expect(degradeLevel(936)).toBe(0);
    expect(degradeLevel(1677)).toBe(0);
  });

  it("stage 385~759 是右栏收窄（1）—— 保聊天区 375", () => {
    expect(degradeLevel(727)).toBe(1);
    expect(degradeLevel(500)).toBe(1);
  });

  it("stage <= 385 是放不下（2）→ 抽屉", () => {
    expect(degradeLevel(385)).toBe(2);
    expect(degradeLevel(300)).toBe(2);
  });

  it("边界：759 是 1，760 是 0", () => {
    expect(degradeLevel(759)).toBe(1);
    expect(degradeLevel(760)).toBe(0);
  });
});

describe("clampRightWidth —— 怎么拉都被限位", () => {
  it("正常范围内原样返回", () => {
    expect(clampRightWidth(1677, 800)).toBe(800);
  });

  it("超过动态上限 ⇒ 卡在上限", () => {
    // stage 727 上限 342
    expect(clampRightWidth(727, 620)).toBe(342);
  });

  it("低于下限 ⇒ 抬到下限", () => {
    expect(clampRightWidth(1677, 100)).toBe(375);
  });

  it("放不下时返回 0", () => {
    expect(clampRightWidth(300, 620)).toBe(0);
  });

  it("⚠️ 关键：拖着加宽也加不动（聊天区已顶 375）", () => {
    expect(clampRightWidth(727, 9999)).toBe(342);
  });
});

describe("contentWidth —— 限宽公式", () => {
  it("宽屏封顶 860", () => {
    expect(contentWidth(1677)).toBe(CONTENT_MAX);
    expect(contentWidth(2312)).toBe(CONTENT_MAX);
  });

  it("窄屏按 92% 走", () => {
    expect(contentWidth(375)).toBeCloseTo(345, 0);
    expect(contentWidth(616)).toBeCloseTo(566.72, 1);
  });
});

describe("chatWidth —— 聊天区是补集（stage 口径）", () => {
  it("右栏展开：stage - 右栏 - 两条 gutter", () => {
    expect(chatWidth(936, 551)).toBe(375);
    expect(chatWidth(1677, 620)).toBe(1047);
  });

  it("右栏收起：**不减任何东西**（gutter 也跟着消失）", () => {
    expect(chatWidth(936, 0)).toBe(936);
    expect(chatWidth(1677, 0)).toBe(1677);
  });
});

describe("parseRightWidth", () => {
  it("空 / 垃圾值 → 默认 620", () => {
    expect(parseRightWidth(null)).toBe(DEFAULT_RIGHT_WIDTH);
    expect(parseRightWidth("")).toBe(DEFAULT_RIGHT_WIDTH);
    expect(parseRightWidth("abc")).toBe(DEFAULT_RIGHT_WIDTH);
    expect(parseRightWidth("-5")).toBe(DEFAULT_RIGHT_WIDTH);
    expect(parseRightWidth("0")).toBe(DEFAULT_RIGHT_WIDTH);
  });

  it("合法数字读出来", () => {
    expect(parseRightWidth("820")).toBe(820);
    expect(parseRightWidth("480.5")).toBe(480.5);
  });
});

describe("parseRightOpen", () => {
  it("默认展开（缺省 / 垃圾值都当想开）", () => {
    expect(parseRightOpen(null)).toBe(true);
    expect(parseRightOpen(undefined)).toBe(true);
    expect(parseRightOpen("")).toBe(true);
    expect(parseRightOpen("1")).toBe(true);
  });

  it("明确写 0 才是收起", () => {
    expect(parseRightOpen("0")).toBe(false);
  });
});
