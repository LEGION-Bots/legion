/**
 * lightbox 的**纯函数**测试。
 *
 * ⚠️ 只测不碰 DOM 的那几层：缩放数学、夹取范围、文件名提取。
 *
 * **不测的**（以及为什么）：
 * · 手势绑定（`bindZoom`） —— 要模拟 pointer 事件序列 + `setPointerCapture`，
 *   jsdom 对后者支持不全，写出来的测会**测 jsdom 而不是测我们的代码**
 * · 单例生命周期 —— 同理，靠真实窗口验更快
 *
 * 判据：测“算得对不对”，不测“DOM 跑得起来吗”。后者是慢通道的活。
 */

import { describe, expect, it } from "vitest";
import {
  baseName,
  clampPan,
  clampZoom,
  ZOOM_MAX,
  ZOOM_MIN,
  zoomAtPoint,
  wheelToZoom,
  type ZoomState,
} from "./lightbox";

const IDENTITY: ZoomState = { zoom: 1, tx: 0, ty: 0 };

describe("clampZoom", () => {
  it("下限是 1（不能再缩小 —— 想退出就关掉）", () => {
    expect(clampZoom(0.3)).toBe(ZOOM_MIN);
    expect(clampZoom(0)).toBe(ZOOM_MIN);
    expect(clampZoom(-5)).toBe(ZOOM_MIN);
  });

  it("上限是 8", () => {
    expect(clampZoom(99)).toBe(ZOOM_MAX);
  });

  it("NaN / Infinity 不传染 —— 退回 1", () => {
    // ⚠️ 这条不是洁癖：`Math.exp(NaN)` 会一路传到 `scale(NaN)`，
    // 图片整个消失而且**不报错**。夹取层必须把它吃掉。
    expect(clampZoom(NaN)).toBe(ZOOM_MIN);
    expect(clampZoom(Infinity)).toBe(ZOOM_MAX);
    expect(clampZoom(-Infinity)).toBe(ZOOM_MIN);
  });
});

describe("zoomAtPoint —— ⭐ 锚点不动", () => {
  /**
   * 判据（这才是这个函数存在的理由）：
   * **缩放前后，鼠标底下那个像素还是同一个像素。**
   *
   * 数学表达：设屏幕上锚点 `p`、平移 `t`、缩放 `z`，
   * 图像坐标 `I = (p - t) / z` 必须保持不变。
   */
  const imageCoordAt = (s: ZoomState, p: { x: number; y: number }) => ({
    x: (p.x - s.tx) / s.zoom,
    y: (p.y - s.ty) / s.zoom,
  });

  it("从 1 倍放大到 2 倍，锚点在原点右侧 100 处 ⇒ 平移 -100", () => {
    const p = { x: 100, y: 0 };
    const next = zoomAtPoint(IDENTITY, 2, p);
    // 推导：t' = p - k(p - t)，k = 2，t = 0 ⇒ t' = 100 - 2×100 = -100
    expect(next.zoom).toBe(2);
    expect(next.tx).toBe(-100);
    expect(next.ty).toBe(0);
  });

  it("锚点在容器中心（0,0）时平移不变 —— 这是最常见的路径", () => {
    const next = zoomAtPoint(IDENTITY, 3, { x: 0, y: 0 });
    expect(next.tx).toBe(0);
    expect(next.ty).toBe(0);
  });

  it("连续滚 10 次，锚点底下的图像坐标始终不变", () => {
    const p = { x: 137, y: -46 };
    let s = { ...IDENTITY };
    const before = imageCoordAt(s, p);

    for (let i = 0; i < 10; i++) {
      s = zoomAtPoint(s, s.zoom * 1.2, p);
    }

    const after = imageCoordAt(s, p);
    // 浮点误差容忍到 1e-9（十次乘除）
    expect(after.x).toBeCloseTo(before.x, 9);
    expect(after.y).toBeCloseTo(before.y, 9);
  });

  it("缩小回 1 倍时锚点仍然不动（不是只能放大才准）", () => {
    const p = { x: 80, y: 20 };
    const zoomed = zoomAtPoint(IDENTITY, 4, p);
    const back = zoomAtPoint(zoomed, 1, p);
    expect(back.zoom).toBe(1);
    expect(back.tx).toBeCloseTo(0, 9);
    expect(back.ty).toBeCloseTo(0, 9);
  });

  it("目标缩放跟当前一样 ⇒ 原样返回（不做无意义的浮点抖动）", () => {
    const s: ZoomState = { zoom: 2, tx: -30, ty: 12 };
    expect(zoomAtPoint(s, 2, { x: 5, y: 5 })).toBe(s);
  });

  it("目标缩放超界 ⇒ 按 clamp 后的值算平移（不是按原始值）", () => {
    const p = { x: 100, y: 0 };
    const atMax = zoomAtPoint(IDENTITY, 999, p);
    const atEight = zoomAtPoint(IDENTITY, ZOOM_MAX, p);
    expect(atMax).toEqual(atEight);
  });
});

