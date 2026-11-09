import { describe, it, expect } from "vitest";
import { createLayoutStore } from "./layout.svelte";
import { RIGHT_WIDTH_KEY, RIGHT_OPEN_KEY, DEFAULT_RIGHT_WIDTH } from "./columns";

function memStorage(init: Record<string, string> = {}) {
  const data: Record<string, string> = { ...init };
  return {
    get: (k: string) => (k in data ? data[k] : null),
    set: (k: string, v: string) => {
      data[k] = v;
    },
    peek: (k: string) => data[k],
  };
}

describe("createLayoutStore —— 右栏宽度", () => {
  it("存储为空 ⇒ 默认 620", () => {
    expect(createLayoutStore(memStorage()).rightW).toBe(DEFAULT_RIGHT_WIDTH);
  });

  it("从存储恢复上次宽度", () => {
    const st = memStorage({ [RIGHT_WIDTH_KEY]: "820" });
    expect(createLayoutStore(st).rightW).toBe(820);
  });

  it("垃圾值 ⇒ 归默认", () => {
    const st = memStorage({ [RIGHT_WIDTH_KEY]: "xxx" });
    expect(createLayoutStore(st).rightW).toBe(DEFAULT_RIGHT_WIDTH);
  });

  it("setRightWidth 会夹到动态上限再存", () => {
    const st = memStorage();
    const s = createLayoutStore(st);
    // 1024 窗口 → stage = 1024-236 = 788，上限 788-375-10 = 403
    s.setRightWidth(788, 800);
    expect(s.rightW).toBe(403);
    expect(st.peek(RIGHT_WIDTH_KEY)).toBe("403");
  });

  it("⚠️ 存的是夹完的值，不是原始值（换窗口不会突然变宽）", () => {
    const st = memStorage();
    const s = createLayoutStore(st);
    // 在窄窗口拖到 999（900 窗口 → stage 664，夹成 664-375-10 = 279）
    s.setRightWidth(664, 999);
    expect(s.rightW).toBe(279);
    // 存下来的也是 279，不是 999
    expect(st.peek(RIGHT_WIDTH_KEY)).toBe("279");
  });

  it("放不下时不覆盖存储（保留用户上次意图）", () => {
    const st = memStorage({ [RIGHT_WIDTH_KEY]: "620" });
    const s = createLayoutStore(st);
    s.setRightWidth(264, 400);   // stage 264 放不下（< 375）
    expect(st.peek(RIGHT_WIDTH_KEY)).toBe("620");  // 原值还在
  });
});

describe("createLayoutStore —— 展开意图", () => {
  it("默认展开", () => {
    expect(createLayoutStore(memStorage()).rightOpen).toBe(true);
  });

  it("从存储恢复收起状态", () => {
    const st = memStorage({ [RIGHT_OPEN_KEY]: "0" });
    expect(createLayoutStore(st).rightOpen).toBe(false);
  });

  it("toggleRight 翻转并写回", () => {
    const st = memStorage();
    const s = createLayoutStore(st);
    s.toggleRight();
    expect(s.rightOpen).toBe(false);
    expect(st.peek(RIGHT_OPEN_KEY)).toBe("0");
    s.toggleRight();
    expect(s.rightOpen).toBe(true);
    expect(st.peek(RIGHT_OPEN_KEY)).toBe("1");
  });

  it("setRightOpen 显式设置", () => {
    const st = memStorage();
    const s = createLayoutStore(st);
    s.setRightOpen(false);
    expect(s.rightOpen).toBe(false);
  });
});
