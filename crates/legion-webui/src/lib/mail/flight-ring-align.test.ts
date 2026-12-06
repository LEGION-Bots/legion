/**
 * ⭐ **落点亮环（.ring）的圆心必须钉在锚点＝头像中心，不能偏右**
 *
 * ## 现场（改前，真机报「光环没对准 avatar、在右边」）
 *
 * `.landing` 是 0×0（两个子元素 .ring / .bubble 都 position:absolute 脱离文档流），
 * 所以 `.landing { transform: translate(-50%,-50%); }` 对 0 尺寸无效 —— 居中等于没做。
 * `.ring` 水平走 static position 落在 content-box 起点，环心 = 锚点 + 半径(20px) ⇒ 偏右 20px。
 * 垂直方向 dy 已由 flex 容器的 align-items:center 归零，只有水平出事。
 *
 * ## 判据（可算成一个数，verify-discipline 坑 16b）
 *
 * 用真 Edge + CSS 几何探针量 .ring 圆心相对锚点：
 *   改前 dx=+20px, dy=0  →  加 margin-left:-20px 后 dx=0, dy=0。
 * 修法沿用 orb 的负 margin 同款手法（把元素圆心钉到定位坐标）。
 *
 * ## ⚠️ 它测不到什么（别拿它当验收）
 *
 * · **测不到真实几何** —— 本仓库没 jsdom，getBoundingClientRect 在测试里返回 0。
 *   真实 dx=20→0 是 CSS 几何探针量出来的（PR 正文有数据）。
 *   本测试只钉「源码里这条负 margin 没被删/没被改回去」这条 Contract。
 * · **测不到动画好不好看** —— 环的视觉靠截图。
 *
 * ⚠️ 本仓库**没装 `@types/node`**，同样的取舍和写法见 `flight-anchor.test.ts`。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const read = (rel: string) =>
  readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/**
 * 剥掉注释，只留真代码。
 * MailFlightOverlay.svelte 里那段踩坑注释大段复述了 `margin-left:-20px` /
 * `dx=20→0`，不剥的话断言会命中注释 ⇒ 恒绿（假绿）。
 * 同一个坑见 `flight-anchor.test.ts` / `chief-crown-align.test.ts`。
 */
function stripComments(s: string): string {
  return s
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const OVERLAY = stripComments(
  read("../components/MailFlightOverlay.svelte"),
);

/** 切出 `.ring { … }` 块到下一个 `}` 为止。 */
function ringBlock(src: string): string {
  const start = src.indexOf(".ring {");
  expect(start).toBeGreaterThan(-1);
  const end = src.indexOf("}", start);
  expect(end).toBeGreaterThan(start);
  return src.slice(start, end);
}

describe("传呼飞行 · 落点亮环圆心钉在头像中心", () => {
  const ring = ringBlock(OVERLAY);

  it(".ring 有 margin-left:-20px（环半径，把环心从 +20px 拉回锚点）", () => {
    // 只认真正的 margin-left 声明，值必须是 -20px（40px 环的半径）。
    // 剥过注释，所以注释里复述的 -20px 不会命中。
    expect(ring).toMatch(/margin-left:\s*-20px/);
  });

  it(".ring 仍是 40×40 圆（负 margin 依赖这个半径，尺寸变了偏移也得变）", () => {
    expect(ring).toMatch(/width:\s*40px/);
    expect(ring).toMatch(/height:\s*40px/);
  });
});
