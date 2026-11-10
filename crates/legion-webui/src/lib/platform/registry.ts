/**
 * ⭐ **平台模块的注册表** —— `activeNav` → 组件。
 *
 * ## 判据（v9 规范 §6）：加第七个模块不用改路由
 *
 * 反面写法是 `{#if id === "todo"}…{:else if id === "calendar"}…` —— 套下去会变成
 * 一棵越来越深的 if 树，每加一个模块都要动 `App.svelte`。
 *
 * 这里只回答一个问题：**这个 nav id 有对应模块吗？**
 *
 * ## ⚠️ 不在这张表里的两种情况，别混
 *
 * | nav id | 谁处理 |
 * |---|---|
 * | `""`（没有选中） | 渲染 stage（聊天 + 工作台）—— **默认态** |
 * | `"settings"` | **覆盖层**，盖在 stage 上（它是「路过」，不是「待着」） |
 * | `"dev"` | 调试面板（只在 dev 构建） |
 *
 * 所以顺序必须是：**先判设置/调试，再查这张表，最后 fallback 到 stage。**
 */

import type { Component } from "svelte";
import TodoPanel from "$lib/todo/TodoPanel.svelte";
import McpPanel from "$lib/mcp/McpPanel.svelte";
import type { NavId } from "$lib/shell/nav";

/** 一个平台模块。 */
export type PlatformModule = {
  /** nav id（左栏那个） */
  id: NavId;
  /** 面板组件 —— 它自己负责 `PlatformPanel` 外壳和内容 */
  component: Component;
};

/**
 * 已实现的平台模块。
 *
 * ⚠️ 只有真做了界面才登记在这里 —— **不登记"灰条占位"**：
 * 那样点了会出现一个空白面板，比"点不动"更让人困惑。
 */
export const platformModules: PlatformModule[] = [
  { id: "todo", component: TodoPanel },
  // ⭐ MCP 管理（issue #355）—— P0 先给入口，三个视图在 P3。
  //    登记了但它现在只是占位壳，**这不违反上面那条「别登记灰条占位」**：
  //    占位壳说的是「界面还没做」（事实），灰条占位说的是「你一个都没有」（撒谎）。
  { id: "mcp", component: McpPanel },
];

/** 查表：这个 nav id 有模块吗？ */
export function moduleFor(id: string): Component | null {
  return platformModules.find((m) => m.id === id)?.component ?? null;
}
