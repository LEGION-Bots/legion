import { describe, expect, it } from "vitest";
import { applyMode, attrFor, parseMode, THEME_MODES, type ThemeRoot } from "./mode";

/** 记录调用的假根元素（不必真 DOM） */
function fakeRoot(initial: string | null = null): ThemeRoot & { attrs: Record<string, string> } {
  const attrs: Record<string, string> = {};
  if (initial !== null) attrs["data-theme"] = initial;
  return {
    attrs,
    setAttribute: (n, v) => void (attrs[n] = v),
    removeAttribute: (n) => void delete attrs[n],
    getAttribute: (n) => attrs[n] ?? null,
  };
}

describe("主题模式（纯逻辑）", () => {
  it("三种模式都认（顺序 = 界面排列）", () => {
    expect(THEME_MODES).toEqual(["auto", "light", "dark"]);
  });

  it("⭐ auto → **删属性**（不是设成 'auto'）", () => {
    expect(attrFor("auto")).toBeNull();
    const r = fakeRoot("dark");
    applyMode(r, "auto");
    expect(r.getAttribute("data-theme")).toBeNull(); // ⭐ 交还给系统
  });

  it("light / dark → 设对应的 data-theme", () => {
    expect(attrFor("light")).toBe("light");
    expect(attrFor("dark")).toBe("dark");

    const r = fakeRoot();
    applyMode(r, "light");
    expect(r.getAttribute("data-theme")).toBe("light");
    applyMode(r, "dark");
    expect(r.getAttribute("data-theme")).toBe("dark");
  });

  it("⭐ 从 auto 切回来：属性要重新设上（不是删了就不管了）", () => {
    const r = fakeRoot();
    applyMode(r, "auto"); // 删
    expect(r.getAttribute("data-theme")).toBeNull();
    applyMode(r, "dark"); // 设回来
    expect(r.getAttribute("data-theme")).toBe("dark");
  });

  it("幂等：重复应用同一模式，结果一致", () => {
    const r = fakeRoot();
    applyMode(r, "auto");
    applyMode(r, "auto");
    expect(Object.keys(r.attrs)).toEqual([]);
    applyMode(r, "light");
    applyMode(r, "light");
    expect(r.getAttribute("data-theme")).toBe("light");
  });

  it("⚠️ 存储里是垃圾值 → 归到 auto（不卡在无效态）", () => {
    expect(parseMode(null)).toBe("auto");
    expect(parseMode(undefined)).toBe("auto");
    expect(parseMode("")).toBe("auto");
    expect(parseMode("AUTO")).toBe("auto"); // 大小写不宽容（我们存的就是小写）
    expect(parseMode("light-mode")).toBe("auto");
    expect(parseMode("{}")).toBe("auto");
  });

  it("存储里的合法值原样读出", () => {
    expect(parseMode("auto")).toBe("auto");
    expect(parseMode("light")).toBe("light");
    expect(parseMode("dark")).toBe("dark");
  });
});
