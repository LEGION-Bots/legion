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
 * ⚠️ **不编名字/图标**：`iconUrl` 取图标（`tool.icons` → `server.icons` → toml 兜底，
 *    经 `safeIconSrc` 同一道安全筛）；都没有才退 `badge` 首字。
 *    `src` 写「serverId · 工具名」—— 全部来自真数据。
 *
 * ⭐ 副行（`desc`）用**入口工具自己报的 `description`** —— 首行、有就填。
 *    之前副行只有 `src`（`excalidraw · create_view` 那种技术标识）—— 那是「哪来的」，
 *    不是「是干嘛的」。真数据里本来就有说明，别拿一句 id 顶上去。
 *    `description` 空/全空白 ⇒ 不填（`appDescOf` 退回 `src`）—— 不编。
 *
 * ## ⭐ 两份名单，别合成一份（#1681）
 *
 * | 名单 | 是什么 | 谁在吃 |
 * |---|---|---|
 * | [`catalogOf`]（= `mcpWorkbenches`） | **app 定义**：每条带 `uiResource` 的 UI 工具 | `view.activeApp` / `syncMCP` / `appOfTab` —— 按 id 找得着就能挂 |
 * | [`launcherCatalogOf`]（= `mcpLauncherEntries`） | **启动台入口**：内建 app + 声明了 `entrypoints` 的 MCP App | 右栏启动台（`LaunchPad`）|
 *
 * 规范 §Entrypoints：一个 View 通常是 agent 调它的工具时创建的；只有 Server
 * 声明了 `_meta.ui.entrypoints`，用户才能从 Host 自己的 UI 直接打开它
 * （"Host MUST NOT open as an entrypoint a tool that its Server has not declared as one"）。
 *
 * ⚠️ **只筛启动台的可见入口，不删 app 定义**：没声明 entrypoints 的 UI 工具
 *    （比如 debug-server 的 `debug-tool`）依然在 `catalogOf` 里 —— agent 调它时
 *    右栏照旧挂出 View（`wire.ts` → `openOrFocusApp`）、tab 照旧能挂 iframe。
 *    只是人不能从启动台直接点开（跟内建「文档」的文件 viewer 不占入口一个道理）。
 *
 * ⚠️ 内建 app（文档 / 浏览器等）**一直是入口** —— 它们是 legion 自己的页面，
 *    不靠 MCP 的 entrypoints 声明。
 */

import type { McpIcon, McpServerView } from "$lib/ipc/contract";
import type { Workbench } from "./model";

/** MCP App 的工作台 id —— **不是 URL**，只用于 tab / 目录键。 */
export function mcpAppId(serverId: string, tool: string): string {
  return `mcp:${serverId}:${tool}`;
}

/**
 * 宿主（legion）认的 entrypoint type。
 *
 * 规范 §Entrypoints：`"global"`（从 app 列表直接开）/ `"thread"`（在对话里开）；
 * `"file"` 是 reserved（未来）。**不认识的 type 宿主 MUST ignore** ⇒ 只认这两个。
 */
const SUPPORTED_ENTRYPOINT_TYPES: ReadonlySet<string> = new Set(["global", "thread"]);

/**
 * 这条工具是不是「用户能从宿主 UI 直接打开」的入口。
 *
 * 判据（规范 §Entrypoints）：`_meta.ui.entrypoints` 里有没有宿主认识的 `type`。
 * 没声明 / 空数组 / 只有不认识的 type ⇒ **不是入口**（只在 agent 调它时开 View）。
 *
 * ⚠️ `visibility` **不参与**这个判据 —— 规范明说 `visibility` 管的是 agent / app 的
 *    调用，不管「用户从入口打开」那一次（`["app"]` + entrypoints 也能当入口）。
 * ⚠️ 这里只判数据（`t.entrypoints` 是 `tools/list` 解析后过线的 `string[]`）。
 */
