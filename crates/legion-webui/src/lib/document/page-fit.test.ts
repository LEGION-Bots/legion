/**
 * `fitPageScale` —— 「PDF 页在右栏里该多大」的判据（纯函数）。
 *
 * ## 为什么这条值得单独测
 *
 * 改之前右栏里 PDF 是**必然**横向滚动的：页 765px、正文区 322px（标注面板占列）。
 * 修法是把 scale 压到装得下 —— 而这件事的失败模式**全是静默的**：
 *
 * - 缩太多 ⇒ 页面缩成一条缝，字看不见，但布局没坏、控制台不报错
 * - 不缩 ⇒ 横向滚动，看起来像「文档太宽」，其实是我们的问题
 * - 量不到宽时瞎算 ⇒ 0.6 钳位下限，看起来像个合法缩放值
 *
 * 所以这里钉的是**三条边界**：只缩不放、量不到不动、下限钳位。
 */
import { describe, expect, it } from "vitest";
import {
  MIN_SCALE,
  PAGE_BASE_WIDTH,
  PAGE_SIDE_PADDING,
  fitPageScale,
  fitScaleFor,
  shouldAutoFit,
} from "./page-fit";

/** 100% 对应的 scale（跟 `DocViewer` 的 `BASE_SCALE` 同值）。 */
const BASE = 1.25;

describe("fitPageScale —— 右栏里把页压到装得下", () => {
  it("⭐ 右栏实测宽（622）⇒ 缩放后页宽**装得进**容器", () => {
    const s = fitPageScale(622, BASE);
    const pageW = PAGE_BASE_WIDTH * s;
    expect(pageW).toBeLessThanOrEqual(622);
    // 别缩得过分：至少占容器的一半（否则等于白占空间）
    expect(pageW).toBeGreaterThan(622 / 2);
  });

  it("⭐ 只缩不放：容器再宽也不超过 BASE（外部窗口 1100 不该变 150%）", () => {
    for (const w of [1100, 1600, 2400]) {
      expect(fitPageScale(w, BASE)).toBe(BASE);
    }
  });

  it("⭐ 量不到宽（0 / 负数）⇒ 原样返回，不瞎算", () => {
    /**
     * 这条防的是「首帧 layout 还没好」那种情况。真瞎算的话
     * `(0 - 24) / 612` = -0.039 ⇒ 钳到 0.6 ⇒ PDF 缩成一条缝，
     * 而且**没有任何东西报错**。
     */
    expect(fitPageScale(0, BASE)).toBe(BASE);
    expect(fitPageScale(-100, BASE)).toBe(BASE);
    expect(fitPageScale(Number.NaN, BASE)).toBe(BASE);
  });

  it("有下限：极窄容器不会缩到看不清（钳在 MIN_SCALE）", () => {
    expect(fitPageScale(200, BASE)).toBe(MIN_SCALE);
    expect(fitPageScale(1, BASE)).toBe(MIN_SCALE);
  });

  it("留下左右呼吸（页宽 = 容器宽 − 两侧 padding，不贴边）", () => {
    const w = 700;
    const s = fitPageScale(w, BASE);
    const pageW = PAGE_BASE_WIDTH * s;
    // 至少留出两侧 padding 的量（取整误差容 2px）
    expect(w - pageW).toBeGreaterThanOrEqual(PAGE_SIDE_PADDING * 2 - 2);
  });

  it("结果保留两位小数（`zoomPct` 要显示整数，别带出 0.9771123）", () => {
    const s = fitPageScale(622, BASE);
    expect(Number(s.toFixed(2))).toBe(s);
  });
});

