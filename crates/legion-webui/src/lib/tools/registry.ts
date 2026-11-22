/**
 * ⭐ **平台工具的界面注册表** —— `tool name → 它的 Tool 组件`。
 *
 * ## 为什么需要它（2026-10-17 煊）
 *
 * 之前的写法是在 `SettingsPanel` 里写死：
 *
 * ```svelte
 * {#if tool.name === "legion_show"} ... {:else if tool.name === "legion_vision"} ...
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

/* ════════════════════════════════════════════════════════════════
   ⭐ 分组 —— 设置页「平台工具」那一页按能力家族分组（2026-11-12）

   ## 为什么分组住在 UI 层

   `registry.ts` 的头注释写着「前端不认识任何 tool 名」—— 那句话的判据是
   **「加一个平台工具不该改界面代码」**，不是「前端一个工具名都不能写」。
   这两张表是**呈现层的知识**（谁跟谁是一伙的），跟 tool → 组件 同一层：

       一个工具一处登记，漏了有兜底 ⇒ 加工具仍然是「core 加一条 + 界面自动多一行」

   ⚠️ **未登记的落「其他」组，不会消失**。这跟 `TOOL_UI` 漏了走 GenericTool
      是同一个纪律：「界面上少一个工具」比「多一行朴素条目」更糟。

   ## 正解（将来）

   core 的 `ToolDescriptor` 加 `group` 字段 —— 但那个类型 **MCP 工具也在用**，
   给它加 group 等于污染一个共用契约。真要做得另开一个 platform 专属 view。
   现在不值得（要动 IPC contract + 所有构造点，收益只是「分组更权威」）。
   ════════════════════════════════════════════════════════════════ */

/** 组 id ——— 新增组要同时在 i18n 里加 `toolGroup<X>` / `toolGroup<X>Sub` 两条 */
export type ToolGroup = "present" | "web" | "self" | "todo" | "other";

/**
 * 显式表：
 *
 * | 组 | 判据 |
 * |---|---|
 * | `present` | 把东西**推给用户看**（文档 / 图片） |
 * | `web`     | **出网取信息**（现在只有联网搜索）—— 单列一组，因为它会**花钱** |
 * | `self`    | agent **查自己**（账户 / 自己的调用流水） |
 * | `todo`    | 待办家族的 9 个动作（用前缀规则，不逐个列） |
 *
 * ⚠️ 2026-11-13：`legion_theme` 已删除（issue #453），它原本归 `present`。
 */
const TOOL_GROUP: Record<string, ToolGroup> = {
  legion_show: "present",
  legion_vision: "present",
  // ⚠️ 单开一组而不是丢「其他」：这个工具**每次调用扣用户的积分**，
  //    用户在设置里翻到它时得一眼知道它在干嘛 —— 「其他 / 还没归类的」是零信息。
  "legion-websearch": "web",
  legion_account: "self",
  legion_audit: "self",
  legion_audit_detail: "self",
  legion_audit_dump: "self",
  legion_chat_dump: "self",
};

/**
 * 前缀规则 —— 给成族的工具用，免得逐个列（todo 现在 9 个，还会长）。
 *
 * ⚠️ **顺序无关**（现在只有一条）。真出现两条重叠时**先命中先生效**，
 *    所以更具体的写在前面。
 */
const GROUP_RULES: [RegExp, ToolGroup][] = [[/^legion_todo_/, "todo"]];

/** 查一个工具属于哪组。未登记 ⇒ `"other"`（**永远返回一个能用的值**）。 */
export function toolGroupFor(name: string): ToolGroup {
  const explicit = TOOL_GROUP[name];
  if (explicit) return explicit;
  for (const [re, group] of GROUP_RULES) {
    if (re.test(name)) return group;
  }
  return "other";
}

/** 组的展示顺序 —— 也是数组顺序，所以「其他」永远吊在最下面 */
export const TOOL_GROUP_ORDER: ToolGroup[] = [
  "present",
  "web",
  "self",
  "todo",
  "other",
];
