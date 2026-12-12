import { describe, expect, it } from "vitest";
import {
  contentRect,
  normalizedPoint,
  wheelPixels,
  keyEvent,
  SPECIAL_KEYS,
} from "./cast-input";

describe("contentRect — object-fit: contain 的内容矩形", () => {
  it("横帧放进竖盒子：左右满、上下留黑边", () => {
    // 帧 1000×500（2:1），盒子 400×800 → scale=min(0.4,1.6)=0.4 → 400×200
    const r = contentRect(400, 800, 1000, 500)!;
    expect(r.w).toBeCloseTo(400);
    expect(r.h).toBeCloseTo(200);
    expect(r.x).toBeCloseTo(0);
    expect(r.y).toBeCloseTo(300); // (800-200)/2
  });

  it("竖帧放进横盒子：上下满、左右留黑边", () => {
    // 帧 500×1000，盒子 800×400 → scale=min(1.6,0.4)=0.4 → 200×400
    const r = contentRect(800, 400, 500, 1000)!;
    expect(r.w).toBeCloseTo(200);
    expect(r.h).toBeCloseTo(400);
    expect(r.x).toBeCloseTo(300);
    expect(r.y).toBeCloseTo(0);
  });

  it("同比例：满幅无黑边", () => {
    const r = contentRect(600, 400, 1200, 800)!;
    expect(r).toEqual({ x: 0, y: 0, w: 600, h: 400 });
  });

  it("没帧 / 没布局 → null", () => {
    expect(contentRect(400, 800, 0, 0)).toBeNull();
    expect(contentRect(0, 0, 1000, 500)).toBeNull();
  });
});

describe("normalizedPoint — 盒内坐标 → 帧内归一化，黑边丢弃", () => {
  const r = contentRect(400, 800, 1000, 500)!; // 内容 {x:0,y:300,w:400,h:200}

  it("内容中心 → (0.5, 0.5)", () => {
    expect(normalizedPoint(r, 200, 400)).toEqual({ nx: 0.5, ny: 0.5 });
  });

  it("内容左上角 → (0,0)，右下角 → (1,1)", () => {
    expect(normalizedPoint(r, 0, 300)).toEqual({ nx: 0, ny: 0 });
    expect(normalizedPoint(r, 400, 500)).toEqual({ nx: 1, ny: 1 });
  });

  it("⭐ 落在黑边的点击被丢弃（返回 null）", () => {
    expect(normalizedPoint(r, 200, 100)).toBeNull(); // 上黑边
    expect(normalizedPoint(r, 200, 700)).toBeNull(); // 下黑边
    expect(normalizedPoint(r, -1, 400)).toBeNull();
  });

  it("没帧时一律 null", () => {
    expect(normalizedPoint(null, 200, 400)).toBeNull();
  });

  it("左右黑边的场景也正确丢弃", () => {
    const side = contentRect(800, 400, 500, 1000)!; // {x:300,y:0,w:200,h:400}
    expect(normalizedPoint(side, 100, 200)).toBeNull(); // 左黑边
    expect(normalizedPoint(side, 300, 200)).toEqual({ nx: 0, ny: 0.5 });
    expect(normalizedPoint(side, 500, 200)).toEqual({ nx: 1, ny: 0.5 });
    expect(normalizedPoint(side, 600, 200)).toBeNull(); // 内容右边界之外是黑边
  });
});

describe("wheelPixels — DOM deltaMode → px", () => {
  it("mode 0 (px) 原样", () => {
    expect(wheelPixels(10, -20, 0, 800)).toEqual({ deltaX: 10, deltaY: -20 });
  });

  it("mode 1 (line) 乘行高", () => {
    expect(wheelPixels(0, 3, 1, 800)).toEqual({ deltaX: 0, deltaY: 48 });
  });

  it("mode 2 (page) 乘视口高", () => {
    expect(wheelPixels(0, 1, 2, 600)).toEqual({ deltaX: 0, deltaY: 600 });
  });
});

describe("keyEvent — 键盘映射", () => {
  it("特殊键走 key 通道", () => {
    for (const key of SPECIAL_KEYS) {
      expect(keyEvent(key)).toEqual({ kind: "key", key });
    }
  });

  it("单字符走 text 通道（含中文）", () => {
    expect(keyEvent("a")).toEqual({ kind: "text", text: "a" });
    expect(keyEvent("5")).toEqual({ kind: "text", text: "5" });
    expect(keyEvent("中")).toEqual({ kind: "text", text: "中" });
  });

  it("修饰键组合不送（避免误触）", () => {
    expect(keyEvent("c", { ctrlKey: true })).toBeNull();
    expect(keyEvent("v", { metaKey: true })).toBeNull();
    expect(keyEvent("x", { altKey: true })).toBeNull();
  });

  it("多字符 / 纯修饰键不送", () => {
    expect(keyEvent("Shift")).toBeNull();
    expect(keyEvent("F5")).toBeNull();
    expect(keyEvent("ab")).toBeNull();
  });
});