describe("shouldAutoFit —— 什么时候该替用户装进容器", () => {
  it("右栏 + 没手动缩放过 + 量到宽 ⇒ 算", () => {
    expect(shouldAutoFit(false, true, 622)).toBe(true);
  });

  it("⭐ 量不到宽（0）⇒ **不算**（否则「第一次没赶上布局」= 「永远不 fit」）", () => {
    /**
     * 真机抓到的：HMR 后第一次 mount，`pagesEl.clientWidth` 是 0。
     * 当时我把「算过了」的旗子无条件立起来 ⇒ PDF 停在 125%（765px）横向滚，
     * 而用户不操作的话下一次 `buildPages()` 永远不来。
     */
    expect(shouldAutoFit(false, true, 0)).toBe(false);
    expect(shouldAutoFit(false, true, -1)).toBe(false);
  });

  it("⭐ 用户手动缩放过 ⇒ 不再动（自动覆盖用户操作最气人）", () => {
    expect(shouldAutoFit(true, true, 622)).toBe(false);
    expect(shouldAutoFit(true, true, 400)).toBe(false);
  });

  it("⭐ 容器宽变了也要**继续**算（窗口拉窄后不重新 fit 是另一个真机 bug）", () => {
    /**
     * `DockPane` 在 1008px 上下切形态时**不会重新挂载**（同一实例只切 CSS），
     * 所以「算过一次就立旗」的写法跟不住 —— 622 → 562 之后页 743px 溢出容器。
     * 判据改成「用户手动缩放过吗」才对容器宽变化免疫。
     */
    expect(shouldAutoFit(false, true, 622)).toBe(true);
    expect(shouldAutoFit(false, true, 562)).toBe(true);
    expect(shouldAutoFit(false, true, 380)).toBe(true);
  });

  it("外部窗口（overlay）⇒ 不 fit（那边 1100 宽，125% 正好）", () => {
    expect(shouldAutoFit(false, false, 1100)).toBe(false);
  });
});

/**
 * `fitScaleFor` —— **按实测纸宽**算，不写死纸张规格（2026-11-28，docx 落地时抽的）。
 *
 * ## 为什么这条非抽不可
 *
 * `fitPageScale` 把 `PAGE_BASE_WIDTH`（612pt，US Letter）写死在公式里。
 * PDF 只有这一种纸，所以一直没事 —— docx 进来就不行了：**同一批真 Word 文件的
 * 纸宽就不一样**（实测 A4 794px / Letter 708px / 719px）。
 *
 * 写死一个数的失败模式又是静默的：缩多了只是「字小一点」，缩少了是「横向滚动」，
 * 两种都不报错。所以这里钉的是**「纸宽进公式」这件事本身**。
 */
describe("fitScaleFor —— 纸宽是入参，不是常数", () => {
  it("⭐ 同样的容器，纸越宽缩得越小（纸宽真的进了公式）", () => {
    const s708 = fitScaleFor(708, 622, 1);
    const s794 = fitScaleFor(794, 622, 1);
    const s900 = fitScaleFor(900, 622, 1);
    expect(s708).toBeGreaterThan(s794);
    expect(s794).toBeGreaterThan(s900);
  });

  it("⭐ 三条真样本纸宽都要**装得进** 622（这是它存在的理由）", () => {
    for (const paperW of [708, 719, 794]) {
      const s = fitScaleFor(paperW, 622, 1);
      const shown = paperW * s;
      expect(shown).toBeLessThanOrEqual(622);
      // 别缩得过分：至少占容器一半以上（否则等于白占空间）
      expect(shown).toBeGreaterThan(622 / 2);
    }
  });

  it("只缩不放：容器比纸宽也不超过 baseScale", () => {
    for (const w of [900, 1200, 2000]) {
      expect(fitScaleFor(794, w, 1)).toBe(1);
    }
  });

  it("量不到纸宽 / 容器宽 ⇒ **原样返回**（宁可不动，也不给一个看起来合法的瞎值）", () => {
    expect(fitScaleFor(0, 622, 1)).toBe(1);
    expect(fitScaleFor(-1, 622, 1)).toBe(1);
    expect(fitScaleFor(794, 0, 1)).toBe(1);
    expect(fitScaleFor(794, -1, 1)).toBe(1);
    expect(fitScaleFor(Number.NaN, 622, 1)).toBe(1);
  });

  it("下限钳位：窄到离谱也不低于 MIN_SCALE（低于它字就没法读了）", () => {
    expect(fitScaleFor(794, 40, 1)).toBe(MIN_SCALE);
  });

  it("⭐ 跟 `fitPageScale` 是同一条公式（PDF 的行为不因为它被抽出来而变）", () => {
    for (const w of [380, 562, 622, 765, 1100]) {
      expect(fitPageScale(w, BASE)).toBe(fitScaleFor(PAGE_BASE_WIDTH, w, BASE));
    }
  });
});