export function isEntrypointTool(t: { entrypoints?: string[] }): boolean {
  return (t.entrypoints ?? []).some((type) => SUPPORTED_ENTRYPOINT_TYPES.has(type));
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
 * 图标 URL 的安全筛 —— 镜像 Rust `domain::mcp::Icon::is_safe_uri`（唯一判据在那边，
 * 前端这一步是渲染前的纵深防御：只放 `https:`（不带 userinfo）/ `data:image/`）。
 * 不合格的返回 `undefined`（不编默认图标）。
 */
export function safeIconSrc(src: unknown): string | undefined {
  if (typeof src !== "string") return undefined;
  const s = src.trim();
  const lower = s.toLowerCase();
  if (lower.startsWith("data:")) return lower.slice(5).startsWith("image/") ? s : undefined;
  if (lower.startsWith("https://")) {
    const authority = s.slice(8).split("/")[0] ?? "";
    return authority && !authority.includes("@") ? s : undefined;
  }
  return undefined;
}

/** 从一串 icons 里挑第一张安全的（保序；全坏 ⇒ undefined） */
function iconOfIcons(icons: McpIcon[] | undefined): string | undefined {
  for (const ic of icons ?? []) {
    const src = safeIconSrc(ic?.src);
    if (src) return src;
  }
  return undefined;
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
 *
 * ⚠️ `onlyEntrypoints` 只决定**哪些工具出列表**（启动台入口）—— 条目形状一模一样；
 *    没声明 entrypoints 的工具仍在「全量定义」那份里（`mcpWorkbenches`）。
 */
function buildWorkbenches(servers: McpServerView[], onlyEntrypoints: boolean): Workbench[] {
  const out: Workbench[] = [];
  for (const s of servers) {
    if (!s.configPresent) continue; // 盘上没文件的不进界面（同 installedVisible 的口径）
    if (s.status !== "ready") continue; // 没起来 ⇒ 没有 tools/list ⇒ 不知道有没有 UI
    const tools = uiToolsOf(s).filter((t) => !onlyEntrypoints || isEntrypointTool(t));
    if (tools.length === 0) continue;
    const multi = tools.length > 1;
    for (const t of tools) {
      const display = multi ? `${s.name} · ${t.name}` : s.name;
      // 优先级：工具自己的 icons → server 自报 icons / toml 兜底（view_of 已合并）
      const iconUrl = iconOfIcons(t.icons) ?? iconOfIcons(s.icons);
      out.push({
        id: mcpAppId(s.id, t.name),
        name: display,
        badge: firstGlyph(s.name || s.id),
        // 有安全图标才带 iconUrl；没有就不写键，渲染退首字 badge
        ...(iconUrl ? { iconUrl } : {}),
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
 * **app 定义**（全量）：每条带 `uiResource` 的 UI 工具都算一条 ——
 * 不管它申没声明 `entrypoints`。
 *
 * ⚠️ 这份决定「按 id 能不能找到这个 app、能不能挂 tab」（`view.activeApp` /
 *    `syncMCP` / agent 调工具后的 `openOrFocusApp`），**不是**启动台要列什么。
 *    启动台看 [`mcpLauncherEntries`]。
 */
export function mcpWorkbenches(servers: McpServerView[]): Workbench[] {
  return buildWorkbenches(servers, false);
}

/**
 * **启动台入口**：只取声明了 `entrypoints`（宿主认识的 type）的 UI 工具。
 *
 * 这是**视觉层面**的过滤（#1681）：人能从右栏启动台点开的 app 入口。
 * 没声明的 UI 工具不进启动台，但仍是 app 定义（agent 调它时右栏照旧开 View）。
 */
export function mcpLauncherEntries(servers: McpServerView[]): Workbench[] {
  return buildWorkbenches(servers, true);
}

// ============ 工具启动器（#1701）============
//
// 「有 UI、但没有 entrypoints」的工具：宿主**不能**把它当入口直接打开（规范 §Entrypoints），
// 但可以「asks the agent to make that call」（同一节 Host behavior）。
// ⇒ 启动台给一张 **server 级**的卡，点开 dialog 列可委托的工具，选一条 ⇒ 发一条
//   `chat/send` 给当前会话的伙伴，让它去调（复用 #1659「帮帮我」那条链）。
//
// ⚠️ 这是**便利功能**，不是 entrypoint：它不直接开 View、也不保证无副作用。
// ⚠️ 只列 **agent 调得动** 的工具（规范 §visibility：`["app"]` 的不在 agent 的工具清单里，
//    列了也点不成，比如 debug-server 的 debug-refresh / debug-log）。

/** 一条可委托的工具（给 dialog 的 list item 用） */
export type ToolLauncherTool = {
  name: string;
  /** 工具说明的**首行**（同 `Workbench.desc` 的口径；没给 ⇒ `undefined`） */
  desc?: string;
  /** `inputSchema.required` 里认出来的字段名（`[]` = schema 没写 / 认不出） */
  required: string[];
};

/** 一个 server 下可委托的工具（启动台里的一张卡 = 一个 server） */
export type ToolLauncherGroup = {
  /** 卡片键 —— **不是** Workbench id（它不产生 tab） */
  id: string;
  serverId: string;
  serverName: string;
  badge: string;
  /** ⭐ server 图标 URL（安全筛过；没有就退 `badge` 首字） */
  iconUrl?: string;
  tools: ToolLauncherTool[];
};

/** 从 `inputSchema`（JSON Schema）里取 `required` —— 不是字符串数组就 `[]`（不编） */
function requiredOf(schema: unknown): string[] {
  if (!schema || typeof schema !== "object") return [];
  const r = (schema as { required?: unknown }).required;
  if (!Array.isArray(r)) return [];
  return r.filter((x): x is string => typeof x === "string");
}

/**
 * 这条工具 **agent 能不能调**（它在不在 agent 的工具清单里）。
 *
 * 规范 §visibility：省略 = `["model", "app"]`（两边都能调）；含 `"model"` ⇒ agent 能调；
 * `["app"]` = 只给界面调。
 */
function agentCallable(t: { visibility?: string[] }): boolean {
  return t.visibility === undefined || t.visibility.includes("model");
}

/**
 * ⭐ **工具启动器**（#1701）：没有 entrypoints、但 agent 调得动的 UI 工具 —— 按 server 归组。
 *
 * 判据（每一条都对应一个真场景，别放宽）：
 *
 * | 判据 | 为什么 |
 * |---|---|
 * | `configPresent === true` + `status === "ready"` | 同 `mcpWorkbenches`：没起来 ⇒ 没有 `tools/list` |
 * | `uiResource` 以 `ui://` 开头 | 有界面才有 View 可看 |
 * | **不是** entrypoint（`!isEntrypointTool`）| 有 entrypoint 的已经是真入口，启动台里已有它 |
 * | **agent 调得动**（见 `agentCallable`）| 委托的是 agent；`visibility:["app"]` 它看不见也调不了 |
 *
 * ⚠️ entrypoint 是 **tool 级** 的：同一个 server 可以既有真入口卡、又有工具启动器卡
 *    （前者只列有 entrypoints 的，后者只列没有的）。
 */
export function mcpToolLaunchers(servers: McpServerView[]): ToolLauncherGroup[] {
  const out: ToolLauncherGroup[] = [];
  for (const s of servers) {
    if (!s.configPresent) continue; // 盘上没文件的不进界面（同 installedVisible 的口径）
    if (s.status !== "ready") continue; // 没起来 ⇒ 没有 tools/list ⇒ 不知道有哪些工具
    const tools = uiToolsOf(s).filter((t) => !isEntrypointTool(t) && agentCallable(t));
    if (tools.length === 0) continue;
    const iconUrl = iconOfIcons(s.icons);
    out.push({
      id: `tool-launcher:${s.id}`,
      serverId: s.id,
      serverName: s.name || s.id,
      badge: firstGlyph(s.name || s.id),
      ...(iconUrl ? { iconUrl } : {}),
      tools: tools.map((t) => ({
        name: t.name,
        desc: firstLine(t.description),
        required: requiredOf(t.inputSchema),
      })),
    });
  }
  return out;
}

/**
 * 完整目录（**app 定义**）：内建平台 app 在前，MCP App 在后。
 *
 * ⚠️ **这是唯一入口** —— store 的 `workbenches` / `view` / `syncMCP` / candidates
 * 都用它算出来的那一份，别在别处再拼一次。
 */
export function catalogOf(builtins: Workbench[], servers: McpServerView[]): Workbench[] {
  return [...builtins, ...mcpWorkbenches(servers)];
}

/**
 * **启动台目录**（人能在右栏启动台点的入口）：内建 app 全算入口 + 声明了
 * `entrypoints` 的 MCP App。
 *
 * ⚠️ 只给启动台（`LaunchPad`）吃 —— `view` / `syncMCP` 那边拿的必须是
 *    [`catalogOf`] 的全量定义，否则 agent 调工具打开的非入口 View 会找不到 app。
 */
export function launcherCatalogOf(builtins: Workbench[], servers: McpServerView[]): Workbench[] {
  return [...builtins, ...mcpLauncherEntries(servers)];
}
