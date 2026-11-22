/**
 * ⭐ **聊天头的「右栏开合」按钮不许再被拆掉**（issue #836，2026-11-22）
 *
 * ══════════════════════════════════════════════════════════════
 * 先读这段：这个文件**测不到什么**
 * ══════════════════════════════════════════════════════════════
 *
 * 项目的 vitest 环境是 **node**（没有 jsdom / happy-dom —— 本仓库若干处写明的
 * 刻意取舍：「不为一条测试加依赖」）。⇒ **这里点不了按钮**，复现不出 `onclick`。
 *
 * 所以本文件钉的是「源码里写了什么」，**不是**「运行时点了真的生效」。它防的是
 * **回退**（有人把这个 button 再删一次、或者把 `onclick` 换成空函数），不证明效果。
 *
 * 下面这些是谁验的：
 *
 * | 判据 | 谁验 |
 * |---|---|
 * | `togglePane()` → `view.collapsed` 真的翻 | `workbench/store.test.ts`（真值） |
 * | `workbench/toggle` → 调 `wb.togglePane()` | `events/bus.test.ts`（已有） |
 * | 按钮在 `…` 右边 + 点了 `aria-expanded` 翻转 | 本文件（源码）+ 浏览器 CDP 实测 |
 * | 点下去**画面**有没有变化 | **验不了** —— 右栏渲染端还是零（#239 第二步） |
 *
 * # 为什么这条值钱
 *
 * 这个按钮 2026-11-11 被删过一次（煊：「直接去掉」），删的理由当时是对的：
 * 右边没有栏，点了画面零反应。**但管道 ②③④⑤ 全通、只有这一个 `<button>` 缺** ——
 * 所以它不是「新功能」，是「把断掉的线接回最上游」。
 *
 * 这种「删掉时对、后来前提反了却没人记得装回来」的位置，正是闸门该守的地方：
 * 否则下一个看到 `panelOpen` / `onTogglePanel` 是僵尸 prop 的人，很可能
 * **再一次把它们删掉**，而不是发现少了个 button。
 */

// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 同样的取舍见
//    `src/lib/components/avatar-mount-deps.test.ts` 的文件头。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const read = (rel: string) =>
  readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/**
 * 剥掉 HTML 注释和 `.svelte` 的 `<!-- -->`。
 *
 * ⚠️ 必须剥 —— 这个按钮上方那段注释**大段复述**了模板内容（`data-testid`、
 * `onclick={onTogglePanel}`、`[|]`），不剥的话断言会命中注释，自己骗自己。
 *    同样的坑见 `bubble-css.test.ts` / `avatar-mount-deps.test.ts`。
 */
function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const CHAT_PANE = stripComments(read("./ChatPane.svelte"));
const APP = stripComments(read("../../App.svelte"));

describe("聊天头的右栏开合按钮（#836）", () => {
  it("按钮在：`data-testid=\"chat-toggle-dock\"` 的 `<Button>` 基元", () => {
    // ⚠️ 必须是基元 `<Button>`，不是裸 `<button>` —— CI 的裸元素闸门打回过一版
    //    （`check:tokens` 带 `GATES_BLOCKING=1`：ChatPane 4 → 5）。
    //    这个断言就是那条闸门的前端侧双保险。
    expect(CHAT_PANE).toMatch(/<Button[^>]*data-testid="chat-toggle-dock"/);
    // 反面：同一处不允许裸 button 带这个 testid
    expect(CHAT_PANE).not.toMatch(/<button[^>]*data-testid="chat-toggle-dock"/);
  });

  it("⭐ 位置在 `…`（`</Menu>`）**右边** —— 煊 2026-11-22 拍板", () => {
    const menuEnd = CHAT_PANE.indexOf("</Menu>");
    const toggleBtn = CHAT_PANE.indexOf('data-testid="chat-toggle-dock"');
    expect(menuEnd, "找不到 `</Menu>` —— 定位锚点变了，先看 ChatPane 的聊天头").toBeGreaterThan(-1);
    expect(toggleBtn, "找不到开合按钮").toBeGreaterThan(-1);

    // ⭐ 位置判据：DOM 顺序上在 `…` 之后
    expect(toggleBtn).toBeGreaterThan(menuEnd);

    // ⭐ 还要在右侧：必须在那个 `flex-1` 弹性占位之后，
    //    否则「在 Menu 右边」也可能是被摆到了标题区。
    const spacer = CHAT_PANE.indexOf('<span class="flex-1"></span>');
    expect(spacer).toBeGreaterThan(-1);
    expect(toggleBtn).toBeGreaterThan(spacer);
  });

  it("点它 ⇒ 调 `onTogglePanel`（不是空函数、不是别的动作）", () => {
    expect(CHAT_PANE).toMatch(/onclick=\{onTogglePanel\}/);
  });

  it("高亮 + 无障碍态都绑 `panelOpen`", () => {
    // 视觉：跟 `…` 同一种表达 —— 都走 `headBtnClass()` 那份共享样式。
    // ⚠️ 不能写 `class:on`（组件不支持该指令），也不能各自拼一份 class。
    expect(CHAT_PANE).toMatch(/class=\{headBtnClass\(panelOpen\)\}/);
    // 读屏：展开/收起是**可逆状态**，必须播报
    expect(CHAT_PANE).toMatch(/aria-expanded=\{panelOpen\}/);
  });

  it("⭐ 两个按钮共用同一份 class 常量（不许两份实现）", () => {
    // `…` 和右栏开合是**同一个控件**（聊天头图标按钮）。
    // 各写一份 class 的后果：改一处漏一处，最后两个按钮粗细/颜色不一样。
    const calls = CHAT_PANE.match(/class=\{headBtnClass\(/g) ?? [];
    expect(calls.length).toBe(2);
    // 反面：不允许再有按钮写 `class="ch-btn"`（那套 scoped CSS 已退休）
    expect(CHAT_PANE).not.toMatch(/class="ch-btn"/);
  });

  it("aria-label 走 i18n 的**现成** key（不是硬编码中文）", () => {
    // 这两个 key 是那个 `[|]` 被拆时留下的，一直零消费者 —— 正好接上
    expect(CHAT_PANE).toMatch(/t\(\)\.chat\.collapseWorkbench/);
    expect(CHAT_PANE).toMatch(/t\(\)\.chat\.expandWorkbench/);
  });

  it("图标是 lucide 的 `PanelRight`，不是字符 `[|]`", () => {
    // `check:icons` 会拦新增的字符图标 —— 这里再钉一次，因为它是**语义**要求：
    // 图标方向要跟它控制的栏一致（右侧）。
    expect(CHAT_PANE).toMatch(/<PanelRight\b/);
    expect(CHAT_PANE).not.toMatch(/\[\|\]/);
  });

  it("上游没断：`App.svelte` 仍在传 `panelOpen` / `onTogglePanel`", () => {
    expect(APP).toMatch(/panelOpen=\{!view\.collapsed\}/);
    expect(APP).toMatch(/onTogglePanel=\{\(\)\s*=>\s*bus\.emit\(\{\s*type:\s*"workbench\/toggle"\s*\}\)\}/);
  });
});
