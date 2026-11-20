// ⚠️ 本仓库没装 `@types/node`（`tsconfig` 只 include `src`）—— 同样的取舍见
//    `src/lib/markdown/bubble-css.test.ts` 的注释。这个测试跑在 node 环境，
//    运行时没问题，只是 tsc 不认识 `node:` 模块。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
// @ts-expect-error —— TS2307：找不到模块 "node:path"（运行时存在，见上）
import { dirname, join } from "node:path";
import { describe, expect, it } from "vitest";
import {
  GAUGE_ARC,
  GAUGE_CX,
  GAUGE_CY,
  GAUGE_DEG_FROM,
  GAUGE_DEG_TO,
  NEEDLE_LEN,
  effortGaugeSvg,
  effortLevel,
  effortNeedleAngle,
  polar,
} from "./effort-gauge";

describe("effortLevel —— 档位字符串 → 0..4", () => {
  it("五档按顺序映射到 0..4", () => {
    expect(effortLevel("minimal")).toBe(0);
    expect(effortLevel("low")).toBe(1);
    expect(effortLevel("medium")).toBe(2);
    expect(effortLevel("high")).toBe(3);
    expect(effortLevel("xhigh")).toBe(4);
  });

  it("null / undefined / 空串都是「不设」，不是第 0 档", () => {
    // ⚠️ 这条是核心：`null` 如果掉进 `minimal` 那档，
    //    界面就会把「没设定」画成「极简」—— 一个谎。
    expect(effortLevel(null)).toBeNull();
    expect(effortLevel(undefined)).toBeNull();
    expect(effortLevel("")).toBeNull();
  });

  it("不认识的档位当「不设」，不硬塞进某一档", () => {
    // 上游协议加了新值（比如 `"ultra"`）时，宁可显示「没设定」，
    // 也不要显示成「极简」或「极高」—— 编一个近似的档位比承认不知道更糟。
    expect(effortLevel("ultra")).toBeNull();
    expect(effortLevel("MINIMAL")).toBeNull(); // 大小写敏感，不做猜测
  });
});

describe("effortNeedleAngle —— 指针指向", () => {
  it("五档勾在 150°→390° 上，均匀分四段", () => {
    expect(effortNeedleAngle(0)).toBe(150);
    expect(effortNeedleAngle(1)).toBe(210);
    expect(effortNeedleAngle(2)).toBe(270);
    expect(effortNeedleAngle(3)).toBe(330);
    expect(effortNeedleAngle(4)).toBe(390);
  });

  it("「不设」没有指针（null，不是 0°）", () => {
    // ⚠️ 返回 0 会被画成一根指向右上的指针 —— 那是「一档」，不是「没档」。
    expect(effortNeedleAngle(null)).toBeNull();
  });

  it("中档正上、极简左下、极高右下", () => {
    // y 轴向下：270° 是正上，所以中档的指针尖端应该 x=圆心、y<圆心
    const mid = polar(effortNeedleAngle(2)!, NEEDLE_LEN);
    expect(mid.x).toBeCloseTo(GAUGE_CX, 6);
    expect(mid.y).toBeLessThan(GAUGE_CY);

    const min = polar(effortNeedleAngle(0)!, NEEDLE_LEN);
    expect(min.x).toBeLessThan(GAUGE_CX);
    expect(min.y).toBeGreaterThan(GAUGE_CY);

    const max = polar(effortNeedleAngle(4)!, NEEDLE_LEN);
    expect(max.x).toBeGreaterThan(GAUGE_CX);
    expect(max.y).toBeGreaterThan(GAUGE_CY);
  });

  it("越界值被夹住，指针不会转出表盘", () => {
    expect(effortNeedleAngle(99)).toBe(GAUGE_DEG_TO);
    expect(effortNeedleAngle(-3)).toBe(GAUGE_DEG_FROM);
  });
});

