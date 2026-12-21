/**
 * ⭐ MCP App 空态页 / 错误页的「帮帮我」—— 发进对话的那条消息怎么拼（#1659）。
 *
 * ## 它解决什么
 *
 * 住户状态页（`ResidentState.svelte`）以前只有一句「在对话里让伙伴调一次 xxx」——
 * 一句**只能读、不能点**的话。这里把它变成按钮：点了 ⇒ 宿主拼一条消息 ⇒
 * `chat/send`（`source: "workbench"`）⇒ agent 收到后自己去 attach / 调入口工具
 * ⇒ 结果走 `agent:stream` → `wire.ts` 的 `seedOfCall → setSeed` ⇒ 右栏同一个
 * bridge 从 empty/error 变 ready。**闭环的每一段都现成**，这一层只负责「拼话」。
 *
 * ## 为什么消息里要带 server id
 *
 * 煊 2026-12-20 收的口径：**带上 MCP server id，agent 自己会去 attach**（公共
 * server 谁都能挂，`ensure_usable` 的三道闸只拦「别人的私有」/「被人关了」）。
 * ⇒ 不用在按钮里先查「当前 agent 有没有 attach 这个 server」——那会退化成提示。
 *
 * 消息带四样事实：
 *
 * | 事实 | 从哪来 | 为什么 |
 * |---|---|---|
 * | server id | `WorkbenchTarget.serverId` | agent 靠它 attach（`legion_mcp action=attach id=<server>`）|
 * | 工具名 | `WorkbenchTarget.tool` | 要调哪一个入口工具 |
 * | `inputSchema.required` | `ServerConnection.uiTools[].required` | 不然 agent 得自己翻 schema |
 * | 原文（error 态）| `SessionState.message` | isError / 连接失败的原话，**不吞细节** |
 *
 * ## ⚠️ 按钮必须放在宿主这侧（状态页里），**不是** App 发 `ui/message`
 *
 * App 是不可信的一方 —— 让它发 `ui/message` 等于伪造用户轮次（而且那条路
 * 现在是断的，#1640）。这条退路是宿主自己 `bus.emit`，跟用户点发送同一条。
 *
 * ## 纯函数
 *
 * 拼话逻辑在这里，组件（`DockResident.svelte`）只算事实、调一次 `helpRequestOf`
 * 再 `bus.emit` —— 可 vitest，不用开浏览器。
 */

import { t } from "$lib/i18n/index.svelte";
import type { DomainEvent } from "$lib/events/events";

/** 拼「帮帮我」那条消息要的四样事实（多一个少一个都影响 agent 能不能一次接住） */
export type HelpFacts = {
  /** MCP server 的 id（registry 键，如 `sentry-mcp`）—— agent 靠它 attach */
  serverId: string;
  /** 入口工具名（`_meta.ui.resourceUri` 指向本 UI 的那个 tool） */
  tool: string;
  /**
   * 入口工具 `inputSchema.required` 的字段名。
   *
   * `null` = **还不知道**（连 server / `tools/list` 没拿到 ⇒ `session.uiTools` 为空）
   * —— 那就不提「必填」这句，别编一个空数组说「没有必填参数」。
   */
  required: readonly string[] | null;
  /** error 态的原话（isError / 连接失败）；空态没调过 ⇒ `null` */
  error: string | null;
};

/**
 * ⭐ 拼出要发给 agent 的整句话（走 `t()` —— 界面文案一律过 i18n）。
 *
 * 中英两份见 `src/lib/i18n/messages/{zh,en}.ts` 的 `dock.appHelpMessage`：
 *
 * ```text
 * 帮我把 MCP server「sentry-mcp」的 render_issue_chart 调一次，我要看它的界面。
 * 它没有必填参数。打开时它报错：Input Error…
 * ```
 *
 * ⚠️ 这句会以「工作台代你说话：…」上屏给用户看（`events/wire.ts` 的 `chat/send`），
 * 所以是**人话**，不是一串字段名。
 */
export function helpMessageOf(f: HelpFacts): string {
  return t().dock.appHelpMessage(f.serverId, f.tool, f.required, f.error);
}

/**
 * 拼成**领域事件**（`chat/send`，`source: "workbench"`）—— 点击时就 `bus.emit` 它。
 *
 * ⚠️ `source: "workbench"` 不能省：`events/wire.ts` 靠它决定要不要补一句
 *    「工作台代你说话：<text>」；写成 `user` 就是在冒充用户自己打的字。
 */
export function helpRequestOf(f: HelpFacts): Extract<DomainEvent, { type: "chat/send" }> {
  return { type: "chat/send", text: helpMessageOf(f), source: "workbench" };
}

/**
 * ⭐ **工具启动器**（#1701）选了一条 tool ⇒ 让伙伴代你调一次。
 *
 * 跟「帮帮我」是**同一条链**（`helpRequestOf`）—— 区别只在调用方：那个是住户空态 / 错误页，
 * 这个是启动台 dialog。文案也相同（server id + 工具名 + required + 无 error）：
 * 「帮我把 MCP server「x」的 tool 调一次，我要看它的界面。它没有必填参数。」
 *
 * ⚠️ `required` 用 `[]` 表示「schema 里没写 required」—— 此时文案会说「它没有必填参数」，
 *    这跟 `null`（还不知道）不是一回事，所以签名只收 `readonly string[]`。
 */
export function toolAskRequestOf(
  serverId: string,
  tool: { name: string; required: readonly string[] },
): Extract<DomainEvent, { type: "chat/send" }> {
  return helpRequestOf({ serverId, tool: tool.name, required: tool.required, error: null });
}

/** 住户当下的状态（只挑拼句要用的那几样） */
export type HelpSource = {
  serverId: string;
  tool: string;
  /** `session.uiTools` —— 连上并拿到 tools/list 才有 */
  uiTools: readonly { name: string; required: readonly string[] }[];
  /** 住户相位（`DockResident` 的 `phase`；`null` = ready，界面归 App） */
  phase: "loading" | "empty" | "error" | null;
  /** `session.message` —— error 态的原话 */
  message?: string;
};

/**
 * ⭐ 从住户状态里挑出四样事实（`DockResident.askPartner` 的唯一逻辑）。
 *
 * - `required`：在 `uiTools` 里找得到这个入口工具 ⇒ 它的 `required`；找不到 ⇒ `null`
 *   （**不知道** ≠ 空数组 —— 不能拿空数组冒充「没有必填参数」）
 * - `error`：**只有 `phase === "error"` 才带** `message`。别的相位里残留的 message
 *   不能当「出错原文」塞给 agent。
 */
export function helpFactsOf(src: HelpSource): HelpFacts {
  const uiTool = src.uiTools.find((x) => x.name === src.tool);
  return {
    serverId: src.serverId,
    tool: src.tool,
    required: uiTool ? uiTool.required : null,
    error: src.phase === "error" ? (src.message ?? null) : null,
  };
}
