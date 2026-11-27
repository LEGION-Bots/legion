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

/**
 * ⭐ **#1098 —— 岔开之后，用户屏幕上是什么。**
 *
 * `doc-tabs.test.ts` 那条纯函数版证的是「tab 建在一个 deriveView 看不见的格子里」。
 * 这里补的是**观感那一半**：右栏被 `wbOpen = true` 强行展开、里面空着 ——
 * 「它说打开了，我看右栏弹出来，可是没有文档」。
 *
 * ⚠️ 跟那边一样，这条是**现状的钉子**，不是契约。修好之后 `view.tabs` 会是 1，
 *    那时把这条翻过来 —— 别把断言改回去迁就实现。
 *
 * ⚠️ `selectAgent("ghost…")` 是**人为造出岔开**（store 的 `selectAgent` 零校验，
 *    这正是 `events/wire.ts` 那条 `agent/select` 的入口）。真机上什么时候会撞上，
 *    这里不证 —— 见 `doc-tabs.test.ts` 末尾「可达性」那段。
 */
describe("#1098 —— 岔开时右栏的观感", () => {
  it("激活的 id 不在列表里 ⇒ openDoc 展开了右栏，里面却是空的", async () => {
    const store = createWorkbenchStore();
    await store.loadAgents();
    const first = store.view.agent?.id;
    expect(first, "至少要扫到一个 agent").toBeTruthy();

    store.selectAgent("ghost-not-in-list");
    store.openDoc("/tmp/a.md", null);

    // ① 渲染源 fallback 生还：界面还在画第一个 agent
    expect(store.view.agent?.id).toBe(first);
    // ② 右栏被打开了（用户看得见这一下）
    expect(store.view.collapsed).toBe(false);
    // ③ 但里面什么都没开 —— 现状（bug 的形状）
    expect(store.view.tabs).toEqual([]);
  });
});
