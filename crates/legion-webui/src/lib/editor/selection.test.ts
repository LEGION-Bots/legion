import { describe, expect, it } from "vitest";
import { needsCaretRepair, shouldClearSelection, type CaretFacts } from "./selection";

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

/**
 * 「失焦了，但光标还在」（用户 2026-11-11 补报）
 *
 * 根因：`replaceAll` 会重设 DOM 选区把 range 塞回编辑器里，**即使没有焦点**。
 * 结果是 `:focus` 样式没了（看起来失焦）但光标画着 —— **表里不一**。
 */
describe("shouldClearSelection", () => {
  const f = (over: Partial<CaretFacts> = {}): CaretFacts => ({
    editorHasFocus: true,
    hasSelection: true,
    caretInEditor: true,
    ...over,
  });

  it("没焦点 + 选区赖在编辑器里 ⇒ **清**（就是「失焦但有光标」）", () => {
    expect(shouldClearSelection(f({ editorHasFocus: false, caretInEditor: true }))).toBe(true);
  });

  it("有焦点 ⇒ 不清（那是 needsCaretRepair 的地盘，别抢用户的选区）", () => {
    expect(shouldClearSelection(f({ editorHasFocus: true, caretInEditor: true }))).toBe(false);
  });

  it("没焦点 + 选区本来就在外面 ⇒ 不清（无事可做）", () => {
    expect(shouldClearSelection(f({ editorHasFocus: false, caretInEditor: false }))).toBe(false);
  });

  /**
   * ⚠️ 这两条合起来保证「清」和「修」**互斥** ——
   * 同一个状态下不能既清又修，否则会互相抵消（清完又重建，白做一轮）。
   */
  it("⭐ 与 needsCaretRepair 互斥：没有任何一个事实组合能同时成立", () => {
    const bools = [true, false];
    for (const editorHasFocus of bools) {
      for (const hasSelection of bools) {
        for (const caretInEditor of bools) {
          const facts = { editorHasFocus, hasSelection, caretInEditor };
          expect(
            needsCaretRepair(facts) && shouldClearSelection(facts),
            `冲突组合：${JSON.stringify(facts)}`,
          ).toBe(false);
        }
      }
    }
  });
});

/**
 * #396：点任何按钮后「输入框失焦了，但光标还赖着」
 *
 * 实测（Chromium）：点「更多」/「[|] 收起工作台」之后
 * `:focus` 是 false（失焦了），但 `getSelection()` 的 range 还在编辑器里。
 *
 * 修复在 `MarkdownInput` 的 `blur` 监听里——它读的就是 `shouldClearSelection`。
 * 这组用例保证「blur 那一刻」的判据是对的（编辑器已经没焦点）。
 */
describe("blur 时该不该清（#396）", () => {
  it("blur 那一刻：没焦点 + 选区还在编辑器里 ⇒ 清", () => {
    // blur 事件里读到的就是这个组合：activeElement 已经变了，选区还没
    expect(
      shouldClearSelection({
        editorHasFocus: false,
        hasSelection: true,
        caretInEditor: true,
      }),
    ).toBe(true);
  });

  it("blur 之后再 blur（选区已清）⇒ 是幂等的，不会反复删", () => {
    expect(
      shouldClearSelection({
        editorHasFocus: false,
        hasSelection: false,
        caretInEditor: false,
      }),
    ).toBe(false);
  });

  it("焦点还在编辑器里 ⇒ blur 监听不该误伤（比如点编辑器自己内部）", () => {
    expect(
      shouldClearSelection({
        editorHasFocus: true,
        hasSelection: true,
        caretInEditor: true,
      }),
    ).toBe(false);
  });
});
