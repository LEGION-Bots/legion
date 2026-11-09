import { describe, expect, it } from "vitest";
import {
  DEFAULT_BOTTOM_EPS,
  distanceToBottom,
  isNearBottom,
  isUserIntentScroll,
  nextPinnedIntent,
} from "./follow-bottom.logic";

// ══════════════════════════════════════════════════════════════
// distanceToBottom / isNearBottom —— 基础测量
// ══════════════════════════════════════════════════════════════
describe("distanceToBottom", () => {
  it("滚到底时是 0", () => {
    expect(distanceToBottom({ scrollHeight: 1000, scrollTop: 800, clientHeight: 200 })).toBe(0);
  });

  it("在中间时是正数", () => {
    expect(distanceToBottom({ scrollHeight: 1000, scrollTop: 300, clientHeight: 200 })).toBe(500);
  });

  it("内容比容器矮（不需要滚）时是负数", () => {
    // ⚠️ 这种情况 scrollTop 恒为 0、clientHeight 可能大于 scrollHeight
    expect(distanceToBottom({ scrollHeight: 100, scrollTop: 0, clientHeight: 200 })).toBe(-100);
  });
});

describe("isNearBottom", () => {
  it("默认容差是 8px（小值）", () => {
    expect(DEFAULT_BOTTOM_EPS).toBe(8);
  });

  it("距离 <= eps 算在底部", () => {
    expect(isNearBottom(0)).toBe(true);
    expect(isNearBottom(8)).toBe(true);
    expect(isNearBottom(9)).toBe(false);
  });

  /*
   * ⚠️ 这条断言守的是 #250 那个病：
   * 容差太大（比如 200px）会让用户在底部附近**滚不出去** ——
   * 刚滚开一点就被判定"还在底部"，下一次内容变化又把他拽回来。
   */
  it("容差必须小 —— 用户在底部附近要能滚出去", () => {
    expect(DEFAULT_BOTTOM_EPS).toBeLessThan(50);
    // 滚开 100px 就该算"不在底部"，不管滚轮多灵敏
    expect(isNearBottom(100)).toBe(false);
  });
});

// ══════════════════════════════════════════════════════════════
// isUserIntentScroll —— ⭐ 整套机制的地基
// ══════════════════════════════════════════════════════════════
describe("isUserIntentScroll", () => {
  it("scrollTop 变了 = 用户真的滚了", () => {
    expect(isUserIntentScroll(0, 100)).toBe(true);
    expect(isUserIntentScroll(500, 400)).toBe(true);
  });

  /*
   * ⚠️⚠️ **这条是整个模块存在的理由。**
   *
   * 内容长高时浏览器**不会**改 scrollTop。
   * 所以 scrollTop 没变 ⇒ 这次 scroll 事件不是用户滚出来的。
   *
   * 如果这里判成 true，流式时会反复翻转（见下一个 describe）。
   */
  it("scrollTop 没变 = 内容长高了（不是用户滚的）", () => {
    expect(isUserIntentScroll(500, 500)).toBe(false);
    expect(isUserIntentScroll(0, 0)).toBe(false);
  });
});

// ══════════════════════════════════════════════════════════════
// nextPinnedIntent —— 吸底意图怎么变
// ══════════════════════════════════════════════════════════════
describe("nextPinnedIntent", () => {
  it("用户滚到底部 ⇒ 恢复跟底", () => {
    expect(
      nextPinnedIntent({ prevScrollTop: 0, scrollTop: 800, dist: 0, pinned: false }),
    ).toBe(true);
  });

  it("用户滚离底部 ⇒ 停止跟底（想看历史）", () => {
    expect(
      nextPinnedIntent({ prevScrollTop: 800, scrollTop: 300, dist: 500, pinned: true }),
    ).toBe(false);
  });

  /*
   * ⭐ **最关键的一条**：内容长高不改意图。
   *
   * 场景：用户正看着最新的（pinned=true），流式吐出更多文字 ⇒
   * scrollHeight 变大、dist 从 0 变成 300 —— 但 scrollTop 没动。
   *
   * 这个时候**必须保持 pinned=true**，否则跟底会在第二段文字到达时停住。
   * （这就是 2026-11-08 在 ChatView 上踩到的真机 bug）
   */
  it("内容长高（scrollTop 不变）⇒ 意图不变，哪怕 dist 变大了", () => {
    expect(
      nextPinnedIntent({ prevScrollTop: 500, scrollTop: 500, dist: 300, pinned: true }),
    ).toBe(true);
  });

  it("用户没动手时，意图也不会被内容长高拉走", () => {
    // 反过来也要成立：本来不跟底，内容再长高也不该突然跟底
    expect(
      nextPinnedIntent({ prevScrollTop: 500, scrollTop: 500, dist: 0, pinned: false }),
    ).toBe(false);
  });

  /*
   * ⚠️ 这条把「流式反复翻转」这个病钉死：
   *
   * 模拟一段流式 —— 用户一直没动（scrollTop 恒为 500），
   * 内容是分 5 段长出来的（dist 一直变大）。
   *
   * 如果意图在中间任何一步变成 false，跟底就断了。
   */
  it("模拟流式：dist 持续变大但用户没动 ⇒ 始终跟底", () => {
    let pinned = true;
    const scrollTop = 500;
    // 内容越长，dist 越大
    for (const dist of [0, 50, 200, 600, 1500]) {
      pinned = nextPinnedIntent({ prevScrollTop: scrollTop, scrollTop, dist, pinned });
    }
    expect(pinned).toBe(true);
  });

  it("模拟用户往上看：一旦滚上去就停跟，内容再长也不拽回来", () => {
    let pinned = true;
    // 用户滚上去
    pinned = nextPinnedIntent({ prevScrollTop: 800, scrollTop: 300, dist: 500, pinned });
    expect(pinned).toBe(false);
    // 之后内容继续长高（scrollTop 不变），不该把他拽回去
    for (const dist of [600, 900, 1200]) {
      pinned = nextPinnedIntent({ prevScrollTop: 300, scrollTop: 300, dist, pinned });
    }
    expect(pinned).toBe(false);
  });

  it("eps 可覆盖", () => {
    expect(
      nextPinnedIntent({ prevScrollTop: 0, scrollTop: 800, dist: 40, pinned: false, eps: 50 }),
    ).toBe(true);
    expect(
      nextPinnedIntent({ prevScrollTop: 0, scrollTop: 800, dist: 40, pinned: false, eps: 10 }),
    ).toBe(false);
  });
});
