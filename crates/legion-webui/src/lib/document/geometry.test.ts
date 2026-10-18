import { describe, expect, it } from "vitest";
import {
  bboxOf,
  clientRectToDocRect,
  docPointToViewport,
  docRectToViewport,
  mergeRectsOnSameLine,
  type ViewportLike,
} from "./geometry";

/**
 * 模拟 pdf.js 的视口语义：**scale=1、无旋转**。
 *
 * ⚠️ **不能写成恒等映射** —— pdf.js 的 `convertToPdfPoint` **会翻转 y**
 * （它的 transform 是 `[s, 0, 0, -s, ...]`）。
 * 替身不做这个翻转 ⇒ 测试全绿但真跑全错（第一版就这么踩的）。
 */
function identityViewport(pageHeight = 1000): ViewportLike {
  return {
    convertToPdfPoint: (x, y) => [x, pageHeight - y],
    convertToViewportPoint: (x, y) => [x, pageHeight - y],
  };
}

/**
 * 缩放 k 倍的视口（pdf 坐标 × k = 视口坐标；y 方向同样翻转）。
 *
 *   视口 x = pdfX × k        ⇒ pdfX = 视口 x / k
 *   视口 y = (H − pdfY) × k  ⇒ pdfY = H − 视口 y / k
 */
function scaledViewport(k = 2, pageHeight = 1000): ViewportLike {
  return {
    convertToPdfPoint: (x, y) => [x / k, pageHeight - y / k],
    convertToViewportPoint: (x, y) => [x * k, (pageHeight - y) * k],
  };
}

describe("坐标换算（三个坐标系，最容易错的地方）", () => {
  it("屏幕矩形 → 文档坐标：y 必须翻转", () => {
    const vp = identityViewport();
    const pageHeight = 1000;

    // 屏幕上从 y=100（上）到 y=120（下）
    const got = clientRectToDocRect(
      { left: 50, top: 100, right: 200, bottom: 120 },
      0, // pageLeft
      0, // pageTop
      vp,
      pageHeight,
    );

    // PDF 里：屏幕 y=100 → PDF y=900（1000-100）；屏幕 y=120 → PDF y=880
    // 文档坐标（左上）：y0 = 1000 - max(900,880) = 100；y1 = 1000 - min(...) = 120
    expect(got).not.toBeNull();
    const [x0, y0, x1, y1] = got!;
    expect(x0).toBeCloseTo(50);
    expect(y0).toBeCloseTo(100); // ⭐ 没翻转的话这里会是 880
    expect(x1).toBeCloseTo(200);
    expect(y1).toBeCloseTo(120);
  });

  it("页面容器有偏移时，先减掉偏移", () => {
    const vp = identityViewport();
    // 页面容器在屏幕 (300, 400)，选区块在屏幕 (350, 500)-(450, 520)
    const got = clientRectToDocRect(
      { left: 350, top: 500, right: 450, bottom: 520 },
      300,
      400,
      vp,
      1000,
    );
    expect(got).not.toBeNull();
    const [x0, y0, x1, y1] = got!;
    // 视口内 (50,100)-(150,120) → 文档 (50,100)-(150,120)
    expect(x0).toBeCloseTo(50);
    expect(y0).toBeCloseTo(100);
    expect(x1).toBeCloseTo(150);
    expect(y1).toBeCloseTo(120);
  });

  it("缩放视口下坐标正确换算", () => {
    const vp = scaledViewport(2);
    const pageHeight = 1000;
    // 视口 (100,200)-(400,240) → PDF (50,100)-(200,120)
    const got = clientRectToDocRect(
      { left: 100, top: 200, right: 400, bottom: 240 },
      0,
      0,
      vp,
      pageHeight,
    )!;
    expect(got[0]).toBeCloseTo(50);
    expect(got[1]).toBeCloseTo(100);
    expect(got[2]).toBeCloseTo(200);
    expect(got[3]).toBeCloseTo(120);
  });

  it("零面积矩形返回 null（不是画一个看不见的标注）", () => {
    const vp = identityViewport();
    expect(
      clientRectToDocRect({ left: 10, top: 10, right: 10, bottom: 20 }, 0, 0, vp, 1000),
    ).toBeNull();
    expect(
      clientRectToDocRect({ left: 10, top: 10, right: 20, bottom: 10 }, 0, 0, vp, 1000),
    ).toBeNull();
  });

  it("文档坐标 → 视口：同向（都从顶部量），只差一个缩放", () => {
    const pageHeight = 842;
    // ⚠️ 替身的 pageHeight 必须跟这里传的一致 —— 不一致测的就不是同一件事
    const vp = scaledViewport(1.5, pageHeight);
    const original: [number, number, number, number] = [100, 200, 300, 220];

    const [left, top, w, h] = docRectToViewport(original, vp, pageHeight);
    expect(left).toBeCloseTo(150); // 100 × 1.5
    expect(top).toBeCloseTo(300); // 200 × 1.5（文档 y 和视口 y 同向）
    expect(w).toBeCloseTo(300); // (300−100) × 1.5
    expect(h).toBeCloseTo(30); // (220−200) × 1.5
  });

  it("手绘点：文档坐标和视口坐标同向，scale=1 时数值相同", () => {
    // ⭐ 两个翻转互相抵消（转 PDF 时翻一次，转视口时再翻一次）——
    //    所以**最终**看到的和文档坐标一致。这条最容易被"我以为要翻转"搞错。
    const pageHeight = 1000;
    const vp = identityViewport(pageHeight);
    expect(docPointToViewport([100, 200], vp, pageHeight)).toEqual([100, 200]);
  });

  it("往返：文档 → 视口 → 文档", () => {
    const vp = scaledViewport(2.25);
    const pageHeight = 792;
    const src: [number, number, number, number] = [72, 100, 400, 118];
    const [l, t, w, h] = docRectToViewport(src, vp, pageHeight);
    const back = clientRectToDocRect(
      { left: l, top: t, right: l + w, bottom: t + h },
      0,
      0,
      vp,
      pageHeight,
    )!;
    expect(back[0]).toBeCloseTo(src[0], 1);
    expect(back[1]).toBeCloseTo(src[1], 1);
    expect(back[2]).toBeCloseTo(src[2], 1);
    expect(back[3]).toBeCloseTo(src[3], 1);
  });
});

