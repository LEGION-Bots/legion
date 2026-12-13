import { describe, expect, it } from "vitest";
import {
  contentRect,
  normalizedPoint,
  wheelPixels,
  keyEvent,
  dragPhase,
  dragButton,
  SPECIAL_KEYS,
  isImeComposing,
  imeText,
  IME_SENTINEL,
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

  it("⭐ 可打印字符不从 keydown 送（一律交给 input/IME 通道）", () => {
    // 微软拼音组字时字母键 isComposing=false：若 keydown 送 text，拼音串会漏进
    // 远端（真机实测打「验证码」漏成 yyayanyan'zyan'z...）。字符统一由隐藏
    // textarea 的 input/composition 通道送，keydown 只负责控制键。
    expect(keyEvent("a")).toBeNull();
    expect(keyEvent("5")).toBeNull();
    expect(keyEvent("中")).toBeNull();
    expect(keyEvent("y")).toBeNull(); // 拼音组字字母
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

describe("isImeComposing — 组合态 keydown 判定（不送远端）", () => {
  it("isComposing 标准标志", () => {
    expect(isImeComposing({ isComposing: true, key: "a" })).toBe(true);
  });

  it("keyCode 229 兜底", () => {
    expect(isImeComposing({ isComposing: false, keyCode: 229, key: "Process" })).toBe(true);
  });

  it("Process / Unidentified 键名兜底", () => {
    expect(isImeComposing({ isComposing: false, key: "Process" })).toBe(true);
    expect(isImeComposing({ isComposing: false, key: "Unidentified" })).toBe(true);
  });

  it("普通按键不误判（英文 / 实体特殊键照常送）", () => {
    expect(isImeComposing({ isComposing: false, key: "a", keyCode: 65 })).toBe(false);
    expect(isImeComposing({ isComposing: false, key: "Enter", keyCode: 13 })).toBe(false);
    expect(isImeComposing({ isComposing: false, key: "中" })).toBe(false);
  });
});

describe("imeText — 隐藏 textarea 取值", () => {
  it("剥掉哨兵后取到成字文本", () => {
    expect(imeText(IME_SENTINEL + "中文")).toBe("中文");
  });

  it("只有哨兵 ⇒ null（不送空文本）", () => {
    expect(imeText(IME_SENTINEL)).toBeNull();
  });

  it("完全空 ⇒ null", () => {
    expect(imeText("")).toBeNull();
  });

  it("多字符一次送出（粘贴 / 软键盘成词）", () => {
    expect(imeText(IME_SENTINEL + "你好世界")).toBe("你好世界");
  });
});

describe("拖拽 pointer → phase / button", () => {
  it("三种 pointer 事件映射成 down/move/up", () => {
    expect(dragPhase("pointerdown")).toBe("down");
    expect(dragPhase("pointermove")).toBe("move");
    expect(dragPhase("pointerup")).toBe("up");
  });

  it("cancel / click 等其它事件返回 null（不误发拖拽）", () => {
    expect(dragPhase("pointercancel")).toBeNull();
    expect(dragPhase("click")).toBeNull();
    expect(dragPhase("")).toBeNull();
  });

  it("button 映射：0/2/1 → left/right/middle，未知也归 left", () => {
    expect(dragButton(0)).toBe("left");
    expect(dragButton(2)).toBe("right");
    expect(dragButton(1)).toBe("middle");
    expect(dragButton(3)).toBe("left");
  });
});
