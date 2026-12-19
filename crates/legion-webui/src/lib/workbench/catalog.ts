/**
 * 工作台目录（**真发现**，阶段 1）—— 内建平台 app + 已安装 MCP server 的 UI 工具。
 *
 * ## 之前（2026-11-23 起）
 *
 * `store` 的 `workbenches` 直接 `return WORKBENCHES`（`fixtures.ts` 里只有两条
 * 内建 app：文档 / 浏览器）⇒ 就算某个已安装 server 的 `tools/list` 里带着
 * `_meta.ui.resourceUri`，它**也永远进不了目录**（G1–G3）。
 *
 * ## 现在
 *
 * 目录 = [`catalogOf`]：内建 app + 从 `listMcpServers` 的 `tools[].uiResource`
 * 发现的 MCP App。**唯一一份**（`store.workbenches` / `view` / `syncMCP` 都从
 * `store` 的 `catalog` 取，不再各自读常量）。
 *
 * ## 发现规则
 *
 * | 判据 | 为什么 |
 * |---|---|
 * | `configPresent === true` | 盘上真有配置文件（界面只看这类；同 `installedVisible`）|
 * | `status === "ready"` | 没 Ready ⇒ 没跑过 `tools/list` ⇒ `tools` 是空的，无从发现 |
 * | 工具带 `uiResource` | 有 `_meta.ui.resourceUri` 的工具才是 MCP App 的入口 |
 * | 一个 server 有 **多个** UI 工具 | 每个工具是一条 app（id 里带工具名）|
 *
 * ⚠️ 一个 server 只有一条 UI 工具时，卡片名字用 **server 的名字**（用户认的是它）；
 *    多条时带上工具名，不然两个条目同名、tab 上分不清。
 *
 * ⚠️ **不编名字/图标**：`badge` 取名字第一个字（MCP App 没有可用的图标来源），
 *    `src` 写「serverId · 工具名」—— 全部来自真数据。
 *
 * ⭐ 副行（`desc`）用**入口工具自己报的 `description`** —— 首行、有就填。
 *    之前副行只有 `src`（`excalidraw · create_view` 那种技术标识）—— 那是「哪来的」，
 *    不是「是干嘛的」。真数据里本来就有说明，别拿一句 id 顶上去。
 *    `description` 空/全空白 ⇒ 不填（`appDescOf` 退回 `src`）—— 不编。
 */

import type { McpServerView } from "$lib/ipc/contract";
import type { Workbench } from "./model";

/** MCP App 的工作台 id —— **不是 URL**，只用于 tab / 目录键。 */
export function mcpAppId(serverId: string, tool: string): string {
  return `mcp:${serverId}:${tool}`;
}

/** 一个 server 里带界面的那些工具 */
function uiToolsOf(s: McpServerView) {
  return s.tools.filter(
    (t): t is typeof t & { uiResource: string } =>
      typeof t.uiResource === "string" && t.uiResource.startsWith("ui://"),
  );
}

/** 名字的第一个字（按 code point，不把 emoji 劈两半） */
function firstGlyph(s: string): string {
  return Array.from(s.trim())[0] ?? "M";
}

/**
 * 工具说明的**首行**（空 / 空白 ⇒ `undefined`）。
 *
 * ⚠️ 只取首行：create_view 的 description 是三行（后面两行是给模型看的调用建议），
 *    启动台卡片只有一行（`line-clamp-1`）。全给进去也只会被截成第一行。
 */
function firstLine(s: string | undefined): string | undefined {
  const line = s?.split(/\r?\n/)[0]?.trim();
  return line ? line : undefined;
}

/**
 * 把已安装 server 的「UI 工具」翻成工作台条目。
 *
 * 判据见文件头。输入是 `listMcpServers` 的返回值（`McpServerView[]`）—— 它由
 * `mcpStore.installed` 提供，所以安装 / 卸载 / 停止 / 重启后目录**自动**跟着变。
 */
export function mcpWorkbenches(servers: McpServerView[]): Workbench[] {
  const out: Workbench[] = [];
  for (const s of servers) {
    if (!s.configPresent) continue; // 盘上没文件的不进界面（同 installedVisible 的口径）
    if (s.status !== "ready") continue; // 没起来 ⇒ 没有 tools/list ⇒ 不知道有没有 UI
    const tools = uiToolsOf(s);
    if (tools.length === 0) continue;
    const multi = tools.length > 1;
    for (const t of tools) {
      const display = multi ? `${s.name} · ${t.name}` : s.name;
      out.push({
        id: mcpAppId(s.id, t.name),
        name: display,
        badge: firstGlyph(s.name || s.id),
        // 来源条：技术标识（serverId · 工具名）—— 一眼看出是哪个 server 的哪个入口
        src: `${s.id} · ${t.name}`,
        // 副行：入口工具自己的说明首行（没给 ⇒ undefined ⇒ 退回 src）
        desc: firstLine(t.description),
        mount: { kind: "mcp", serverId: s.id, tool: t.name },
      });
    }
  }
  return out;
}

/**
 * 完整目录：内建平台 app 在前，MCP App 在后。
 *
 * ⚠️ **这是唯一入口** —— store 的 `workbenches` / `view` / `syncMCP` / candidates
 * 都用它算出来的那一份，别在别处再拼一次。
 */
export function catalogOf(builtins: Workbench[], servers: McpServerView[]): Workbench[] {
  return [...builtins, ...mcpWorkbenches(servers)];
}