describe("合并同行矩形（选区会被拆成词级碎片）", () => {
  it("同一行的多个碎片合成一个", () => {
    const got = mergeRectsOnSameLine([
      [10, 100, 50, 116],
      [52, 100, 90, 116],
      [92, 100, 140, 116],
    ]);
    expect(got).toHaveLength(1);
    expect(got[0]).toEqual([10, 100, 140, 116]);
  });

  it("不同行不合并", () => {
    const got = mergeRectsOnSameLine([
      [10, 100, 200, 116],
      [10, 120, 150, 136],
    ]);
    expect(got).toHaveLength(2);
  });

  it("跨行选区 → 每行一个矩形", () => {
    const got = mergeRectsOnSameLine([
      [10, 100, 200, 116],
      [202, 100, 260, 116],
      [10, 120, 180, 136],
    ]);
    expect(got).toHaveLength(2);
    expect(got[0]).toEqual([10, 100, 260, 116]);
    expect(got[1]).toEqual([10, 120, 180, 136]);
  });

  it("单个矩形原样返回", () => {
    const r: [number, number, number, number] = [1, 2, 3, 4];
    expect(mergeRectsOnSameLine([r])).toEqual([r]);
  });

  it("空数组不炸", () => {
    expect(mergeRectsOnSameLine([])).toEqual([]);
  });
});

describe("bboxOf —— 一条标注的多个矩形取外接框", () => {
  it("单个矩形就是它自己", () => {
    expect(bboxOf([[72, 88, 380, 106]])).toEqual([72, 88, 380, 106]);
  });

  it("跨行两个矩形 → 并集", () => {
    // 上界取最小、下界取最大：中间的行间空隙也算进框里（这正是为什么
    // **画图不能用它** —— 会把空隙涂上）
    expect(
      bboxOf([
        [72, 100, 400, 116],
        [72, 120, 260, 136],
      ]),
    ).toEqual([72, 100, 400, 136]);
  });

  it("乱序输入也得到同一个框", () => {
    const a: [number, number, number, number] = [10, 50, 20, 60];
    const b: [number, number, number, number] = [0, 0, 5, 5];
    expect(bboxOf([a, b])).toEqual(bboxOf([b, a]));
  });

  it("空集合给全零（调用方自己判空）", () => {
    expect(bboxOf([])).toEqual([0, 0, 0, 0]);
  });
});
