import { describe, expect, it } from "vitest";
import SVG from "../../../src-tauri/icons/legion-icon.svg?raw";
import { LEGION_MARK, LEGION_MARK_GEOMETRY } from "./icons";

/**
 * `LEGION_MARK`（UI 里的品牌标记）跟 `legion-icon.svg`（应用图标）**几何对得上吗**。
 *
 * ## 为什么值得一条测试
 *
 * 同一个品牌图形存了两份表达，是这类资产的常态：图标要渐变+底色（自带画布），
 * UI 标记要单色 `currentColor`（叠在别人的底色上）。两份**必须**同构，但
 * 谁也不会在改了图标源之后想起来去改 UI 那份。
 *
 * 而它坏掉的样子没有任何人会发现：**界面上只是「这个标记看着有点不对」**，
 * 没人当 bug 报。⇒ 把「同构」变成一条能红的断言。
 *
 * ⚠️ 这条测试读的是**仓库里的文件**（`src-tauri/icons/legion-icon.svg`），
 *    不是硬编码的期望值 —— 硬编码的话它只能证明「代码没变」，不能证明
 *    「两边还一致」。
 *
 * ⚠️ 读文件走 `?raw` 而不是 `node:fs`：本仓库没装 `@types/node`，
 *    `import "node:fs"` 直接 TS2307（先例：`mermaid-repair-wiring.test.ts`）。
 *    但 `?raw` 有另一个坑：**配错时它安静地返回空串**，后续断言全部变成
 *    「什么都没匹配到」—— 可能一片假绿。所以下面第一条就验「真读到了」。
 */

const svg = SVG;

/** 图标源的画布边长（从 viewBox 取，不写死） */
const vb = /viewBox="0 0 (\d+) (\d+)"/.exec(svg)!;
const VB_W = Number(vb[1]);
const VB_H = Number(vb[2]);
const SCALE = LEGION_MARK_GEOMETRY.size / VB_W;

/** 中心点：取画布中点（图标源里所有几何都居中在这一点） */
const CX = VB_W / 2;
const CY = VB_H / 2;

/** 正多边形：解出所有顶点，返回 (各顶点到中心的距离, 最小距离, 最大距离) */
function polygonRadii(points: string) {
  const pts = points
    .trim()
    .split(/\s+/)
    .map((p) => p.split(",").map(Number) as [number, number]);
  const radii = pts.map(([x, y]) => Math.hypot(x - CX, y - CY));
  return { count: pts.length, min: Math.min(...radii), max: Math.max(...radii) };
}

const polygons = [...svg.matchAll(/<polygon points="([^"]+)"/g)].map((m) => m[1]);
const circles = [...svg.matchAll(/<circle cx="[\d.]+" cy="[\d.]+" r="([\d.]+)"/g)].map((m) => Number(m[1]));

describe("品牌标记 ≠ 应用的图标（几何同构）", () => {
  it("图标源真的读到了（防 `?raw` 空串让后面几条假绿）", () => {
    expect(svg.length).toBeGreaterThan(500);
    expect(svg).toContain("<svg");
    expect(svg).toContain("viewBox=");
    expect(svg).toContain("<polygon");
  });

  it("图标源里有外/内两个多边形 + 若干个圆（前提没被改没）", () => {
    expect(polygons.length, "图标源里应该是「外多边形 + 内多边形」两个").toBe(2);
    expect(circles.length, "图标源里应该是「蜂后 + 三只工蜂」共四个圆").toBeGreaterThanOrEqual(1);
  });

  it("外六边形：正六边形，且半径对得上 LEGION_MARK_GEOMETRY.outerRadius", () => {
    const outer = polygonRadii(polygons[0]);
    expect(outer.count, "六个顶点").toBe(6);
    // 正多边形：各顶点到中心等距（差超过 1 个 512 单位就是画歪了）
    expect(outer.max - outer.min).toBeLessThan(1);
    expect(outer.max * SCALE).toBeCloseTo(LEGION_MARK_GEOMETRY.outerRadius, 4);
  });

  it("内六边形：半径对得上 innerRadius（外 − 内 = 巢室描边宽度）", () => {
    const inner = polygonRadii(polygons[1]);
    expect(inner.count).toBe(6);
    expect(inner.max * SCALE).toBeCloseTo(LEGION_MARK_GEOMETRY.innerRadius, 4);
  });

  it("蜂后：取最大的那个圆，半径对得上 queenRadius", () => {
    const queen = Math.max(...circles) * SCALE;
    expect(queen).toBeCloseTo(LEGION_MARK_GEOMETRY.queenRadius, 4);
  });

  it("⚠️ 工蜂确实小到 16px 下画不出（所以标记里没画它们）", () => {
    // 标记里的字面尺寸是 size-4 = 16px ⇒ 1 个 viewBox 单位 = 16/24 px
    const pxPerUnit = 16 / LEGION_MARK_GEOMETRY.size;
    const workers = circles.filter((r) => r * SCALE < LEGION_MARK_GEOMETRY.queenRadius);
    expect(workers.length, "除了蜂后还应该有工蜂").toBeGreaterThan(0);
    for (const r of workers) {
      // 半径 × 缩放 × 每单位像素 = 屏幕上半径（≤1px 就是糊点，不是图形）
      expect((r * SCALE * pxPerUnit)).toBeLessThan(1);
    }
  });
});

describe("品牌标记本身的形状约定", () => {
  it("24×24 画布、居中、中心在 (12,12)", () => {
    expect(LEGION_MARK).toContain('viewBox="0 0 24 24"');
    expect(LEGION_MARK).toMatch(/<circle cx="12" cy="12"/);
  });

  it("⭐ 单色：不许出现任何字面颜色（否则换主题就烂）", () => {
    expect(LEGION_MARK).not.toMatch(/#[0-9a-f]{3,8}\b/i);
    expect(LEGION_MARK).not.toMatch(/rgba?\(/i);
    expect(LEGION_MARK).toContain('fill="currentColor"');
  });

  it("巢室是「一条 path 两个子路径 + evenodd」⇒ 中间真透明，能透出卡片底色", () => {
    const d = /d="([^"]+)"/.exec(LEGION_MARK)![1];
    expect(d.match(/M/g), "外 + 内 = 两个子路径").toHaveLength(2);
    expect(d.match(/Z/g), "两个子路径都要闭合").toHaveLength(2);
    expect(LEGION_MARK).toContain('fill-rule="evenodd"');
  });

  it("装饰性图形 ⇒ aria-hidden，读屏器不念它", () => {
    expect(LEGION_MARK).toContain('aria-hidden="true"');
  });
});
