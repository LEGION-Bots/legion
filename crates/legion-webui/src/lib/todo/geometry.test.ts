import { describe, expect, it } from "vitest";
import { hitTest, MAX_VERTICAL_TOLERANCE_PX, type ZoneRect } from "./geometry";

/**
 * 这组测试的**主要目的不是覆盖率，是钉住一条真实教训**：
 *
 * > 2026-10-19 慢通道（煊实测）：「拖到有 list 的组能进去，**空组不行**。」
 *
 * 空组只有一个组行的高度（~32px），鼠标偏一点就落空 ⇒ 加了「取垂直最近」的容错。
 *
 * ⚠️ **为什么非要写成测试**：这段容错此前只有 `TodoPanel.svelte` 里一段注释在守。
 * 注释不会失败。将来谁重构把那段 `let best = ...` 循环删掉，
 * 代码照样编译、其它测试照样绿、快通道照样点得动 ——
 * **只有慢通道、只有真去拖一个空组，才会发现**。
 * 下面「② 容错」那组用例就是那道闸门。
 */

// ───────────── 夹具 ─────────────

/** 造一个矩形：给 left/top + 宽高，省得手算 right/bottom */
function rect(
  id: string,
  left: number,
  top: number,
  width: number,
  height: number,
): ZoneRect {
  return { id, left, right: left + width, top, bottom: top + height };
}

/**
 * 真实的组布局：垂直排列、互不重叠、宽度相同。
 *
 * ⚠️ `empty` 高度 **32**（空组 = 只有一个组头的高度）、`full` 高度 **140**
 * —— 这个高度差正是那个 bug 的成因，测试里要保留它，别为了「好看」把两者写成一样高。
 */
const empty = rect("empty", 100, 100, 300, 32);
const full = rect("full", 100, 200, 300, 140);

// ───────────── ① 精确命中 ─────────────

describe("hitTest · ① 精确命中", () => {
  it("点在矩形内 → 返回那个矩形", () => {
    expect(hitTest([empty, full], 150, 110)).toBe("empty");
    expect(hitTest([empty, full], 150, 250)).toBe("full");
  });

  it("边界值算命中（左/右/上/下四边都含）", () => {
    // 空组 empty: left=100 right=400 top=100 bottom=132
    expect(hitTest([empty], 100, 100)).toBe("empty");
    expect(hitTest([empty], 400, 132)).toBe("empty");
    expect(hitTest([empty], 100, 132)).toBe("empty");
    expect(hitTest([empty], 400, 100)).toBe("empty");
  });

  it("边界外一像素就不算精确命中（回到容错逻辑，见下组）", () => {
    // x=99 在水平范围外 ⇒ 连容错也不考虑 ⇒ null
    expect(hitTest([empty], 99, 110)).toBeNull();
  });
});

// ───────────── ② 容错（⭐ 这条就是 2026-10-19 那个 bug） ─────────────

