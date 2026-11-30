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
  tierOf,
  nextTier,
  tierOfWindow,
  nextTierOfWindow,
  dockPresentation,
  dockOpensByDefault,
  paneActionOnPrefLoaded,
  shouldCollapseOnTierChange,
  WINDOW_LARGE_IN,
  WINDOW_LARGE_IN_PHYSICAL,
  WINDOW_MEDIUM_FLOOR,
  TIER_MEDIUM_FLOOR,
  TIER_DEADBAND,
  type Tier,
  clampRightWidth,
  contentWidth,
  chatWidth,
  dockWidth,
  persistRightWidth,
  parseRightWidth,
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

describe("档位常量 —— 有推导，不是魔数", () => {
  it("中档下界 = 聊天最小 + 两条 gutter", () => {
    expect(TIER_MEDIUM_FLOOR).toBe(MIN_CHAT + GUTTER * 2);
    expect(TIER_MEDIUM_FLOOR).toBe(385);
  });

  it("大档门槛就是三栏并存的 stage 门槛（同一口径，不是新数）", () => {
    expect(STAGE_THRESHOLD).toBe(760);
  });

  it("死区 8 ⇒ 进/出差 16，足以吃掉鼠标抖动", () => {
    expect(TIER_DEADBAND).toBe(8);
    expect(TIER_DEADBAND * 2).toBe(16);
  });
});

describe("窗口口径门槛", () => {
  it("⭐ v18：大档门槛 = 1008（Windows NavigationView 的值，不是物理推导的 1016）", () => {
    // ⚠️ 这条**故意**不再等于物理推导值 —— 见 columns.ts 档位注释里的取舍说明。
    //    物理推导 = stage 门槛 760 + 左栏 236 + 壳 20 = 1016；
    //    但 1008 是 Windows 的 ExpandedModeThresholdWidth，代价是那 8px 里右栏少 8（367 而非 375）。
    expect(WINDOW_LARGE_IN).toBe(1008);
    expect(WINDOW_LARGE_IN_PHYSICAL).toBe(760 + 236 + 20); // 1016，留作对照
    expect(WINDOW_LARGE_IN_PHYSICAL - WINDOW_LARGE_IN).toBe(8); // 让掉的正好 8px
  });

  it("中档窗口下界 = stage 385 + 左栏 + 壳边距 = 641", () => {
    expect(WINDOW_MEDIUM_FLOOR).toBe(385 + 236 + 20);
    expect(WINDOW_MEDIUM_FLOOR).toBe(641);
  });

  it("窗口门槛恒大于 stage 门槛（否则口径换算错了）", () => {
    expect(WINDOW_LARGE_IN).toBeGreaterThan(760);
    expect(WINDOW_MEDIUM_FLOOR).toBeGreaterThan(385);
  });
});

describe("tierOfWindow —— 真正给 UI 用的那个", () => {
  it("三档边界（窗口口径）", () => {
    expect(tierOfWindow(1600)).toBe("large");
    expect(tierOfWindow(1008)).toBe("large"); // ⭐ v18 门槛（原 1016）
    expect(tierOfWindow(1007)).toBe("medium");
    expect(tierOfWindow(700)).toBe("medium");
    expect(tierOfWindow(642)).toBe("medium");
    expect(tierOfWindow(641)).toBe("small");
    expect(tierOfWindow(480)).toBe("small");
  });

  it("⚠️ 回归锁：600px 窗口必须稳定判 small，不因左栏宽度变化而翻档", () => {
    // 这是实测踩到的反馈环：600 窗口下左栏 236 → stage 344 → small
    // → 左栏 56 → stage 524 → medium → 左栏 236 → …（无限横跳）
    // 窗口口径不依赖左栏宽度 ⇒ 同样 600 永远 small
    expect(tierOfWindow(600)).toBe("small");
    // 就算左栏此刻是 56（stage 变成 524），input 仍然是 600
    expect(tierOfWindow(600)).toBe("small");
  });

  it("⚠️ 负向：stage 口径在 600 窗口下确实会自相矛盾（证明环是真的）", () => {
    // 左栏展开 236：stage = 600 - 236 - 20 = 344 → small
    expect(tierOf(344)).toBe("small");
    // 左栏收起 56：stage = 600 - 56 - 20 = 524 → medium  ← 同一窗口，两个答案
    expect(tierOf(524)).toBe("medium");
    // 所以 stage 口径不能拿来判档 —— 这条测试就是那个 bug 的墓志铭
  });
});