describe("clampPan —— 不许把图拖到看不见", () => {
  const content = { w: 400, h: 300 };
  const viewport = { w: 800, h: 600 };

  it("1 倍时图比容器小 ⇒ 强制居中（tx/ty 归零）", () => {
    const s = clampPan({ zoom: 1, tx: 999, ty: -999 }, content, viewport);
    expect(s.tx).toBe(0);
    expect(s.ty).toBe(0);
  });

  it("2 倍时刚好填满 ⇒ 仍然不允许平移", () => {
    // 400×2 = 800 = 容器宽；300×2 = 600 = 容器高
    const s = clampPan({ zoom: 2, tx: 500, ty: 500 }, content, viewport);
    expect(s.tx).toBe(0);
    expect(s.ty).toBe(0);
  });

  it("3 倍时允许的平移量 = 「超出部分」的一半", () => {
    // 宽：(1200 - 800) / 2 = 200；高：(900 - 600) / 2 = 150
    const over = clampPan({ zoom: 3, tx: 9999, ty: -9999 }, content, viewport);
    expect(over.tx).toBe(200);
    expect(over.ty).toBe(-150);
  });

  it("没超出范围的值原样保留（不会把用户的小幅拖动抹平）", () => {
    const s = clampPan({ zoom: 3, tx: 37, ty: -12 }, content, viewport);
    expect(s.tx).toBe(37);
    expect(s.ty).toBe(-12);
  });

  it("缩放值本身不被改动", () => {
    expect(clampPan({ zoom: 3, tx: 0, ty: 0 }, content, viewport).zoom).toBe(3);
  });
});

describe("wheelToZoom", () => {
  it("向下滚（deltaY > 0）⇒ 缩小", () => {
    expect(wheelToZoom({ zoom: 4, tx: 0, ty: 0 }, 100).zoom).toBeLessThan(4);
  });

  it("向上滚（deltaY < 0）⇒ 放大", () => {
    expect(wheelToZoom({ zoom: 4, tx: 0, ty: 0 }, -100).zoom).toBeGreaterThan(4);
  });

  it("缩放是**比例**的：从 2 倍滚一格和从 6 倍滚一格，倍数一样", () => {
    // ⚠️ 加法式缩放会让「放大后滚不动」—— 这是手感问题，不是精度问题
    const a = wheelToZoom({ zoom: 2, tx: 0, ty: 0 }, -50).zoom / 2;
    const b = wheelToZoom({ zoom: 6, tx: 0, ty: 0 }, -50).zoom / 6;
    expect(a).toBeCloseTo(b, 12);
  });

  it("不越界（一路往下滚到 0 也停在 1）", () => {
    let s: ZoomState = { zoom: 2, tx: 0, ty: 0 };
    for (let i = 0; i < 50; i++) s = wheelToZoom(s, 500);
    expect(s.zoom).toBe(ZOOM_MIN);
  });

  it("deltaMode = 1（行）按 ×16 归一 —— 不归一会差几百倍", () => {
    const asLines = wheelToZoom({ zoom: 2, tx: 0, ty: 0 }, -3, 1).zoom;
    const asPixels = wheelToZoom({ zoom: 2, tx: 0, ty: 0 }, -48, 0).zoom;
    expect(asLines).toBeCloseTo(asPixels, 12);
  });

  it("平移量不受滚轮影响（缩放锚点由 zoomAtPoint 负责）", () => {
    const s = wheelToZoom({ zoom: 2, tx: 11, ty: -7 }, -100);
    expect(s.tx).toBe(11);
    expect(s.ty).toBe(-7);
  });
});

describe("baseName", () => {
  it("POSIX 路径", () => {
    expect(baseName("/home/x/现场照片.png")).toBe("现场照片.png");
  });

  it("Windows 反斜杠路径", () => {
    expect(baseName("C:\\Users\\kalul\\Temp\\a.png")).toBe("a.png");
  });

  it("⚠️ 混用分隔符（Windows 上真会存在）—— 取**最后**一个", () => {
    expect(baseName("C:\\Users/x\\a.png")).toBe("a.png");
  });

  it("没有目录 ⇒ 原样返回", () => {
    expect(baseName("a.png")).toBe("a.png");
  });

  it("空串 ⇒ 空串（不抛错）", () => {
    expect(baseName("")).toBe("");
  });

  it("以分隔符结尾 ⇒ 空串（不是整条路径）", () => {
    expect(baseName("/a/b/")).toBe("");
  });
});
