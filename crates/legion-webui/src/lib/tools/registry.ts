/**
 * ⭐ **平台工具的界面注册表** —— 一份「tool name → 它的界面」的映射。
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
 * 现在：`SettingsPanel` 只做一件事 —— **遍历 tool 列表，逐个查表渲染**。
 * 加工具 = 加一条 core + （可选）加一条注册表，**SettingsPanel 一行不动**。
 *
 * ## ⚠️ 为什么是 TS 不是 JSON（明确反对 JSON）
 *
 * | | JSON | TS |
 * |---|---|---|
 * | 存组件引用 | ❌ 只能存字符串路径 → 动态 import | ✅ 直接引组件 |
 * | 打包器静态分析 | ❌ tree-shaking 失效（生产包里 dev 块会漏打进去） | ✅ |
 * | 路径写错 | ❌ 运行时才炸 | ✅ 编译期报错 |
 * | 漏了 key | ❌ 静默走默认 | ✅ 类型检查 |
 *
 * 这跟项目一贯手法一致：**TS 就是校验器**
 * （`mock-adapter` 靠它强制同步、i18n 靠 `const en: Messages` 强制同形状）。
 *
 * ## ⭐ 两层，不是一份
 *
 * ```
 * Rust: ToolDescriptor { name, description }   ← 数据（agent 读的是它）
 *                    ↕  关联键 = name
 * WebUI: TOOL_UI[name] → { card?, debug? }     ← 呈现（人看的是它）
 * ```
 *
 * Rust 不知道有 UI，前端不知道工具怎么实现。**`name` 是唯一契约点。**
 *
 * ## ⭐ 不是每个工具都需要专属 card
 *
 * | 层 | 什么时候用 | 成本 |
 * |---|---|---|
 * | **通用卡**（默认，`GenericCard`） | 大多数工具：名字 + 摘要 + dev 调试区 | **0**，不用写前端 |
 * | **专属卡**（可选） | 需要特殊交互（如 `legion_show` 的文档路径框） | 写一个组件 |
 *
 * 门槛设计成"**加工具的最短路径 = 只写 core**"，
 * 否则人会为了省事把所有逻辑塞回 SettingsPanel（回到老路）。
 */

import type { Component } from "svelte";
import type { ToolDescriptor } from "../ipc/contract";

import { DEV_MODE } from "../shell/shell.svelte";
import ThemeDebug from "./legion_theme/Debug.svelte";
import ShowDebug from "./legion_show/Debug.svelte";

/** 每个工具可以有的两块界面 —— **都可以不给**。 */
export type ToolUi = {
  /**
   * 设置部分的**专属呈现**。
   * 不给 ⇒ 用 `GenericCard`（名字 + 摘要）。
   */
  card?: Component<{ tool: ToolDescriptor; onDone: () => void }>;
  /**
   * dev 调试区（**只在 dev 构建里渲染**，框架负责包 `{#if DEV_MODE}`）。
   * 不给 ⇒ 显示「（这个工具还没有调试入口）」。
   *
   * ⚠️ 组件内部**不要再判断 DEV_MODE** —— 那是框架的事，
   *    每个工具各写一遍必然有人忘。
   */
  debug?: Component<{ tool: ToolDescriptor; onDone: () => void }>;
};

/**
 * ⭐ **注册表**：加一个平台工具时，在这里加一行（想让界面特殊一点的话）。
 *
 * ⚠️ 没登记的 tool **不会消失** —— 它会走通用卡 + 「还没有调试入口」。
 *    这是有意的：界面上"少一个工具"比"多一张朴素卡"更糟（人会以为工具没装上）。
 */
export const TOOL_UI: Record<string, ToolUi> = {
  // ⚠️ 这两个**都没有专属 card** —— 它们的设置部分就是"名字 + 摘要"，
  //    通用卡够用。这本身就是"通用卡能覆盖大半"的证据（少写两个组件）。
  //    哪天某个工具的设置部分需要特殊交互（开关、下拉、参数表单），再加 `card`。
  // ⚠️ `DEV_MODE ? ... : undefined` 不是多此一举 —— 它让构建器能证明
  //    "生产包里这个引用是死的"，从而把调试组件的代码一起摇掉。
  //    （只写 `debug: ThemeDebug` 时，因为 TOOL_UI 是导出的常量，
  //     bundler 保守保留 ⇒ 生产包里多了几百行不会执行的代码。）
  legion_theme: { debug: DEV_MODE ? ThemeDebug : undefined },
  legion_show: { debug: DEV_MODE ? ShowDebug : undefined },
};

/** 查表。**永远返回对象**（没登记 = 空对象 ⇒ 走通用卡）。 */
export function uiFor(name: string): ToolUi {
  return TOOL_UI[name] ?? {};
}

/** 这个工具有没有专属调试区（给界面判断要不要渲染"还没有调试入口"）。 */
export function hasDebug(name: string): boolean {
  return !!TOOL_UI[name]?.debug;
}
