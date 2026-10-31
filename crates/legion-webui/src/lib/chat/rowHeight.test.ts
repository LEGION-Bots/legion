import { describe, it, expect } from "vitest";
import { RowHeightCache, DEFAULT_ROW_H } from "./rowHeight";

describe("RowHeightCache", () => {
  it("没量过时用 fallback", () => {
    const c = new RowHeightCache(120);
    expect(c.sumOver(["a", "b", "c"])).toBe(360);
    expect(c.get("a")).toBeUndefined();
    expect(c.size).toBe(0);
  });

  it("量过的用真值，没量的用 fallback", () => {
    const c = new RowHeightCache(100);
    c.record("a", 500);
    c.record("c", 300);
    // b 没量过 ⇒ 用 fallback 100（**不是**已缓存均值 400）
    expect(c.sumOver(["a", "b", "c"])).toBe(500 + 100 + 300);
  });

  it("⭐⭐ fallback 恒定，不随缓存填充而变", () => {
    // 这是 2026-11-01 实测踩出来的：第一版取「已缓存均值」，
    // 结果 scrollHeight 漂移从 1435px 恶化到 3868px ——
    // 因为未渲染那一大段的估算总高自己也在变。
    const c = new RowHeightCache(120);
    expect(c.fallbackHeight()).toBe(120);
    c.record("a", 1000);
    c.record("b", 2000);
    expect(c.fallbackHeight()).toBe(120); // ← 必须还是 120
    c.record("c", 5000);
    expect(c.fallbackHeight()).toBe(120);
  });

  it("⭐ 未渲染部分的总高只跟条数有关（窗口移动时稳定）", () => {
    const c = new RowHeightCache(120);
    // 先量一批
    for (let i = 0; i < 10; i++) c.record(`m${i}`, 300 + i * 100);
    // 未知部分：无论缓存里有什么，同样条数总高不变
    const unknown5 = c.sumOver(["x1", "x2", "x3", "x4", "x5"]);
    expect(unknown5).toBe(600);
    // 再往缓存里塞，未知部分不该变
    c.record("m10", 9999);
    expect(c.sumOver(["x1", "x2", "x3", "x4", "x5"])).toBe(600);
  });

  it("同一条重复 record 会更新而不是累加", () => {
    const c = new RowHeightCache(100);
    c.record("a", 500);
    c.record("a", 800);
    expect(c.get("a")).toBe(800);
    expect(c.size).toBe(1);
    // sum 也要跟着修正（不能变成 500+800=1300）
    expect(c.fallbackHeight()).toBe(100);
  });

  it("record 返回值：变了 true，没变 false", () => {
    const c = new RowHeightCache(100);
    expect(c.record("a", 500)).toBe(true);
    expect(c.record("a", 500)).toBe(false);
    expect(c.record("a", 600)).toBe(true);
  });

  it("非法高度一律丢弃（返回 false，不进缓存）", () => {
    const c = new RowHeightCache(100);
    // ⚠️ 隐藏/未布局的元素 getBoundingClientRect() 返回 0
    expect(c.record("a", 0)).toBe(false);
    expect(c.record("b", -5)).toBe(false);
    expect(c.record("c", NaN)).toBe(false);
    expect(c.record("d", Infinity)).toBe(false);
    expect(c.record("e", 99999)).toBe(false); // 布局异常期
    expect(c.record("", 500)).toBe(false); // 没有 id
    expect(c.size).toBe(0);
  });

  it("负向验证：合法值确实能进（否则上面那条全是假绿）", () => {
    const c = new RowHeightCache(100);
    expect(c.record("ok", 1)).toBe(true);
    expect(c.record("ok2", 20000)).toBe(true);
    expect(c.size).toBe(2);
  });

  it("sumOver 与 id 顺序无关，只跟集合有关", () => {
    const c = new RowHeightCache(100);
    c.record("a", 500);
    c.record("b", 700);
    expect(c.sumOver(["a", "b"])).toBe(c.sumOver(["b", "a"]));
  });

  it("空数组返回 0", () => {
    const c = new RowHeightCache(100);
    expect(c.sumOver([])).toBe(0);
  });

  it("clear 之后回到初始状态", () => {
    const c = new RowHeightCache(120);
    c.record("a", 900);
    expect(c.size).toBe(1);
    c.clear();
    expect(c.size).toBe(0);
    expect(c.fallbackHeight()).toBe(120);
    expect(c.get("a")).toBeUndefined();
  });

  it("⭐ 核心：缓存值与窗口位置无关 —— 同一批 id 算几次都一样", () => {
    const c = new RowHeightCache(100);
    c.record("a", 1880); // 那条 40 个 tool 块的巨消息
    c.record("b", 44); // P10 的短消息
    const first = c.sumOver(["a", "b"]);
    // 模拟窗口来回移动（组件里会反复调）
    for (let i = 0; i < 10; i++) c.sumOver(["a", "b"]);
    expect(c.sumOver(["a", "b"])).toBe(first);
    // 跨度 42 倍，正是单一常量治不了的那种分布
    expect(first).toBe(1924);
  });

  it("默认 fallback 沿用原来的常量（不凭空改行为）", () => {
    expect(new RowHeightCache().fallbackHeight()).toBe(DEFAULT_ROW_H);
  });

  it("⭐⭐ 定格后 fallback = 实测均值，且不再随缓存变", () => {
    const c = new RowHeightCache(120);
    c.record("a", 200);
    c.record("b", 400); // 均值 300
    expect(c.freezeFallbackFromCache()).toBe(300);
    expect(c.isFrozen).toBe(true);
    // 再记新的，fallback 不能跟着变（否则又成了动态均值）
    c.record("c", 6000);
    expect(c.fallbackHeight()).toBe(300);
  });

  it("没有缓存时定格是空操作（不能把 fallback 变 0）", () => {
    const c = new RowHeightCache(120);
    expect(c.freezeFallbackFromCache()).toBe(120);
    expect(c.isFrozen).toBe(false);
  });

  it("重复定格只生效一次", () => {
    const c = new RowHeightCache(120);
    c.record("a", 200);
    c.freezeFallbackFromCache();
    c.record("b", 10000);
    expect(c.freezeFallbackFromCache()).toBe(200); // 不是 (200+10000)/2
  });

  it("clear 会解冻，并恢复构造时传的初值（不是写死 120）", () => {
    const c = new RowHeightCache(80);
    c.record("a", 500);
    c.freezeFallbackFromCache();
    expect(c.fallbackHeight()).toBe(500);
    c.clear();
    expect(c.isFrozen).toBe(false);
    expect(c.fallbackHeight()).toBe(80); // ← 用 initialFallback，不是 DEFAULT_ROW_H
  });

  it("⭐ 定格前 vs 定格后：未渲染部分的总高量级差一倍（这就是要定格的理由）", () => {
    const c = new RowHeightCache(120);
    c.record("a", 240);
    c.record("b", 240); // 真实均值 240
    const before = c.sumOver(["x", "y", "z"]); // 3 × 120
    c.freezeFallbackFromCache();
    const after = c.sumOver(["x", "y", "z"]); // 3 × 240
    expect(before).toBe(360);
    expect(after).toBe(720);
  });
});
