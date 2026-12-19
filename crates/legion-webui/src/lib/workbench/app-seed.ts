/**
 * ⭐ **带真 elements 打开 MCP App** —— 从「对话里的一次工具调用」找到它对应的 App，
 * 并把那次调用的入参 / 结果打包成给 App 的种子数据。
 *
 * ## 为什么要有这个文件（#1617 阶段 3）
 *
 * 之前打开一个 MCP App 只有一条路：启动台点图标 → `runtimes.sync()` →
 * `feedTool(conn, bridge, tool, {}, emit)` —— **拿 `{}` 去调入口工具**。
 * 对 Excalidraw（`create_view`，`elements` 必填）来说，server 回
 * `-32602 Input validation error … "path":["elements"]`，App 里的 `elements`
 * 永远是空的 ⇒ fullscreen 下也挂不出画布（画布条件：`displayMode === "fullscreen"
 * && isFinal && elements.length > 0 && ready`）。
 *
 * 而**对话里一次真实的 `create_view` 调用本来就带着真数据**：
 *
 * | 从哪来 | 有什么 |
 * |---|---|
 * | `agent:stream` 的 `toolCall` | `name`（`mcp_Excalidraw__create_view`）+ `args`（JSON 字符串，含 `elements`）|
 * | `agent:stream` 的 `toolResult` | `result`（完整 `CallToolResult` 的 JSON 字符串，含 `structuredContent.checkpointId`）|
 *
 * （`WorkbenchTool::call` 返回 `v.to_string()` —— 整个 CallToolResult 原样；
 * `chat_message` 里实测就是这个形状。）
 *
 * 所以这里只干两件**纯**事（不碰 store / IPC，可直接单测）：
 *
 * 1. [`mcpAppOfTool`] —— 把 agent 眼里的工具名（`mcp_<server>__<tool>`）对回
 *    目录里的那个 MCP App（`mcp:<server>:<tool>`，见 `catalog.ts` 的 `mcpAppId`）。
 * 2. [`seedOfCall`] —— 把 `args` / `result` 两个字符串解成要推给 App 的
 *    `tool-input.arguments` 与 `tool-result`。
 *
 * ## ⚠️ 工具名是**清洗过**的
 *
 * `legion-ides/src/workbench_tool.rs` 的 `qualified_name` 是
 * `mcp_${sanitize(server_id)}__${sanitize(tool)}`，而 `sanitize_tool_name`
 * （ides-core）把非 `[A-Za-z0-9_-]` 的字符逐个换成 `_`（`adai.gitea` → `adai_gitea`）。
 * 这是**有损**的 —— 所以不能拿名字反推 id，只能是「拿目录里每个 UI 工具算出它
 * 该叫的名字，再跟事件里的名字比」（算不出来就别猜）。
 *
 * 另外接受**未清洗的原名**（`mcp_${id}__${tool}`）：本地库里真有这种历史记录
 * （`mcp_adai.gitea__issue_read`），是清洗上线之前落库的。
 */

import type { McpServerView } from "$lib/ipc/contract";
import { mcpAppId } from "./catalog";

/**
 * Rust `ides_core::sanitize_tool_name` 的**镜像**（不是近似）。
 *
 * 规则：合法字符（ASCII 字母 / 数字 / `_` / `-`）原样保留，其余**逐个**换成 `_`。
 * ⚠️ 别用 `char::is_alphanumeric` 那种「非 ASCII 一律换」—— 判据是逐字符的 ASCII 白名单。
 */
export function sanitizeToolName(name: string): string {
  return name.replace(/[^A-Za-z0-9_-]/g, "_");
}

export type McpAppHit = {
  /** 目录里的工作台 id（`mcp:<serverId>:<tool>`） */
  appId: string;
  serverId: string;
  tool: string;
};

/** 一个 server 里带界面的那些工具（跟 `catalog.ts` 的 `uiToolsOf` 同一个判据） */
function uiToolsOf(s: McpServerView) {
  return s.tools.filter(
    (t): t is typeof t & { uiResource: string } =>
      typeof t.uiResource === "string" && t.uiResource.startsWith("ui://"),
  );
}

/**
 * 一个 agent 侧工具名 → 它对应的 MCP App。
 *
 * 判据跟工作台目录（`catalog.ts` 的 `mcpWorkbenches`）**对齐**：只有
 * `configPresent && status === "ready"` 的 server、且工具带 `uiResource` 才算一条 App。
 * 不是 App 工具（普通工具 / 没 ready / 没 uiResource）⇒ `null`。
 *
 * ⚠️ 撞名不猜：顺序扫到的第一条命中就返回 —— 这跟 Rust 侧 `dedupe_names`
 * 「两个撞名的只装先出现的」同一口径（真撞了那边会 `tracing::error!` 出声）。
 */
export function mcpAppOfTool(name: string, servers: McpServerView[]): McpAppHit | null {
  for (const s of servers) {
    if (!s.configPresent) continue;
    if (s.status !== "ready") continue;
    for (const t of uiToolsOf(s)) {
      const cleaned = `mcp_${sanitizeToolName(s.id)}__${sanitizeToolName(t.name)}`;
      const raw = `mcp_${s.id}__${t.name}`;
      if (name === cleaned || name === raw) {
        return { appId: mcpAppId(s.id, t.name), serverId: s.id, tool: t.name };
      }
    }
  }
  return null;
}

/**
 * 要推给 App 的那一份数据 —— `sendToolInput({ arguments })` + `sendToolResult(result)`。
 *
 * ⚠️ `args` 是**对象**（`ui/notifications/tool-input` 的 `params.arguments` 就是对象）；
 *    `result` 原样（CallToolResult 的形状：`{ content, structuredContent?, isError? }`）。
 */
export type ToolSeed = {
  args: Record<string, unknown>;
  /** CallToolResult（原样；解析失败时见 `seedOfCall`） */
  result: unknown;
};

/**
 * 把「对话里那次调用」的两个字符串解成 `ToolSeed`。
 *
 * - `args`：必须是 **JSON 对象**（不是对象 ⇒ `null`：宁可不用这次调用，也不推一个形状不对的 `tool-input`）
 * - `result`：一般是整个 `CallToolResult` 的 JSON 字符串；解析不了 ⇒ 当纯文本包回
 *   `{ content: [{ type: "text", text }] }`（MCP 的 content block 形状 —— 不丢字）
 */
export function seedOfCall(args: string, result: string): ToolSeed | null {
  let a: unknown;
  try {
    a = JSON.parse(args);
  } catch {
    return null;
  }
  if (a === null || typeof a !== "object" || Array.isArray(a)) return null;

  let r: unknown;
  try {
    r = JSON.parse(result);
  } catch {
    r = { content: [{ type: "text", text: result }] };
  }
  return { args: a as Record<string, unknown>, result: r };
}
