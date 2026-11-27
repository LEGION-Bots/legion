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

/**
 * ⭐⭐ **点开「待看」时，那份文档必须落到它自己那个会话的 tab 里**（#1116）。
 *
 * # 这条守的是 `App.svelte` 里那两行的**顺序**
 *
 * ```ts
 * wb.selectAgent(doc.agentId);        // ← 先切
 * wb.openDoc(doc.path, doc.editing);  // ← 再开
 * ```
 *
 * 反过来的 bug 用户直接看得见：**点 t2 的待看，结果你正在看的 t1 右栏
 * 多出一份文档**，而 t2 那边什么都没发生（那份文档再也不会出现在 t2 的右栏，
 * 因为 tab 已经开在 t1 名下了）。
 *
 * # ⚠️ 为什么不用 `view.tabs` 断言
 *
 * `view.tabs` 要 `view.agent` 非 null —— 那要求那个 id **在扫到的 agent 列表里**。
 * 测试环境扫到几个是环境的事（mock / 真目录），拿它当判据就是让一条
 * 「顺序对不对」的测试去依赖「有多少个 agent」。用 `tabsOfAgent(id)`
 * 直接按 id 读，判据跟着它约束的东西走。
 *
 * # ⚠️ 为什么这条值得写
 *
 * 那两行看着可以随便排（都是同步调用），实际不行：`openDoc` 内部读
 * `activeAgentId` 决定写进谁的 `tabs`。这类「两个同步调用之间的隐式依赖」
 * 读代码看不出来，改的人也不会觉得有问题。
 */
describe("#1116 —— 点开待看时的会话落点", () => {
  it("先 selectAgent 再 openDoc ⇒ 落到**切过去那个**会话，原会话不受影响", () => {
    const store = createWorkbenchStore();

    store.selectAgent("t1");
    store.openDoc("/tmp/t1.html", null);
    expect(store.tabsOfAgent("t1")).toHaveLength(1);

    // 用户点了 t2 的待看：**先切，再开**
    store.selectAgent("t2");
    store.openDoc("/tmp/t2.html", null);

    expect(store.tabsOfAgent("t2")).toHaveLength(1);
    // ⭐ 关键：t1 还是 1 个 —— t2 那份**没串过来**
    expect(store.tabsOfAgent("t1")).toHaveLength(1);
  });

  /**
   * ⚠️ **反例**：不切会话直接 `openDoc` ⇒ 落到**原**会话。
   *
   * 这条不是重复判据 —— 它把「顺序反了会怎样」变成可执行的形状。
   * 没有它的话，上面那条只证明「先切再开是对的」，证不出「反过来是错的」
   * （也许两者都落到 t2？那顺序就无所谓，那两行注释就是废话）。
   */
  it("反例：不切会话直接 openDoc ⇒ 落到**原**会话（所以顺序不能反）", () => {
    const store = createWorkbenchStore();
    store.selectAgent("t1");

    // 想开 t2 的那份，但忘了先切
    store.openDoc("/tmp/t2.html", null);

    // t1 名下多了一份 t2 的文档 —— 这就是那个 bug 的形状
    expect(store.tabsOfAgent("t1")).toHaveLength(1);
    // 而 t2 那边什么都没有
    expect(store.tabsOfAgent("t2")).toHaveLength(0);
  });
});

/**
 * ⭐ **启动时默认选谁**（issue #1111）。
 *
 * 判据从「`agents[0]`」变成「**总管优先，否则 `agents[0]`**」。
 *
 * ## ⚠️ 为什么这三条必须都在
 *
 * | 场景 | 不测会怎样 |
 * |---|---|
 * | 传了总管 | 「默认进总管的会话」这条需求压根没被证 |
 * | 不传 | 其余调用点（`PartnersSection` 改完资料刷新）行为变了没人发现 |
 * | 传了个不在列表里的 | 选一个不存在的 id ⇒ 会话区全空，看着像应用坏了 |
 *
 * ⚠️ 这里用的是 mock 的 agent 夹具（`adai` / `er`，id 字典序第一个是 `adai`），
 * 所以「选了 `er`」不能是碰巧 —— 它正好是字典序第二个。
 */
describe("启动默认选中（#1111）", () => {
  it("传了总管的 id ⇒ 选他，不是字典序第一个", async () => {
    const store = createWorkbenchStore();
    await store.loadAgents("er");
    expect(store.view.agent?.id).toBe("er");
  });

  it("不传 ⇒ 仍然是第一个（其余调用点行为不变）", async () => {
    const store = createWorkbenchStore();
    await store.loadAgents();
    expect(store.view.agent?.id).toBe("adai");
  });

  it("传了一个不在列表里的 id ⇒ 回落第一个，不选一个不存在的", async () => {
    const store = createWorkbenchStore();
    await store.loadAgents("查无此人");
    expect(store.view.agent?.id).toBe("adai");
  });
});
