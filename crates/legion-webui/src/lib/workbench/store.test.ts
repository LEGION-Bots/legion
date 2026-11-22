/**
 * ⭐ **右栏开合的真值** —— `togglePane()` 真的翻 `view.collapsed`（issue #836）
 *
 * # 这条守什么
 *
 * 聊天头那个「右栏开合」按钮（`ChatPane` 的 `[|]`）点下去最终落到这里。
 * 它是**唯一**能证明「点了之后状态真的变了」的地方 ——
 * 而**不是** `ChatPane` 里那个 `class:on={panelOpen}`。
 *
 * | 环节 | 谁能验 |
 * |---|---|
 * | 按钮有没有 → 点下去有没有调 `onTogglePanel` | `chat-dock-toggle.test.ts`（扫源码） |
 * | `workbench/toggle` → 有没有调 `wb.togglePane()` | `events/bus.test.ts`（已有） |
 * | **`togglePane()` → `view.collapsed` 真的翻** | ⭐ **这里** |
 * | 翻完画面有没有变化 | **验不了** —— 右栏渲染端还是零（#239 第二步），人肉也看不见 |
 *
 * # ⚠️ 为什么不能只靠「画面上对不对」
 *
 * 右栏容器还没接（`App.svelte` 里 `dock` / `rightW` 零命中），**点了画面不动**。
 * 这时候唯一能验的就是 store 的值 —— 「眼睛看不见」不等于「没生效」，
 * 也不等于「生效了」。值翻对了才算。
 *
 * # ⚠️ 那个 `!before` 不是偷懒
 *
 * 不写死 `false → true`：`collapsed` 的初值取决于 `wbOpen` 的默认值和
 * `deriveView` 的判据，写死数字会在哪天改默认值时变成假红/假绿。
 * 这条要钉的不变量是「**翻转**」，不是「从 false 开始」。
 */

import { describe, expect, it } from "vitest";
import { createWorkbenchStore } from "$lib/workbench/store.svelte";

describe("右栏开合（#836 验收判据 ②）", () => {
  it("togglePane() 翻转 view.collapsed，再点一次翻回来", () => {
    const store = createWorkbenchStore();
    const before = store.view.collapsed;

    store.togglePane();
    expect(store.view.collapsed).toBe(!before);

    store.togglePane();
    expect(store.view.collapsed).toBe(before);
  });

  it("hidePane() 是单向的（对照：别把「收起」和「翻转」混成一个动作）", () => {
    const store = createWorkbenchStore();
    // 先离开初始态，保证下半段的断言不是靠初始值蒙对的
    store.togglePane();

    store.hidePane();
    expect(store.view.collapsed).toBe(true);

    // ⭐ 再收一次仍然是收起 —— 单向动作不该翻转
    store.hidePane();
    expect(store.view.collapsed).toBe(true);
  });
});