describe("nextTierOfWindow —— 死区（窗口口径）", () => {
  it("首次进入走查表", () => {
    expect(nextTierOfWindow(null, 1600)).toBe("large");
    expect(nextTierOfWindow(null, 800)).toBe("medium");
    expect(nextTierOfWindow(null, 500)).toBe("small");
  });

  it("大档要跌破 1008-8 才降；中档要升到 1008+8 才升", () => {
    expect(nextTierOfWindow("large", 1000)).toBe("large"); // 正好 1008-8，仍留
    expect(nextTierOfWindow("large", 999)).toBe("medium"); // 越过才降
    expect(nextTierOfWindow("medium", 1015)).toBe("medium"); // 正好 1008+7，仍留
    expect(nextTierOfWindow("medium", 1016)).toBe("large"); // 越过才升
  });

  it("中/小档边界（641±8）—— 边界上留住，越过了才切", () => {
    expect(nextTierOfWindow("medium", 634)).toBe("medium");
    expect(nextTierOfWindow("medium", 633)).toBe("medium"); // 正好 641-8，仍留
    expect(nextTierOfWindow("medium", 632)).toBe("small"); // 越过才降
    expect(nextTierOfWindow("small", 648)).toBe("small"); // 正好 641+8，仍留
    expect(nextTierOfWindow("small", 649)).toBe("medium"); // 越过才升
  });

  it("⚠️ 负向：门槛附近抖 40 次，翻转 0 次（对照：查表版会翻）", () => {
    let tier: Tier = "large";
    let flips = 0;
    for (let i = 0; i < 40; i++) {
      const w = WINDOW_LARGE_IN + (i % 2 === 0 ? 3 : -3);
      const next = nextTierOfWindow(tier, w);
      if (next !== tier) flips++;
      tier = next;
    }
    expect(flips).toBe(0);

    // 对照：无死区的查表版
    let t2 = tierOfWindow(WINDOW_LARGE_IN + 3);
    let f2 = 0;
    for (let i = 0; i < 40; i++) {
      const next = tierOfWindow(WINDOW_LARGE_IN + (i % 2 === 0 ? 3 : -3));
      if (next !== t2) f2++;
      t2 = next;
    }
    expect(f2).toBeGreaterThan(0);
  });

  it("一路拖窄 large → medium → small，不跳档", () => {
    let tier: Tier = nextTierOfWindow(null, 1600);
    const seq: Tier[] = [tier];
    for (let w = 1600; w >= 400; w -= 5) {
      const next = nextTierOfWindow(tier, w);
      if (next !== tier) seq.push(next);
      tier = next;
    }
    expect(seq).toEqual(["large", "medium", "small"]);
  });
});

describe("tierOf —— 档位查表", () => {
  it("三档各自对应", () => {
    expect(tierOf(1677)).toBe("large");
    expect(tierOf(760)).toBe("large");
    expect(tierOf(759)).toBe("medium");
    expect(tierOf(500)).toBe("medium");
    expect(tierOf(386)).toBe("medium");
    expect(tierOf(385)).toBe("small");
    expect(tierOf(300)).toBe("small");
  });

  it("跟 degradeLevel 严格同源（改一个不会漏改另一个）", () => {
    for (const w of [0, 100, 385, 386, 500, 759, 760, 936, 1677]) {
      const lv = degradeLevel(w);
      expect(tierOf(w)).toBe(lv === 0 ? "large" : lv === 1 ? "medium" : "small");
    }
  });
});