describe("hitTest · ② 容错：取垂直最近（钉住 2026-10-19「空组拖不进去」）", () => {
  /**
   * ⭐ **本条是整个文件存在的理由。**
   *
   * 场景还原：鼠标停在空组 `empty` 的**正下方 10px** 处（y=142，组底是 132）。
   *
   * - 没有容错时（= 只有 ① 的旧实现）：返回 `null` ⇒ 松手什么都不发生
   *   ⇒ 用户看到的就是「空组拖不进去」
   * - 有容错时：垂直距离 10px ≤ 40 ⇒ 命中 `empty`
   *
   * ⚠️ 断言写的是 **`toBe("empty")`**，不是 `not.toBeNull()`：
   * 必须同时钉住「命中了**哪个**」—— 不然将来容错退化成「随便返回一个」也能过。
   */
  it("鼠标在空组下方 10px（原 bug 的现场）→ 命中空组，不是 null", () => {
    // empty: top=100 bottom=132；y=142 ⇒ 垂直距离 10
    expect(hitTest([empty], 150, 142)).toBe("empty");
  });

  it("鼠标在空组上方 10px → 同样命中空组", () => {
    // y=90 ⇒ 距 top(100) 10px
    expect(hitTest([empty], 150, 90)).toBe("empty");
  });

  it("多个候选都够得着 → 取垂直距离**最近**的，不是第一个", () => {
    // y=190：距 empty.bottom(132) = 58（超出容错）；距 full.top(200) = 10
    // ⇒ 只有 full 在容错内 ⇒ 命中 full
    expect(hitTest([empty, full], 150, 190)).toBe("full");

    // y=180：距 empty = 48（超）；距 full = 20 ⇒ full
    expect(hitTest([empty, full], 150, 180)).toBe("full");

    // ⭐ 反过来排布：先近后远，证明不是「返回第一个在容错内的」
    // 造两个矩形，y 同时够得着，且**靠后的那个更近**
    const a = rect("a", 100, 0, 300, 20); // bottom=20
    const b = rect("b", 100, 40, 300, 20); // top=40
    // y=35：距 a 的 bottom = 15；距 b 的 top = 5 ⇒ 取 b（即使 a 排在前面）
    expect(hitTest([a, b], 150, 35)).toBe("b");
  });

  it("垂直距离**相同**时取靠前的那个（保持原实现的 tie-break）", () => {
    const a = rect("a", 100, 0, 300, 20); // bottom=20
    const b = rect("b", 100, 60, 300, 20); // top=60
    // y=40：距 a = 20，距 b = 20 ⇒ 相同 ⇒ 取先出现的 a
    expect(hitTest([a, b], 150, 40)).toBe("a");
  });

  /**
   * ⚠️ **这组刻意用「写死的数字」，不用 `MAX_VERTICAL_TOLERANCE_PX` 常量。**
   *
   * 为什么（2026-10-25 实测发现的一个真漏洞）：
   * 我最初写的是 `hitTest([empty], 150, 132 + MAX_VERTICAL_TOLERANCE_PX + 1)`。
   * 把阈值从 40 改成 **500** 跑一遍 —— **12 条全绿**。
   * 因为它俩一起变了：断言写的是「比常量多 1」，常量改成 500 就等于断言
   * 「比 500 多 1」，**测试跟着实现在跑**，恒真。
   *
   * ⇒ 容错距离是**产品意图**（「一个组行多一点」），必须由测试**独立钉住**，
   *    不能从实现里引用。所以这里写死 40 / 41 / 60。
   *
   * （保留常量本身的导出：组件那边不读它，但它是文档和「调参入口」；
   *  另有一条用例断言它确实是 40，双保险。）
   */
  it("容错距离就是 40px（产品意图：一个组行 ~32px 再宽容一点）", () => {
    expect(MAX_VERTICAL_TOLERANCE_PX).toBe(40);
  });

  it("超过容错距离（>40px）就不命中 —— 容错有边界，不是无限吸附", () => {
    // empty.bottom = 132
    // y = 173：距 empty 41px（> 40 ⇒ 不吸附）；距 full.top(200) 27px（≤ 40 ⇒ 命中）
    // ⚠️ 断言是 "full" 而不是 null —— 同时证明「不是把所有候选一起放宽」
    expect(hitTest([empty, full], 150, 173)).toBe("full");

    // 只有一个矩形时，41px ⇒ null
    expect(hitTest([empty], 150, 173)).toBeNull();

    // 边界值：正好 40px 仍然命中（实现里是 `dist > 40` 才 continue）
    expect(hitTest([empty], 150, 172)).toBe("empty");
  });

  it("⭐ 不会被很远的组吸走（阈值从 40 改大就会红）", () => {
    // 60px 之外的矩形不该命中 —— 这是「调大容错 = 用户在两行之间松手意外落组」的防线。
    // 实测过的反例：把 MAX_VERTICAL_TOLERANCE_PX 改成 500，这一条会红。
    expect(hitTest([empty], 150, empty.bottom + 60)).toBeNull();
    expect(hitTest([empty], 150, empty.top - 60)).toBeNull();
  });

  it("⭐ 水平范围外 → null（容错**不能**横向乱吸附）", () => {
    // y 落在 empty 的垂直容错内（142），但 x=50 在左边框(100)之外
    expect(hitTest([empty], 50, 142)).toBeNull();
    expect(hitTest([empty], 450, 142)).toBeNull();
  });
});

// ───────────── ③ 退化输入 ─────────────

describe("hitTest · ③ 退化输入", () => {
  it("空矩形列表 → null（不抛异常）", () => {
    expect(hitTest([], 0, 0)).toBeNull();
    expect(hitTest([], 150, 110)).toBeNull();
  });

  it("全都不在容错内 → null", () => {
    expect(hitTest([empty, full], 150, 5000)).toBeNull();
  });

  it("单个矩形：点在内部/上方/下方/水平外，四种都对", () => {
    expect(hitTest([empty], 200, 116)).toBe("empty"); // 内
    expect(hitTest([empty], 200, 95)).toBe("empty"); // 上方 5px
    expect(hitTest([empty], 200, 140)).toBe("empty"); // 下方 8px
    expect(hitTest([empty], 10, 116)).toBeNull(); // 水平外
  });
});
