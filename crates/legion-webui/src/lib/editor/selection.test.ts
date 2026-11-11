import { describe, expect, it } from "vitest";
import { needsCaretRepair, type CaretFacts } from "./selection";

/**
 * 「有焦点、没光标」的判据（买 2026-11-11 真机失焦报障）
 *
 * ⚠️ 这张表就是判据本身 —— 改动 `needsCaretRepair` 必须让其中一条红。
 */
describe("needsCaretRepair", () => {
  const f = (over: Partial<CaretFacts> = {}): CaretFacts => ({
    editorHasFocus: true,
    hasSelection: true,
    caretInEditor: true,
    ...over,
  });

  it("有焦点 + 光标在编辑器里 ⇒ 不修（正常态，一动就把光标踢到末尾）", () => {
    expect(needsCaretRepair(f())).toBe(false);
  });

  it("没焦点 ⇒ 不修（选区在别的元素里是正常的，不该抢）", () => {
    expect(needsCaretRepair(f({ editorHasFocus: false, caretInEditor: false }))).toBe(false);
  });

  it("没焦点 + 完全没有选区 ⇒ 也不修", () => {
    expect(needsCaretRepair(f({ editorHasFocus: false, hasSelection: false }))).toBe(false);
  });

  it("⭐ 有焦点但选区在别处 ⇒ **修**（这就是那个病）", () => {
    expect(needsCaretRepair(f({ caretInEditor: false }))).toBe(true);
  });

  it("⭐ 有焦点但压根没有选区 ⇒ **修**（真机日志里 `selIn=none` 那一档）", () => {
    expect(needsCaretRepair(f({ hasSelection: false, caretInEditor: false }))).toBe(true);
  });

  /**
   * ⚠️ 这条单独测：`hasSelection === false` 时 `caretInEditor` 的取值是**无意义**的
   * （没有选区就没有「在不在里面」）。代码里不能拿它参与判断 ——
   * 留这条用例把那个约定钉住。
   */
  it("没有选区时 caretInEditor 是噪声，不影响结论", () => {
    const a = needsCaretRepair(f({ hasSelection: false, caretInEditor: true }));
    const b = needsCaretRepair(f({ hasSelection: false, caretInEditor: false }));
    expect(a).toBe(b);
    expect(a).toBe(true);
  });
});