describe("nextTier —— 死区（防抖）", () => {
  it("首次进入走查表，没有记忆", () => {
    expect(nextTier(null, 1677)).toBe("large");
    expect(nextTier(null, 500)).toBe("medium");
    expect(nextTier(null, 300)).toBe("small");
  });

  it("大档要跌破 760-8 才降档（不是 760）", () => {
    expect(nextTier("large", 760)).toBe("large");
    expect(nextTier("large", 755)).toBe("large");   // 760-5，还在死区里
    expect(nextTier("large", 752)).toBe("large");   // 正好 760-8，边界仍留
    expect(nextTier("large", 751)).toBe("medium");  // 跌破死区，降档
  });

  it("中档要升到 760+8 才升大档（不是 760）", () => {
    expect(nextTier("medium", 760)).toBe("medium");
    expect(nextTier("medium", 767)).toBe("medium");
    expect(nextTier("medium", 768)).toBe("large");  // 760+8，升档
  });

  it("中档要跌破 385-8 才降到小档；小档要升到 385+8 才回中档", () => {
    expect(nextTier("medium", 380)).toBe("medium"); // 385-5，还在死区
    expect(nextTier("medium", 377)).toBe("medium"); // 正好 385-8
    expect(nextTier("medium", 376)).toBe("small");  // 跌破
    expect(nextTier("small", 390)).toBe("small");   // 385+5，死区
    expect(nextTier("small", 393)).toBe("small");   // 正好 385+8
    expect(nextTier("small", 394)).toBe("medium");  // 越过
  });

  it("⚠️ 负向：门槛附近抖 40 次，档位翻转必须 0 次", () => {
    // 在 760 上下 ±3 反复横跳
    let tier: ReturnType<typeof nextTier> = "large";
    let flips = 0;
    for (let i = 0; i < 40; i++) {
      const w = 760 + (i % 2 === 0 ? 3 : -3);
      const next = nextTier(tier, w);
      if (next !== tier) flips++;
      tier = next;
    }
    expect(flips).toBe(0);
  });

  it("⚠️ 负向对照：同样的抖动，查表版（无死区）每次都会翻", () => {
    let tier = tierOf(760 + 3);
    let flips = 0;
    for (let i = 0; i < 40; i++) {
      const w = 760 + (i % 2 === 0 ? 3 : -3);
      const next = tierOf(w);
      if (next !== tier) flips++;
      tier = next;
    }
    // 证明「0 次」不是恒真 —— 把死区拿掉就翻满
    expect(flips).toBeGreaterThan(0);
  });

  it("大档一路拖窄：large → medium → small 逐级，不跳档", () => {
    let tier = nextTier(null, 1600);
    const seq = [tier];
    for (let w = 1600; w >= 200; w -= 5) {
      const next = nextTier(tier, w);
      if (next !== tier) seq.push(next);
      tier = next;
    }
    expect(seq).toEqual(["large", "medium", "small"]);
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

/**
 * `dockWidth` 是 `DockPane` 渲染用的那个兜底 —— 之前 **零测试**。
 *
 * （`dock.test.ts:26` 曾写着「dockWidth() 自己有单测（columns.test.ts 那边）」——
 *  那句话是假的，grep 只命中那句注释本身。写于 #843，2026-11-22 #851 发现并补上。）
 */
describe("dockWidth —— 渲染兜底（没量到宽时原样用）", () => {
  it("⚠️ areaW = 0（首帧 / SSR）⇒ 原样返回 desired，不夹成 0", () => {
    /*
     * 夹就会变成 0 ⇒ 内容在 DOM 里却看不见，而 SSR 渲染测试会因此
     * 断言不到任何东西（空 HTML），红得莫名其妙。
     */
    expect(dockWidth(0, 620)).toBe(620);
    expect(dockWidth(0, 500)).toBe(500);
  });

  it("量到了就夹（跟 clampRightWidth 一致）", () => {
    expect(dockWidth(1677, 620)).toBe(620);
    expect(dockWidth(727, 620)).toBe(342);
    expect(dockWidth(300, 620)).toBe(0);
  });
});

/**
 * ⭐ **判据搬家**（#851 A 方案）：这三条原本由 `layout.svelte.ts` 的测试守着，
 * 但那 store 零生产消费者 —— 真正在存的是 `DockPane`。搬到这里之后：
 * 判据只有一份，而且守的就是生产路径上那个函数。
 */
describe("persistRightWidth —— 右栏宽度的持久化语义（#851 从 layout.svelte.ts 迁来）", () => {
  it("夹到动态上限再存（不原样存）", () => {
    // stage 727 ⇒ upper = 727 - 375 - 10 = 342
    expect(persistRightWidth(727, 620)).toBe("342");
  });

  it("⭐ 存的是夹完的值，不是原始值（换窗口不会突然变宽）", () => {
    // 窄窗口（stage 664 ⇒ upper 279）里拖到 999 ⇒ 存 279，不存 999
    expect(persistRightWidth(664, 999)).toBe("279");
    // 正对照：同一个 999 在宽窗口（stage 1677 ⇒ upper 1292）下就存 999
    // —— 证明上面那条不是「恒返回小值」的假绿
    expect(persistRightWidth(1677, 999)).toBe("999");
  });

  it("⭐ 放不下时返回 null（= 不写，保留用户上次的意图）", () => {
    // stage 264 放不下（avail = 264 - 385 < 0，夹成 0）
    expect(persistRightWidth(264, 400)).toBeNull();
  });

  it("⚠️ 没量到宽（areaW = 0）也不写 —— 不知道窗口多大，夹它没依据", () => {
    expect(persistRightWidth(0, 620)).toBeNull();
  });

  it("取整存储（拖出来的是小数）", () => {
    expect(persistRightWidth(1677, 620.6)).toBe("621");
    expect(persistRightWidth(1677, 620.4)).toBe("620");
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


describe("dockPresentation —— 哪个档用哪种画法（v18）", () => {
  it("large ⇒ 内联一栏（窗口够宽，右栏占得住自己的位置）", () => {
    expect(dockPresentation("large")).toBe("column");
  });

  it("medium / small ⇒ 抽屉（放不下就是放不下，别硬挤聊天）", () => {
    expect(dockPresentation("medium")).toBe("drawer");
    expect(dockPresentation("small")).toBe("drawer");
  });

  it("档位边界对上：1008 一栏，1007 抽屉（跟 tierOfWindow 同源）", () => {
    expect(dockPresentation(tierOfWindow(WINDOW_LARGE_IN))).toBe("column");
    expect(dockPresentation(tierOfWindow(WINDOW_LARGE_IN - 1))).toBe("drawer");
  });
});

describe("shouldCollapseOnTierChange —— 只在大档掉下来那一瞬替用户收", () => {
  it("⭐⭐ large → medium：收起（空间没了，把「打开」留给用户点）", () => {
    expect(shouldCollapseOnTierChange("large", "medium", false)).toBe(true);
  });

  it("large → small：同样收起", () => {
    expect(shouldCollapseOnTierChange("large", "small", false)).toBe(true);
  });

  it("⭐ 已经收起了就别再 toggle —— 那会把用户的「关」翻成「开」", () => {
    expect(shouldCollapseOnTierChange("large", "medium", true)).toBe(false);
  });

  it("⭐ medium → small：**不**收（用户在中档主动点开的抽屉，不该被抢走）", () => {
    expect(shouldCollapseOnTierChange("medium", "small", false)).toBe(false);
  });

  it("任何 → large：不收（越拉越宽，没有理由收）", () => {
    expect(shouldCollapseOnTierChange("medium", "large", false)).toBe(false);
    expect(shouldCollapseOnTierChange("large", "large", false)).toBe(false);
  });

  it("⭐ 首帧（prev=null）：不收 —— 还不知用户是怎么过来的", () => {
    expect(shouldCollapseOnTierChange(null, "medium", false)).toBe(false);
    expect(shouldCollapseOnTierChange(null, "small", false)).toBe(false);
  });

  it("跑一遍完整的一串窗口宽：只有「掉出大档」那一次会收", () => {
    // 1600 → 900 → 600 → 1600 → 900
    const widths = [1600, 900, 600, 1600, 900];
    let tier: Tier | null = null;
    const collapses: number[] = [];
    widths.forEach((w, i) => {
      const next = nextTierOfWindow(tier, w);
      if (shouldCollapseOnTierChange(tier, next, false)) collapses.push(i);
      tier = next;
    });
    // ⚠️ 只有下标 1（large→medium）和 4（large→medium）—— 2（medium→small）不算
    expect(collapses).toEqual([1, 4]);
  });
});

describe("dockOpensByDefault —— 这个档位能不能直接开（不再回答「要不要开」）", () => {
  it("large ⇒ 允许（内联一栏，不挤聊天区）", () => {
    expect(dockOpensByDefault("large")).toBe(true);
  });

  it("⭐ medium / small ⇒ 不允许（抽屉会盖住聊天）", () => {
    expect(dockOpensByDefault("medium")).toBe(false);
    expect(dockOpensByDefault("small")).toBe(false);
  });

  it("跟 dockPresentation 对齐：只有「柱」才允许直接开", () => {
    for (const tier of ["large", "medium", "small"] as const) {
      expect(dockOpensByDefault(tier)).toBe(dockPresentation(tier) === "column");
    }
  });
});

/**
 * ⭐⭐ **#1291 —— 默认收起 + 偏好持久化。**
 *
 * 这里的判据都是**四态**（开/关/不动）且必须分开报：
 * 写成 `shouldClose` 布尔时，「偏好开 + 大档 + 收起」与「偏好收 + 收起」
 * 都返回 false，而那两件事需要相反的动作（一个开、一个不动）。
 */
describe("paneActionOnPrefLoaded —— 偏好就位后开 / 收 / 不动（#1291）", () => {
  it("⭐ 没设过偏好（false）⇒ 任何档位都收起", () => {
    expect(paneActionOnPrefLoaded("large", false, false)).toBe("close");
    expect(paneActionOnPrefLoaded("medium", false, false)).toBe("close");
    expect(paneActionOnPrefLoaded("small", false, false)).toBe("close");
  });

  it("⭐ 偏好开 + 大档 + 当前收起 ⇒ **开**（这就是「重启后该展开」那支）", () => {
    expect(paneActionOnPrefLoaded("large", true, true)).toBe("open");
  });

  it("⭐ 偏好开 + 中/小档 ⇒ 不动（抽屉会盖住聊天，留给用户点）", () => {
    expect(paneActionOnPrefLoaded("medium", true, true)).toBe("none");
    expect(paneActionOnPrefLoaded("small", true, true)).toBe("none");
  });

  it("已经收着且该收 ⇒ 不动（幂等：重复应用不能把「关」翻成「开」）", () => {
    for (const tier of ["large", "medium", "small"] as const) {
      expect(paneActionOnPrefLoaded(tier, true, false)).toBe("none");
    }
  });

  it("已经开着且偏好是开 ⇒ 不动（别抢用户刚点开的那一下）", () => {
    for (const tier of ["large", "medium", "small"] as const) {
      expect(paneActionOnPrefLoaded(tier, false, true)).toBe("none");
    }
  });

  /**
   * ⭐ **判据的反向对照**：`open` 只能出现在「偏好开 + 大档 + 收起」那一格。
   *
   * 扫全部 12 格（3 档 × 2 collapsed × 2 pref），断言 `open` 恰好出现一次 ——
   * 这比逐条正例硬：少一格（漏了 big 档）、多一格（中小档也开）都会红。
   */
  it("⭐ 全格扫描：12 格里 `open` 恰好一次（多一格 / 少一格都红）", () => {
    const opens: string[] = [];
    for (const tier of ["large", "medium", "small"] as const) {
      for (const collapsed of [true, false]) {
        for (const wantOpen of [true, false]) {
          if (paneActionOnPrefLoaded(tier, collapsed, wantOpen) === "open") {
            opens.push(`${tier}/collapsed=${collapsed}/want=${wantOpen}`);
          }
        }
      }
    }
    expect(opens).toEqual(["large/collapsed=true/want=true"]);
  });
});
