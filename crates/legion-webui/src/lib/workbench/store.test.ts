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

  /*
   * ⚠️ 2026-11-22 清理：原这里还有一条 `hidePane()` 的测试（“单向动作不该翻转”）。
   * `hidePane` 整个已从 store 拆掉（判据②作废后它零调用方），所以那条也没了。
   *
   * **没有为它补一条新测试** —— 上面那条已经钉住了「翻转」这个不变量，
   * 再写一条只是重复判据。而「hidePane 不许回来」由 `dock.test.ts` 扫 store 源码守。
   */

  /*
   * ⭐ `setPaneOpen()`（v18 窄屏降级用）—— 判据是**幂等**。
   *
   * ⚠️ 这条跟上面那条不是重复判据：`togglePane` 的不变量是「每次都翻」，
   *    `setPaneOpen` 的不变量正好相反 —— 「重复调同一个值不该动」。
   *    降级那个 effect 重跑一次就把抽屉重新弹出来，是用户能看见的 bug。
   */
  it("setPaneOpen(false) 幂等：连调两次仍是收起（不能变成 toggle）", () => {
    const store = createWorkbenchStore();
    store.setPaneOpen(false);
    expect(store.view.collapsed).toBe(true);
    store.setPaneOpen(false);
    expect(store.view.collapsed).toBe(true);
  });

  it("setPaneOpen(true) 也能真的展开（不是只会关）", () => {
    const store = createWorkbenchStore();
    store.setPaneOpen(false);
    store.setPaneOpen(true);
    expect(store.view.collapsed).toBe(false);
  });
});