describe("effortGaugeSvg —— 图形", () => {
  it("不设：只有一条虚线弧，没有指针（line）也没有轴心（circle）", () => {
    const svg = effortGaugeSvg(null);
    expect(svg.match(/<path /g)?.length).toBe(1);
    expect(svg).not.toContain("<line");
    expect(svg).not.toContain("<circle");
    expect(svg).toContain('stroke-dasharray="2.4 2.2"');
  });

  it("有档位：轨道 + 指针 + 轴心，指针从圆心出发", () => {
    const svg = effortGaugeSvg(2);
    expect(svg.match(/<path /g)?.length).toBe(1);
    expect(svg).toContain(`<line x1="${GAUGE_CX}" y1="${GAUGE_CY}"`);
    expect(svg).toContain("<circle");
    // 中档 = 正上：x 跟圆心一样，y 小（屏幕坐标）
    expect(svg).toContain('x2="12" y2="5.8"');
  });

  it("六种状态两两不同 —— 否则界面上分不出档", () => {
    const all = [null, 0, 1, 2, 3, 4].map((lv) => effortGaugeSvg(lv));
    expect(new Set(all).size).toBe(6);
  });

  it("相邻两档的指针尖端至少差 4px（16px 图标下的可分辨下限）", () => {
    // ⚠️ 这条钉的是「五档不能挤成一坨」：
    //    相邻档之间尖端位移 = 2·r·sin(30°) = 8.2（viewBox 单位）
    //    viewBox 24 → 16px 是 ×2/3 ⇒ 约 5.5px。小于 4px 就该考虑减档或加区别了。
    const tips = [0, 1, 2, 3, 4].map((l) => polar(effortNeedleAngle(l)!, NEEDLE_LEN));
    for (let i = 1; i < tips.length; i++) {
      const d = Math.hypot(tips[i].x - tips[i - 1].x, tips[i].y - tips[i - 1].y);
      expect(d * (16 / 24)).toBeGreaterThan(4);
    }
  });

  it("尺寸参数真的进了 width/height", () => {
    expect(effortGaugeSvg(2, 16)).toContain('width="16" height="16"');
    expect(effortGaugeSvg(2, 22)).toContain('width="22" height="22"');
  });

  it("不对读屏器抢话（aria-hidden）—— 语义在按钮的 aria-label 上", () => {
    expect(effortGaugeSvg(2)).toContain('aria-hidden="true"');
  });

  it("颜色走 currentColor，不写死任何一个 CSS 变量", () => {
    // ⚠️ 写死 var(--text-2) 的话，这枚图标搬到菜单/设置页就带着旧颜色过去了。
    const svg = effortGaugeSvg(3);
    expect(svg).toContain('stroke="currentColor"');
    expect(svg).not.toContain("var(--");
  });
});

describe("表盘几何 —— 跟 lucide `gauge` 不许漂", () => {
  /**
   * ⚠️ 这条为什么值得单独一个测试：
   *
   * `GAUGE_ARC` 是**逐字抄** lucide `gauge` 的路径数据，圆心 (12,14) 和半径 10
   * 是**从这条弧反推**的。抄错一个数字，图形仍然「长得像个仪表」，
   * 但指针跟表盘就对不上了 —— 表现只是「指针尖端稍微穿出/缩进表盘」，
   * 肉眼看不出来。
   *
   * ⇒ 拿 lucide 的原文件对一遍。它改了我们立刻知道。
   */
  const lucideGauge = (() => {
    const here = dirname(fileURLToPath(import.meta.url));
    const p = join(
      here,
      "../../../node_modules/@lucide/svelte/dist/icons/gauge.svelte",
    );
    return readFileSync(p, "utf8");
  })();

  it("GAUGE_ARC 逐字出现在 lucide gauge 的源码里", () => {
    expect(lucideGauge).toContain(GAUGE_ARC);
  });

  it("弧的起点真的落在 r=10 的圆上（圆心/半径没算错）", () => {
    // 从路径数据里抠出起点 (3.34, 19) 和半径，自己算距离 —— 不是抄常量，是验常量。
    const m = /^M([\d.]+) ([\d.]+)a(\d+(?:\.\d+)?)/.exec(GAUGE_ARC);
    expect(m).not.toBeNull();
    const [, sx, sy, r] = m!;
    expect(Number(r)).toBe(10);
    const d = Math.hypot(Number(sx) - GAUGE_CX, Number(sy) - GAUGE_CY);
    expect(d).toBeCloseTo(Number(r), 1); // 3.34 是 lucide 四舍五入过的
  });

  it("指针尖端落在表盘内侧（不穿出弧、也不缩进太多）", () => {
    // 表盘 r=10、线宽 2 ⇒ 内沿约 r=9。指针 8.2 应该稳稳在圈内且离内沿不远。
    expect(NEEDLE_LEN).toBeLessThan(9);
    expect(NEEDLE_LEN).toBeGreaterThan(7);
  });
});
