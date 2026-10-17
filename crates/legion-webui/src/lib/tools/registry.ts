/**
 * ⭐ **平台工具的界面注册表** —— `tool name → 它的 Tool 组件`。
 *
 * ## 为什么需要它（2026-10-17 煊）
 *
 * 之前的写法是在 `SettingsPanel` 里写死：
 *
 * ```svelte
 * {#if tool.name === "legion_theme"} ... {:else if tool.name === "legion_show"} ...
 * ```
 *
 * ⇒ **加一个工具就要改 SettingsPanel**（O(N) 个改点），
 *   而且忘改就"core 里加了工具、界面上什么也没有"。
 *
 * 现在：`SettingsPanel` 只做 `{#each tools}<Entry />{/each}` —— **不认识任何 tool 名**。
 *
 * ## ⭐ 一个 tool 一个组件（不是 card+debug 两个）
 *
 * 每个 tool 组件**内部**用 `<ToolCard>` 的槽（`setting` / `debugPanel`）：
 *
 * ```svelte
 * <!-- lib/tools/legion_show/Tool.svelte -->
 * <ToolCard {tool}>
 *   {#snippet setting()}    ← 这个工具的配置控件
 *   {#snippet debugPanel()} ← 这个工具的调试操作
 * </ToolCard>
 * ```
 *
 * 好处（煊的原话）：
 * > 这样每个具体 toolcard 就不用管怎么切 isDev 了。
 * > 而且他们还可以把自己的工具配置 setting 控件定义在这里。
 *
 * ⚠️ **`{#if DEV_MODE}` 只在 `ToolCard.svelte` 里写一次** ——
 *    tool 作者写 debugPanel 时压根不用想 dev/prod。
 *
 * ## ⚠️ 为什么是 TS 不是 JSON（明确反对 JSON）
 *
 * | | JSON | TS |
 * |---|---|---|
 * | 存组件引用 | ❌ 只能存字符串路径 → 动态 import | ✅ 直接引组件 |
 * | 路径写错 | ❌ 运行时才炸 | ✅ 编译期报错 |
 * | 漏了 key | ❌ 静默走默认 | ✅ 类型检查 |
 *
 * 同族纪律：`mock-adapter` 靠 TS 强制同步、i18n 靠 `const en: Messages` 强制同形状。
 *
 * ## 两层，不是一份
 *
 * ```
 * Rust:  ToolDescriptor { name, description }   ← 数据（agent 读它）
 *                   ↕  关联键 = name
 * WebUI: TOOL_UI[name] → Tool 组件               ← 呈现（人看它）
 * ```
 *
 * Rust 不知道有 UI，前端不知道工具怎么实现。**`name` 是唯一契约点。**
 */

import type { Component } from "svelte";
import type { ToolDescriptor } from "../ipc/contract";

import ThemeTool from "./legion_theme/Tool.svelte";
import ShowTool from "./legion_show/Tool.svelte";

/** 一个 Tool 组件的形状（所有工具组件都必须能接受这两个 props）。 */
export type ToolComponent = Component<{
  tool: ToolDescriptor;
  onDone: () => void;
}>;

/**
 * ⭐ **注册表**：加一个平台工具时，在这里加一行（想让界面特殊一点的话）。
 *
 * ⚠️ 没登记的 tool **不会消失** —— 它会走 `GenericTool`（名字 + 摘要 +
 *    「还没有调试入口」）。这是有意的：界面上"少一个工具"比"多一张朴素卡"更糟
 *    （人会以为工具没装上）。
 */
export const TOOL_UI: Record<string, ToolComponent> = {
  legion_theme: ThemeTool,
  legion_show: ShowTool,
};

/** 查表。没登记 ⇒ 走通用组件（**永远返回一个能渲染的组件**）。 */
export function toolComponentFor(name: string): ToolComponent | undefined {
  return TOOL_UI[name];
}

/** 这个工具有没有专属界面（没有 = 会用 GenericTool）。 */
export function hasCustomUi(name: string): boolean {
  return !!TOOL_UI[name];
}
