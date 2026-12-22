/**
 * MCP Apps 宿主原语 —— legion 当 Host 的最小实现。
 *
 * ## 角色（详见 docs/design.md D11「角色关系」）
 *
 *     View（工作台，跑在 iframe 里）
 *        ↕ ② JSON-RPC over postMessage   ← AppBridge（我们）↔ App（工作台作者）
 *     Host（本模块）
 *        ↕ ① MCP（JSON-RPC over HTTP）
 *     MCP Server
 *
 * ## 这里只放**原语**，不管生命周期
 *   - 生命周期（什么时候连、什么时候拆）在 `runtimes.svelte.ts`
 *   - 本文件是纯函数/纯类，**不依赖 Svelte**，可单测
 *
 * ## ⚠️ 一个踩过的坑（务必别重犯）
 * 最初把这一整套塞进组件的 `$effect`，且 `$effect` 里对一个 `$state` **又读又写**
 * （`logs = [...logs.slice(), s]`）→ **无限循环** → 每轮新建一个连接 →
 * 连接泄漏 + 浏览器资源耗尽 → **页面主线程卡死**（CDP 都读不出 DOM）。
 * 教训：**写 $effect 时，同步段里不要读自己会写的 $state**。
 * 现在：状态由 `sessions` 管，组件只用**动作**驱动，不用 effect 编排。
 *
 * ## ⭐ 事件出口（emit）—— 本模块**不认识** chat / workbench 任何 store
 *
 * 宿主只往外 `emit(HostEvent)`，谁关心谁订阅。这不是洁癖：
 * 工作台 × agent × server 是 **N×M 的网状**，直接互相调用会迅速烂掉。
 * ✅ 总线已落地（2026-10-14）：`lib/events/` —— 宿主 emit 的领域事件由 App 转成
 *   `bus.emit(...)`，去 `lib/events/wire.ts` 接线（唯一知道"谁关心什么"的地方）。见 docs/design.md D13。
 */

import { AppBridge, PostMessageTransport, buildAllowAttribute } from "@modelcontextprotocol/ext-apps/app-bridge";
import type {
  McpUiDisplayMode,
  McpUiHostContext,
  McpUiStyles,
} from "@modelcontextprotocol/ext-apps/app-bridge";
import { readHostStyles } from "$lib/theme/host-styles";
import { ipc } from "$lib/ipc";
// ⭐ #1677：View 的 `notifications/message` 要落宿主日志 —— 走前端日志的单一出口
// （`$lib/logger` → `logWrite` IPC → `~/.legion/logs` 的 jsonl）。别名避免和下面
// 本模块的 `const log = logVia(emit)`（只上面板）撞名。
import { log as writeHostLog } from "$lib/logger";
import type {
  McpUiResourceCsp,
  McpUiResourceMeta,
  McpUiResourcePermissions,
} from "$lib/ipc/contract";
import { toSpecPermissions, withCspMeta } from "./csp";

/**
 * 宿主身份 —— **工作台 View 看到的「我是被谁加载的」**（MCP 标准 `Implementation`）。
 *
 * ⚠️ 它**不是常量了**（2026-11-14，#365）：`version` 由调用方传进来。
 *
 * ## 为什么
 *
 * 曾经有个 `export const HOST_INFO = { name: "legion", version: __APP_VERSION__ }`
 * —— 那个 `__APP_VERSION__` 是 vite 构建期注入的全局宏，而它的源头
 * （`tauri.conf.json` 的 `version`）在 #285 单源化时已被删掉 ⇒ 宏恒为
 * `undefined` ⇒ 传给 View 的是空版本号，**不报错、不警告**。
 *
 * 现在版本号只走一条路：`ipc.call("getVersion")` → Rust 的
 * `env!("CARGO_PKG_VERSION")`（= 根 `Cargo.toml` 的 workspace 版本）。
 * 这条是 async 的，而本模块是**纯同步**的（见文件头「这里只放原语」），
 * ⇒ 不让它自己去 await，改成**入参**：谁建 bridge 谁先拿版本。
 */
type HostInfo = {
  name: string;
  version: string;
};

/** 带 UI 的工具（有 `_meta.ui.resourceUri` 的那些） */
export type UiTool = {
  name: string;
  title?: string;
  /** 入口工具的说明（tools/list 的 `description`，有就带）—— 给 `hostContext.toolInfo` 用 */
  description?: string;
  /**
   * 入口工具的 `inputSchema` **原文**（外部 server 说了算，形状未知）。
   *
   * `required` 从它取（见 `requiredOf`）；`hostContext.toolInfo.tool` 也带它
   * （见 `toolInfoOf`）—— 那里要的是**完整 Tool 定义**，不是只有 `required`。
   */
  inputSchema?: unknown;
  /** View 的 HTML 资源地址（`ui://...`） */
  resourceUri: string;
  /**
   * ⭐ 入口工具 `inputSchema.required` 里的字段名（没写 / 写坏了 ⇒ `[]`）。
   *
   * ## 宿主为什么需要它（#1627 A）
   *
   * 启动台点开 App 时宿主拿 `{}` 去调入口工具（`feedTool`）。Excalidraw 的
   * `create_view` 要求 `elements` 必填 ⇒ `{}` 必被 server 回 `-32602` ⇒ App
   * 永远拿不到数据 ⇒ 整片灰（真机现象：「点开 Excalidraw白板 → 灰屏」）。
   *
   * ⇒ `required` 非空（而 `{}` 一个必填都没给）时**别去撞 server** ——
   * 宿主自己画空态（`DockResident` → `ResidentState`）。
   *
   * ⚠️ 别指望「让 server 建个空板」绕过去：`create_view({elements:"[]"})` 是回成功，
   *    但 App 挂画布的条件里还有 `elements.length > 0` ⇒ 空板照样灰。
   */
  required: string[];
};

/**
 * 无种子时宿主该走哪条路（#1627 A）—— **纯函数**，sync() 与单测共用这一份判据。
 *
 * | 情况 | 走哪条 | 为什么 |
 * |---|---|---|
 * | 有种子（对话里真调过） | `seed` | 推那次真调用（`pushToolCall`，不调 server）|
 * | 没种子 + 入口工具要必填参数 | `empty` | 拿 `{}` 去撞只会换回 `-32602` ⇒ 宿主画空态 |
 * | 没种子 + `required` 为空 | `feed` | 老路：拿 `{}` 调一次（有些 App 的入口工具无必填）|
 */
export function feedPlan(hasSeed: boolean, required: readonly string[]): "seed" | "empty" | "feed" {
  if (hasSeed) return "seed";
  return required.length > 0 ? "empty" : "feed";
}

/**
 * 从工具的 `inputSchema` 里取 `required`（字段名数组）；没有 / 写坏了 ⇒ `[]`。
 *
 * ⚠️ `inputSchema` 在契约里是 `unknown`（外部 server 说了算）—— 按原样解析，
 *    别假设它一定是对象 / `required` 一定是数组。
 */
export function requiredOf(schema: unknown): string[] {
  if (!schema || typeof schema !== "object") return [];
  const r = (schema as { required?: unknown }).required;
  return Array.isArray(r) ? r.filter((x): x is string => typeof x === "string") : [];
}

/**
 * 入口工具 → `hostContext.toolInfo`（MCP Apps：*Metadata of the tool call that
 * instantiated this App*）—— **纯函数**，createBridge 与单测共用。
 *
 * ## 是什么
 *
 * `{ id?, tool: Tool }`。`tool` 是**完整的 MCP Tool 定义**（`name` / `description?` /
 * `inputSchema`）—— App 靠它知道「带出我这个 UI 的入口工具是哪个、要什么参数」。
 *
 * ## 我们给什么、不给什么
 *
 * - `tool`：入口工具（`_meta.ui.resourceUri` 指向本 UI 的那个 tool）的定义。
 * - `id`：**不给**。规范说它是 `tools/call` 的 JSON-RPC id —— legion 的 tool 调用
 *   发生在 Rust 侧，前端手里从来没有那个 id（种子路径的 args/result 里也没带）。
 *   不编一个假的。
 *
 * ## ⚠️ `inputSchema` 必须归一化成 `type: "object"`
 *
 * 它是外部 server 说了算的 `unknown`；SDK 的 Tool schema 要求 `inputSchema.type === "object"`
 * （实测：`{}` / `{type:"string"}` / `null` 全部解析失败）。不合格会让 App 端解析
 * `ui/initialize` 回包直接挂 —— 整条 App 起不来。所以：对象形状的原样保留字段、
 * `type` 强制成 `"object"`；根本不是对象的给空 schema。
 */
export function toolInfoOf(tool: UiTool): NonNullable<McpUiHostContext["toolInfo"]> {
  const raw = tool.inputSchema;
  const inputSchema: Record<string, unknown> =
    raw && typeof raw === "object" && !Array.isArray(raw)
      ? { ...(raw as Record<string, unknown>), type: "object" }
      : { type: "object", properties: {} };
  const def: Record<string, unknown> = { name: tool.name, inputSchema };
  if (typeof tool.description === "string" && tool.description !== "") {
    def.description = tool.description;
  }
  return { tool: def } as unknown as NonNullable<McpUiHostContext["toolInfo"]>;
}

/**
 * 到一个 MCP server 的**连接**（⭐ 2026-10-16 起：**前端不持 MCP client 了**）。
 *
 * ## 为什么变了
 *
 * 实测：**stdio 型 server 前端物理上连不上**（管道 fd 属于 spawn 它的进程，
 * webview 够不到）⇒ MCP client 搬到了 **Rust**。
 *
 * ⇒ 这个"连接"现在是个**句柄**：只记 `id`（Rust 注册表里的键）+
 *   前端关心的能力面。**前端不再认识 MCP 原语**。
 */
export type ServerConnection = {
  /** MCP server 的 id（Rust 侧注册表里的键）—— **不是 url 了** */
  id: string;
  /** 该 server 的全部工具名 */
  tools: string[];
  /**
   * 工具名 → `_meta.ui.visibility` 原文（server 没声明 ⇒ 没有这个键）。
   *
   * ⭐ #146 ②：View 的 `tools/call`（`bridge.oncalltool`）靠它判「这条工具是不是给 app 调的」。
   * 判据在 [`appCallable`]；数据是 Rust 的 `ToolDescriptor.visibility`（`tools/list` 的
   * `_meta.ui.visibility`，原样过线）。
   */
  toolVisibility: Record<string, readonly string[] | undefined>;
  /** 其中带 UI 的（= 可做工作台的那些） */
  uiTools: UiTool[];
};

/**
 * ⭐ #146 ②：**这条工具能不能被 App（View）调** —— 规范 `tools/call` 侧的判据。
 *
 * 规范原文（apps.mdx §Visibility，2026-01-26 稳定版）：
 *
 * ```text
 * - tools/list behavior: Host MUST NOT include tools in the agent's tool list when
 *   their visibility does not include "model"
 * - tools/call behavior: Host MUST reject `tools/call` requests from apps for tools
 *   that don't include "app" in visibility
 * ```
 *
 * ## 判据只有一条：`visibility` 里**含不含 `"app"`**
 *
 * | `visibility` | App 可调？ | 为什么 |
 * |---|---|---|
 * | 没声明（`undefined`） | ✅ | 规范默认 `["model","app"]` |
 * | `["app"]` | ✅ | 只给界面自己调（Excalidraw 的 `export_to_excalidraw` 等）|
 * | `["model","app"]` | ✅ | 两个面都能调 |
 * | `["model"]` | ❌ **拒绝** | 只给 agent —— App 知道名字也不能调 |
 * | `[]` | ❌ **拒绝** | 空数组不含 `"app"` |
 *
 * ⚠️ 跟 Rust 的 `is_agent_visible()` 对 `[]` 的取法**故意不同**：那边空数组放行
 *    （「静默少给 agent 一个工具」查不出原因）；这边空数组拒绝 —— 拒绝是对 App
 *    当场报错、看得见，而且 App 是不可信的那一方，宁严勿松。
 *
 * ⚠️ 它**不是权限系统**（规范明说 `visibility` 不是 authz）：它管「谁看得见、谁调得到」，
 *    不管「这个人有没有权」。
 */
export function appCallable(visibility: readonly string[] | undefined): boolean {
  if (visibility === undefined) return true;
  return visibility.includes("app");
}

/**
 * ⭐ #146 ①：**`ui/open-link` 的判据** —— View 请求宿主开一个链接，开不开。
 *
 * 规范允许 host 拒（`ui/open-link` 的错误返回写着 `Policy violation` / `Invalid URL`）：
 *   原文: *Host SHOULD open the URL in the user's default browser or a new tab.*
 * SDK 的 `McpUiOpenLinkResult` 形状是 `{ isError?: boolean }` —— 注释原话
 * *"True if the host failed to open the URL (e.g., due to security policy)"*。
 *
 * ## 判据（只有这一份，handler 与单测共用）
 *
 * - 必须是能 parse 的**绝对 URL**
 * - 协议**只认 `https:`** —— `javascript:` / `data:` / `file:` / `tauri:` 这些一律拒；
 *   `http:` 也拒（要开明文网页得先有那个决定）
 * - URL 里不能带 userinfo（`https://bank.com@evil.com` 那种诱导）
 *
 * 为什么是白名单不是黑名单：黑名单永远漏（`javascript:` 的各种变体、以后新协议），
 * 而 App 真正要开的就那几种（真 Excalidraw 的菜单：excalidraw.com / github.com / x.com /
 * discord.gg—— 全是 https）。
 */
export function openLinkDecision(raw: string): { ok: true } | { ok: false; reason: string } {
  let u: URL;
  try {
    u = new URL(raw);
  } catch {
    return { ok: false, reason: "不是合法 URL" };
  }
  if (u.protocol !== "https:") {
    return { ok: false, reason: `只允许 https:（收到 ${u.protocol}）` };
  }
  if (u.username || u.password) {
    return { ok: false, reason: "URL 里带用户名/密码（userinfo）" };
  }
  return { ok: true };
}

/**
 * 宿主往外发的事件 —— **一个出口，全部类型都走它**。
 *
 * 分两类：
 *   - `log`：过程日志（连上了 / 读了多少字节）—— 给人看，给运维看
 *   - 其余：**领域事件**（工作台说了话 / 报了状态）—— 给应用反应
 *
 * ⚠️ 领域事件的名字跟 D12 §6 的三条通道对齐，别混：
 *   `message` = `ui/message`（痕迹，进对话）
 *   `context` = `ui/update-model-context`（快照，**覆盖**，不进对话）
 *
 * `size` 是 G10 的：View 报自己内容的尺寸（`ui/notifications/size-changed`）——
 * 只进运行态（`contentSize`），**不是**领域事件（不往对话/总线捅）。
 */
export type HostEvent =
  | { type: "log"; text: string }
  | { type: "message"; role: string; text: string }
  | { type: "context"; text: string; seq: number }
  | { type: "open-link"; url: string }
  | { type: "size"; width?: number; height?: number };

export type HostEmit = (e: HostEvent) => void;

export type Log = (msg: string) => void;

/** 把「进度日志」接到统一出口上（这样各函数内部仍可写 log("…")） */
const logVia = (emit: HostEmit): Log => (text) => emit({ type: "log", text });

/**
 * View 日志（`notifications/message`）的接收上限 —— **#1677**。
 *
 * View 是**不可信 HTML**：`while (true) app.sendLog({...})` 会无限发，而声明了
 * `hostCapabilities.logging` 之后守规矩的 View 才会开始发 —— 接得住得靠这三条硬上限：
 *
 * - [`VIEW_LOG_MAX_CHARS`]：单条 `data` 序列化后最多留这么多字符（超出截断并注明原长）；
 * - [`VIEW_LOG_PER_WINDOW`] / [`VIEW_LOG_WINDOW_MS`]：限流窗口；超出的只计数，
 *   窗口翻篇时补一条「丢弃 N 条」—— 不逐条记，也不静默吐。
 */
export const VIEW_LOG_MAX_CHARS = 500;
export const VIEW_LOG_PER_WINDOW = 20;
export const VIEW_LOG_WINDOW_MS = 10_000;

/**
 * MCP 日志级别（8 档）→ 前端 logger 的级别（5 档，`logWrite` 只认这五个）。
 *
 * 规范 `LoggingLevel`：debug / info / notice / warning / error / critical / alert / emergency。
 * 映射口径：**越严重越靠上**（critical / alert / emergency 都算 error；warning → warn；
 * notice 与 info 同档；认不出的一律 info，不抛）。
 */
export function viewLogLevel(lvl: unknown): "error" | "warn" | "info" | "debug" {
  switch (typeof lvl === "string" ? lvl.trim().toLowerCase() : "") {
    case "emergency":
    case "alert":
    case "critical":
    case "error":
      return "error";
    case "warning":
      return "warn";
    case "debug":
      return "debug";
    default:
      return "info";
  }
}

/** 任意 data → 一行文本（字符串原样；对象 JSON；JSON 失败退 String）。 */
const oneLineText = (v: unknown): string => {
  if (typeof v === "string") return v;
  try {
    return JSON.stringify(v) ?? String(v);
  } catch {
    return String(v);
  }
};

/**
 * 从 content blocks 里**只取 text 块**拼成文本。
 *
 * ⚠️ content 是联合类型（还可能是 image / resource 块）——
 * 直接 `.map(c => c.text)` 是错的（类型不过，语义也不对：图片没有 text）。
 */
const textOf = (content: unknown): string =>
  (Array.isArray(content) ? content : [])
    .map((c) => {
      if (!c || typeof c !== "object") return "";
      const b = c as { type?: string; text?: string };
      return b.type === "text" ? (b.text ?? "") : "";
    })
    .join("");

/**
 * 把 `ui/update-model-context` 的 params 拼成快照文本（#1668 后续）。
 *
 * ⭐ 用户定的口径（2026-12-20）：**全是文字路径**。所有二进制都落盘、快照里
 *    只写一行路径 —— 不把 base64 灌进 prompt（图 / 音频平时用不上、还每轮重发），
 *    agent 想看自己 `legion_vision`、想听自己 `legion-asr`。
 *
 * | 块 / 字段 | 进快照的样子（纯文本） |
 * |---|---|
 * | `text` | 原样拼进文本 |
 * | `image` | 落盘 → `![工作台图片](/abs/path)` |
 * | `audio` | 落盘 → `工作台音频：/abs/path` |
 * | `resource`（带 `text`） | `工作台资源 <uri>：<text>` |
 * | `resource`（带 `blob`） | 落盘 → `工作台资源 <uri>：/abs/path` |
 * | `resource`（只有 `uri`） | `工作台资源：<uri>` |
 * | `resource_link` | `工作台资源链接：<uri>（<name>）` |
 * | `structuredContent` | `JSON.stringify` 后接在末尾 |
 * | 其它块（不认识的） | 忽略（不写） |
 *
 * ⚠️ 返回 `""` = 「这次上报里没有能进上下文的东西」—— 调用方**不许**拿空串
 *    去覆盖旧快照（2026-12-20 实测：`Update (Image)` 曾把用户刚填的一句清掉）。
 */
export async function contextTextOf(
  params: { content?: unknown; structuredContent?: unknown },
  saveBlob: (dataBase64: string, mimeType?: string) => Promise<string>,
  log: Log = () => {},
): Promise<string> {
  const blocks = Array.isArray(params.content) ? params.content : [];
  const pieces: string[] = [];

  /** 落盘一个 base64 附件；失败时许一句提示（仍进快照），不静默丢。 */
  const land = async (kind: string, data: string, mime?: string): Promise<string> => {
    try {
      return await saveBlob(data, mime);
    } catch (e) {
      log(`   ⚠️ 工作台报来的${kind}落盘失败：${String(e)}`);
      return "";
    }
  };

  for (const c of blocks) {
    if (!c || typeof c !== "object") continue;
    const b = c as {
      type?: string;
      text?: string;
      data?: string;
      mimeType?: string;
      uri?: string;
      name?: string;
      resource?: { uri?: string; mimeType?: string; text?: string; blob?: string };
    };
    switch (b.type) {
      case "text":
        pieces.push(b.text ?? "");
        break;
      case "image": {
        const data = b.data ?? "";
        if (!data) break;
        const path = await land("图片", data, b.mimeType);
        pieces.push(path ? `\n![工作台图片](${path})\n` : "\n（工作台报来一张图片，但落盘失败）\n");
        break;
      }
      case "audio": {
        const data = b.data ?? "";
        if (!data) break;
        const path = await land("音频", data, b.mimeType);
        pieces.push(path ? `\n工作台音频：${path}\n` : "\n（工作台报来一段音频，但落盘失败）\n");
        break;
      }
      case "resource": {
        const r = b.resource;
        if (!r || typeof r !== "object") break;
        const uri = r.uri ?? "";
        if (typeof r.text === "string") {
          pieces.push(uri ? `\n工作台资源 ${uri}：${r.text}\n` : `\n${r.text}\n`);
        } else if (r.blob) {
          const path = await land("资源", r.blob, r.mimeType);
          pieces.push(
            path
              ? `\n工作台资源 ${uri}：${path}\n`
              : `\n（工作台报来一份资源 ${uri}，但落盘失败）\n`,
          );
        } else if (uri) {
          pieces.push(`\n工作台资源：${uri}\n`);
        }
        break;
      }
      case "resource_link": {
        const uri = b.uri ?? "";
        if (!uri) break;
        pieces.push(b.name ? `\n工作台资源链接：${uri}（${b.name}）\n` : `\n工作台资源链接：${uri}\n`);
        break;
      }
      default:
        break; // 不认识的块 ⇒ 不写（但也不因此覆盖旧快照，见上面的空串约定）
    }
  }
  const structured = params.structuredContent;
  if (structured !== undefined && structured !== null) {
    pieces.push("\n" + JSON.stringify(structured));
  }
  return pieces.join("").trim();
}

/**
 * ① 连上 MCP server，并**发现带 UI 的工具**。
 *
 * 判据：工具元数据里有 `_meta.ui.resourceUri`（`getToolUiResourceUri` 兼容新旧两种写法）。
 * ⭐ 这正是一条工作台的生命周期起点：**平台域挂载 server → 发现 ui:// → 登记左栏图标**。
 */
export async function connectServer(
  id: string,
  emit: HostEmit = () => {},
): Promise<ServerConnection> {
  const log = logVia(emit);
  log("① 取 MCP server 的能力清单 …（**这一步在 Rust 侧**）");

  // ⚠️⚠️ **这里只读，不启动**（2026-11-02 修，煊定的判据）
  //
  // ## 原来的错
  //
  // 这里调的是 `startMcpServer` —— 即「打开一个工作台 tab」会**启动 server**。
  // 而 `start()` 每次都会重建 transport，对有状态的 server = **清库**。
  //
  // 现场：t1 开了表 → 切到 t2（工作台重挂）→ 再切回 t1 → t1 说「我的表没了」。
  //
  // ## 判据：**mount 只是热拔插 toolset，不碰 server 生命周期**
  //
  // | 是谁的事 | 归谁 |
  // |---|---|
  // | server 实例起来 / 停掉 / 重建 | **平台域** —— `McpManager` |
  // | 把某个 server 的 toolset 挂到某个 agent 上 | 装配（`AgentSpec.workbenches`）|
  // | 打开一个工作台 tab、读它的界面 | **视图** —— 就这里，**只读** |
  //
  // ⚠️ 「打开 tab」是**用户看一眼**，凭什么叫它启动一个进程 / 重置一份状态？
  //
  // ⚠️ 光靠 `start()` 幂等来兜是不够的 —— 那是**症状层**：
  // 将来任何一个新调用方都会重蹈覆辙。**结构上不让它有机会**才对。
  const servers = await ipc.call("listMcpServers", {});
  const found = servers.find((s) => s.id === id);

  if (!found) {
    throw new Error(
      `没有注册过 id=${id} 的 MCP server。\n\n` +
        `## 怎么办\n` +
        `去「设置 → MCP」看有哪些，或者检查工作台配置里的 serverId 拼错了没有。`,
    );
  }

  if (found.status !== "ready") {
    // ⚠️ 失败要给 hint（不是只说「没起来」）
    throw new Error(
      `MCP server「${found.name}」现在是 ${found.status}，用不了。\n\n` +
        (found.error ? `原因：${found.error}\n\n` : "") +
        `## 怎么办\n` +
        `去「设置 → MCP」把这个 server 启动起来 —— **工作台不负责启动它**\n` +
        `（打开一个 tab 不该改变服务端状态）。`,
    );
  }

  const view = found;

  // ⚠️ UI 地址由 **Rust 从工具的 `_meta` 解析好**（`tool.uiResource`）——
  //    前端不再自己调 `getToolUiResourceUri`（少一个要跟协议对齐的地方）。
  const uiTools: UiTool[] = view.tools
    .filter((t) => t.uiResource)
    .map((t) => ({
      name: t.name,
      resourceUri: t.uiResource as string,
      // ⭐ 入口工具的必填参数（#1627 A）：无种子时宿主靠它判断「能不能拿 {} 去代调」
      required: requiredOf(t.inputSchema),
      // ⭐ toolInfo（#1630）：App 靠 hostContext.toolInfo 知道自己是被哪个入口工具带出来的
      description: t.description,
      inputSchema: t.inputSchema,
    }));

  log(
    `   ✓ 连上（${view.status}），${view.tools.length} 个工具，其中带 UI 的 ${uiTools.length} 个：` +
      (uiTools.map((t) => t.name).join(", ") || "（无）"),
  );

  // ⭐ #146 ②：每条工具的 `_meta.ui.visibility` 原文 —— View 的 `tools/call` 要拿它判
  //    「这条工具是不是给 app 调的」（[`appCallable`]）。没声明的不写进去（= undefined）。
  const toolVisibility: Record<string, readonly string[] | undefined> = {};
  for (const t of view.tools) toolVisibility[t.name] = t.visibility;

  return { id, tools: view.tools.map((t) => t.name), toolVisibility, uiTools };
}

/** 读 UI 资源（`ui://` → 打包好的 HTML）—— 连同 `_meta.ui`（csp / permissions）。这才是 View 的正确来源。 */
export async function readUiResource(
  conn: ServerConnection,
  uri: string,
  emit: HostEmit = () => {},
): Promise<{ html: string; meta: McpUiResourceMeta | null }> {
  const log = logVia(emit);
  log(`② 读 UI 资源 ${uri} …（**这一步也在 Rust 侧**）`);
  // ⭐ 这就是「host 要交给 iframe 的那份 HTML」—— Rust 读好、经 IPC 递过来。
  //    `meta` 是 `contents[0]._meta.ui`（csp / permissions / prefersBorder）。
  const { html, meta } = await ipc.call("readMcpUiResource", { id: conn.id, uri });
  // ⚠️ 别用 `html.length` —— 那是 **UTF-16 码元数**，不是字节数。
  //
  // 实测（2026-11-02）：一个 HTML 文件 10987 字节，
  // 但 `html.length === 9228`（464 个中文 + 一堆符号，每个多占 2 字节）。
  // 当时日志写的是「9228 **字节**」⇒ 我照着去查「文件是不是被截断了」，
  // 白查一轮。
  //
  // ⇒ 判据：**数字是真的，但标签解释错了，比数字错更难查**。
  //   要么算真字节，要么把标签写对。这里选算真字节（能跟 `wc -c` 直接对账）。
  log(`   ✓ ${byteLength(html)} 字节（${html.length} 字符）`);
  return { html, meta: meta ?? null };
}

/**
 * 字符串的 **UTF-8 字节数**（不是 `.length`）。
 *
 * ⚠️ `.length` 是 UTF-16 码元数：中文 1 个、emoji 可能 2 个，
 * 跟「这个 HTML 有多大」对不上（差 16% 都很正常）。
 */
function byteLength(s: string): number {
  return new TextEncoder().encode(s).length;
}

/**
 * ⭐ 「面」—— 这个 App 此刻待在宿主的哪个地方。
 *
 * ## 为什么要有这个类型
 *
 * `displayMode` 不是 App 挑的，是**面的事实**：右栏 tab 里那个 App 从第一帧起
 * 就占满整个 tab（= `fullscreen`）。
 *
 * ⚠️ 2026-12-19 之前 `createBridge` 把 `displayMode: "inline"` 写死，跟 App 在哪个
 * 面无关 ⇒ Excalidraw 在右栏里也以 inline 自居（只画一条工具栏，画布不挂 ——
 * 它渲染画布的条件里就有 `displayMode === "fullscreen"`）。
 *
 * ## 只有 `dock` 一个面
 *
 * 聊天气泡里的 `inline` 面**还没建** ⇒ 类型里不预埋一个空壳值（煊 2026-12-19 拍：
 * 「inline 之后看情况，现在都按右侧栏 fullscreen 呈现」）。真要建时这里再加一项。
 *
 * ## pip（画中画）不声明
 *
 * 规范三档是 `inline | fullscreen | pip`。legion 没有画中画窗 ⇒ 不进
 * `availableDisplayModes`（**不声明 = 不支持**）。Excalidraw 也不请求 pip。
 */
export type HostSurface = "dock";

/**
 * 每个面对外宣告的显示模式 —— **唯一的事实源**（hostContext 与请求处理都读它）。
 *
 * | 面 | displayMode | availableDisplayModes |
 * |---|---|---|
 * | `dock`（右栏 tab） | `fullscreen` | `["fullscreen"]` |
 *
 * ⚠️ 别在别处再写一份 displayMode 字面量 —— 两处判据就会互相兜住（同 `mount.kind`）。
 */
export const DISPLAY_OF: Record<
  HostSurface,
  { displayMode: McpUiDisplayMode; availableDisplayModes: McpUiDisplayMode[] }
> = {
  dock: { displayMode: "fullscreen", availableDisplayModes: ["fullscreen"] },
};

/**
 * ⭐ G10：`hostContext.containerDimensions` —— **dock 面报「固定尺寸」**（量到的真实宽高）。
 *
 * 规范把尺寸分三档（apps.mdx §Container Dimensions）：
 *
 * | 档 | 字段 | 谁说了算 |
 * |---|---|---|
 * | 固定 | `width` / `height` | 宿主控尺寸，View 填满 |
 * | 灵活 | `maxWidth` / `maxHeight` | View 自己长到上限 |
 * | 无界 | 都不给 | View 自己长，无上限 |
 *
 * 以前写死 `{ maxHeight: 6000 }`（**灵活**）—— 那是 inline 时代的口径。
 * 现在 dock 面是 fullscreen（`DISPLAY_OF`），iframe `flex:1` 填满右栏 ⇒ **宿主控尺寸**
 * ⇒ 该报固定尺寸。真 Excalidraw 读 `containerDimensions.height`（450KB bundle 里
 * `I.containerDimensions.height && m(...)`，fullscreen 时拿它设 `documentElement.style.height`）
 * ——给它 `maxHeight` 等于没给（它只认 `.height`）。
 *
 * ⚠️ 量不到（还没布局 / jsdom 里是 0×0）⇒ 退回老口径 `{ maxHeight: 6000 }`：
 *    报一个 `0×0` 的固定尺寸会把 App 压成 0。这是兜底，不是正常路。
 */
export function containerDimensionsOf(
  size?: { width?: number; height?: number },
): NonNullable<McpUiHostContext["containerDimensions"]> {
  const w = size?.width ?? 0;
  const h = size?.height ?? 0;
  if (w > 0 && h > 0) return { width: w, height: h };
  return { maxHeight: 6000 };
}

/**
 * ⭐ G10：`_meta.ui.prefersBorder` → 宿主画不画那圈边框。
 *
 * 规范原话：`true` 要可见边框 + 背景 / `false` 不要 / **省略 = 宿主自己定**。
 * 我们省略时的决定：**不画** —— dock 面是全屏让给 App（2026-12-19 起连头
 * 部条都删了），App 就是这一栏的主角，不加「嵌在卡片里」的那种 chrome。
 * 背景本来就是 `--pane`（iframe / 宿主同一块底）。
 */
export function wantFrameBorder(prefersBorder?: boolean | null): boolean {
  return prefersBorder === true;
}

/**
 * ⭐ 握手之后**定时重发**的时机（毫秒）—— #1627 C 的兜底。
 *
 * ## 为什么必须重发（真根因，读代码得出）
 *
 * 规范里**没有**「App 的 handler 已注册」这个信号。真 Excalidraw 的 bundle 在
 * `useApp()` 的 `connect()` resolve **之后**才挂 `<M app={app}>`，而
 * `ontoolinput` / `ontoolresult` / `onhostcontextchanged` 是在那之后的 `useEffect`
 * 里赋值的 —— 那时 `ui/notifications/initialized` 已经发出去了。
 * ext-apps 的 App 类把 toolinput / toolresult 列为 `ONE_SHOT_EVENTS`（**不缓存**）
 * ⇒ 宿主在 initialized 当场推的那一条直接丢（有种子也灰屏，`#1627` C）。
 *
 * ⇒ 按这几个时刻再推一遍。时间点是经验值：足够覆盖 React 首次 effect（＋首次
 * IPC 往返），又不至于刷屏。
 */
export const RESEND_DELAYS_MS = [150, 500, 1500] as const;

/**
 * 按 `delays` 定时重跑 `fn`；返回**取消函数**。
 *
 * ⚠️ `onError` 必填 —— 调用方自己决定推到哪儿（日志 / emit），不许静默吞。
 * ⚠️ 调用方 dispose 时调返回的取消函数：定时器不该打在已经卸掉的 bridge 上。
 */
export function resendLater(
  fn: () => void | Promise<void>,
  opts: { onError: (e: unknown) => void; delays?: readonly number[] },
): () => void {
  const timers = (opts.delays ?? RESEND_DELAYS_MS).map((ms) =>
    setTimeout(() => {
      try {
        const r = fn();
        if (r && typeof (r as Promise<void>).catch === "function") {
          void (r as Promise<void>).catch(opts.onError);
        }
      } catch (e) {
        opts.onError(e);
      }
    }, ms),
  );
  return () => {
    for (const id of timers) clearTimeout(id);
  };
}

/**
 * ⭐ G10：右栏尺寸变了（拖宽 / 窗口缩放）⇒ 把新的 `containerDimensions` 推给 View。
 *
 * ## 为什么用 `sendHostContextChange`（局部通知），不用 `setHostContext`
 *
 * 读 `app-bridge.js`：`setHostContext(ctx)` 会把内部 `_hostContext` **整个换成传进来的那份**
 * （`this._hostContext = G`）—— 只带 `containerDimensions` 会把 displayMode / toolInfo /
 * styles 全冲掉。而 `sendHostContextChange` 就是一条**局部**通知（规范：View SHOULD merge），
 * 正是这里要的。
 *
 * ⚠️ 尺寸没变时不推：拖拽 / 缩放会连发几十次 ResizeObserver 回调。
 * 返回**取消函数**（`ResizeObserver.disconnect`）—— 调用方 dispose 时调。
 * 没有 `ResizeObserver`（单测 / 老引擎）⇒ 空取消函数，不装。
 */
export function watchContainerSize(
  bridge: AppBridge,
  el: Element,
  emit: HostEmit = () => {},
): () => void {
  if (typeof ResizeObserver === "undefined") return () => {};
  let last = "";
  const ro = new ResizeObserver(() => {
    const dims = containerDimensionsOf({ width: el.clientWidth, height: el.clientHeight });
    const key = JSON.stringify(dims);
    if (key === last) return;
    last = key;
    void Promise.resolve(bridge.sendHostContextChange({ containerDimensions: dims })).catch(
      (e: unknown) =>
        emit({
          type: "log",
          text: `   ✗ 推 containerDimensions 失败：${e instanceof Error ? e.message : String(e)}`,
        }),
    );
  });
  ro.observe(el);
  return () => ro.disconnect();
}

/**
 * ③ 建 bridge 并**注册好全部 handler**（必须在 `connect()` 之前）。
 *
 * 官方注释原话：*"The view can start sending requests immediately after the
 * initialization handshake, so any handlers registered after connect() might
 * miss early requests."*
 *
 * ⭐ D12 §6 三条通道在这里各有一处落点（实测确认，见下）：
 *
 *   | 通道                       | 落点                          | 不接会怎样 |
 *   |----------------------------|-------------------------------|-----------|
 *   | ① `ui/message`             | `bridge.onmessage`            | 消息丢掉   |
 *   | ② `ui/update-model-context`| `bridge.onupdatemodelcontext` | **View 调用报错** |
 *   | ③ `tools/call`             | `bridge.oncalltool`           | 默认转发，开箱即通 |
 *   | ④ `notifications/message`  | `bridge.onloggingmessage`     | 日志丢掉（#1677）|
 *
 * ⚠️ `version` **必须由调用方传**（#365）—— 本模块不自己去 IPC。
 * 传进来的应该是 `ipc.call("getVersion")` 的结果，不是任何写死的字符串。
 */
export function createBridge(
  conn: ServerConnection,
  emit: HostEmit = () => {},
  version: string,
  surface: HostSurface,
  styles: McpUiStyles = readHostStyles(),
  signal?: AbortSignal,
  /**
   * 入口工具（`_meta.ui.resourceUri` 指向这个 UI 的那个 tool）—— 有就写进
   * `hostContext.toolInfo`（#1630）。不传 ⇒ 不写该字段（老行为）。
   */
  entry?: UiTool,
  /**
   * ⭐ G10：右栏量到的真实容器尺寸（iframe 的 `clientWidth/clientHeight`）。
   * 决定 `hostContext.containerDimensions` 报固定还是灵活（见 [`containerDimensionsOf`]）。
   * 不传 / 0×0 ⇒ 退回老口径 `{ maxHeight: 6000 }`。
   */
  container?: { width?: number; height?: number },
) {
  const log = logVia(emit);
  const hostInfo: HostInfo = { name: "legion", version };
  const display = DISPLAY_OF[surface];
  /** `hostContext.toolInfo`（#1630）：App 靠它知道自己是被哪个入口工具带出来的 */
  const toolInfo = entry ? toolInfoOf(entry) : undefined;
  const bridge = new AppBridge(
    // ⭐ **传 `null`**（2026-10-16 起）—— MCP client 在 Rust，前端没有它。
    //
    // 官方文档原话：*When `null`, you must register handlers manually using
    // the `oncalltool`, `onlistresources`, etc. setters.*
    // ⇒ 所以下面那些 handler **不是可选的**：不设，View 一调就报
    //   `No oncalltool handler set`。
    null,
    hostInfo,
    {
      openLinks: {},
      serverTools: {},
      serverResources: {},
      // ⭐ #1668：声明接受 ui/update-model-context。消费者已接好
      // （workbench/context → 后端快照 → 感知层进下一轮 prompt）——
      // 顺序不能倒，否则是假承诺：View 会以为上报被消费，实际石沉大海。
      // 形状按规范 SupportedContentBlockModalities；不写 = 先看能力的 View 一个请求都不发。
      //
      // ⭐ #1668 后续：**全部六种 modality 都声明**（规范 SupportedContentBlockModalities
      // 的 text / image / audio / resource / resourceLink / structuredContent）。
      // 消费方式统一是「落盘 → 快照里只写文字路径」（`contextTextOf`）：不把 base64
      // 灌进 prompt。声明了的就得真被消费 —— 别只声明一半。
      updateModelContext: {
        text: {},
        structuredContent: {},
        image: {},
        audio: {},
        resource: {},
        resourceLink: {},
      },
      // ⭐ #1677：`logging` —— Host 接收 `notifications/message`（`app.sendLog`）。
      // 消费者：`bridge.onloggingmessage`（拆 level/logger/data → 面板 + 宿主日志 + 限流）。
      // 不写这个键，守规矩的 View（先查 `getHostCapabilities()?.logging`）一条日志也不发。
      logging: {},
      // ⭐ #1677：`message` —— Host 接收 `ui/message`（`app.sendMessage`）。
      // ⚠️ **只声明 `text`** —— `bridge.onmessage` 的 `textOf` 只取 text 块，
      //    声明 image/audio/... 就是假承诺（View 发了会被丢成空串）。
      //    与上面 updateModelContext 的六 modality 有意不同，别照抄。
      message: { text: {} },
    },
    {
      hostContext: {
        // ⭐ #1630：入口工具的完整定义（name / description? / inputSchema）—— 没有就不写这个键
        ...(toolInfo ? { toolInfo } : {}),
        theme: "dark",
        platform: "desktop", // ✅ 我们是 desktop host（走"直接渲染"，不需 sandbox-proxy）
        // ⭐ 「面」说了算（见 `DISPLAY_OF`）：dock 面 = fullscreen —— 不再是写死的 inline
        displayMode: display.displayMode,
        availableDisplayModes: display.availableDisplayModes,
        containerDimensions: containerDimensionsOf(container),
        // ⭐ 色板注入（标准通道）—— 工作台跑在**跨源 iframe** 里，它的 JS
        //    够不到宿主 DOM ⇒ 读不到 `:root` ⇒ **只能由宿主推给它**。
        //    值来自 app.css（单一事实源），名字映射见 `lib/theme/host-styles.ts`。
        // ⚠️ 这里是"建的时候读一次"，A 阶段够用。切主题（浅色）要动态推 ——
        //    走 `bridge.setHostContext(...)`（它内部 diff，只推变化的字段）。
        styles: { variables: styles },
      },
    },
  );

  // ---- ① ui/message：工作台"代用户说话"→ 落进对话（痕迹）----
  // `role: "user"` ⇒ 人看得见 ⇒ 可审计 ⇒ 天然的 consent（D12 §6）
  bridge.onmessage = async (params) => {
    emit({
      type: "message",
      role: params.role ?? "user",
      text: textOf(params.content),
    });
    return {};
  };

  // ---- ② ui/update-model-context：工作台"报状态"→ 覆盖式快照（不进对话）----
  // ⚠️ 实测：**不注册它，View 侧调用会失败**（`ProtocolError: Method not found`），
  //    所以它是"必须显式接上"的一条 —— 不是可选优化。
  // ⚠️ 语义是**覆盖**（标准原文 "overwrites the previous"），不是队列。
  //    这里是"只记最后一次 + 计数"，真要喂给模型时取 `text`，别把历史当上下文。
  let ctxSeq = 0;
  bridge.onupdatemodelcontext = async (params) => {
    // ⭐ #1668 后续：图 → 落盘、写路径（`contextTextOf` 统一拼文本）。
    // 旧实现只挑 text 块 ⇒ 只带图的 `Update (Image)` 拿到空串，
    // 空串带着更大的 seq 把用户刚填的快照**静默清掉**（2026-12-20 真机踩到）。
    const text = await contextTextOf(
      params,
      (dataBase64, mimeType) =>
        ipc.call("saveWorkbenchBlob", { dataBase64, ...(mimeType ? { mimeType } : {}) }),
      log,
    );
    // ⚠️ 读不出内容（只有不认识的块 / 落盘全失败到空）⇒ **不覆盖旧快照**。
    //    我们读不懂这条上报，就拿空串去抹掉已有的上下文，比不生效更坏。
    if (!text) {
      log("   ⚠️ ui/update-model-context 里没有能进上下文的内容 —— 保留旧快照，不覆盖");
      return {};
    }
    emit({ type: "context", text, seq: ++ctxSeq });
    return {};
  };

  // ---- ③ tools/call：⭐ **显式接管**（因为 client 传了 null）----
  //
  // 转发链：View → postMessage → 这里 → **IPC** → Rust(MCP client) → server
  //
  // ⚠️ 这是 `client=null` 之后**必须**设的 handler（官方文档明说）。
  //    原来靠 SDK 默认实现（自动转发给本地 client），现在本地没 client 了。
  bridge.oncalltool = async (params) => {
    // ⭐ #146 ②：规范 MUST —— App 来的 `tools/call`，`visibility` 不含 `"app"` 就拒。
    //    判据只有一条（[`appCallable`]）；没声明的工具不在这里被挡，交给 server 自己答。
    const vis = conn.toolVisibility[params.name];
    if (!appCallable(vis)) {
      const msg =
        `宿主拒绝：工具「${params.name}」的 visibility 不含 "app"` +
        `（声明为 ${JSON.stringify(vis)}）—— 它只给 agent 调，界面不能调。`;
      log(`   ✗ ${msg}`);
      throw new Error(msg);
    }
    log(`   ← View 调工具：${params.name}`);
    const result = await ipc.call("callMcpTool", {
      id: conn.id,
      tool: params.name,
      args: (params.arguments ?? {}) as Record<string, unknown>,
    });
    // ⚠️ `result` 是**完整 CallToolResult**（Rust 侧原样透传，没拼成文本）——
    //    所以直接还给 View，不做加工。
    return result as never;
  };

  bridge.onopenlink = async ({ url }) => {
    // ⭐ #146 ①：View 传什么就开什么 ⇒ 任何工作台都能把用户的浏览器引到任处。
    //    判据在 [`openLinkDecision`]；拒的时候回 SDK 的 `{ isError: true }`
    //    （McpUiOpenLinkResult）。
    //
    // ⚠️ 放行时用 `openWithDefault` 交给系统浏览器（#1721），不用 `window.open`：
    //    Tauri WebView 里 `_blank` 不转给系统浏览器，点了没反应（真包两平台复现，
    //    见 ServerDetail.svelte 的同一条注释）。`window.open` 无论成没成都 return {}，
    //    会静默失败 —— App 侧只看到 `open-link-result: {}` 却什么都没打开。
    const d = openLinkDecision(url);
    if (!d.ok) {
      const brief = url.length > 120 ? `${url.slice(0, 120)}…` : url;
      log(`   ✗ 拒绝打开链接（${d.reason}）：${brief}`);
      return { isError: true };
    }
    emit({ type: "open-link", url });
    await ipc.call("openWithDefault", { path: url });
    return {};
  };

  // ---- 显示模式（`ui/request-display-mode`）：⭐ 「面」说了算，不由 App 选 ----
  //
  // ⚠️ AppBridge 的**默认**处理器回的是「当前 hostContext.displayMode」
  //    （SDK 文档原话：*By default, AppBridge returns the current displayMode
  //    from host context (or "inline")*）—— 所以以前 dock 里写死 inline 时，
  //    Excalidraw 点 Edit（`requestDisplayMode({mode:"fullscreen"})`）拿到的是
  //    `{mode:"inline"}` ⇒ 它按返回值把状态写回 inline ⇒ 界面上什么都不动。
  //
  // 现在：dock 面永远给 fullscreen —— App 请求 inline / pip 也回 fullscreen
  // （返回的是「实际生效的模式」，规范明确允许跟请求的不同）。
  bridge.onrequestdisplaymode = async ({ mode }) => {
    if (mode !== display.displayMode) {
      log(`   ← View 请求显示模式 ${mode}（${surface} 面只给 ${display.displayMode}）`);
    }
    return { mode: display.displayMode };
  };

  // ⚠️ 握手完成后**再推一次** displayMode（`ui/notifications/host-context-changed`）。
  //
  // 规范里初始值随 `ui/initialize` 的 `hostContext.displayMode` 回去 —— 读初始值的
  // App 已经够用。但真 Excalidraw（2026-12-19 读它 432238 字符的 bundle）把
  // displayMode 状态**硬编码初始成 "inline"**，不读 `getHostContext().displayMode`，
  // 只在 `onhostcontextchanged` 里更新 ⇒ 初始值它永远看不见，得有一条通知把它叫醒。
  //
  // 用 addEventListener("initialized")（多监听器）：attachView 还挂着
  // `bridge.oninitialized` 那个单处理器，用 setter 会把先前那个顶掉（SDK 会 warn）。
  //
  // ⚠️ 现在不只推一次，而是**定时重发**（#1627 C）：Excalidraw 的
  //    `onhostcontextchanged` 也是 `connect()` 之后才注册的 ⇒ initialized 当场
  //    那一条会丢（SDK 的 ONE_SHOT_EVENTS 不缓存）。见 `RESEND_DELAYS_MS`。
  bridge.addEventListener("initialized", () => {
    // ⭐ #1630：`toolInfo` 也带上 —— 初始 hostContext 里已经有一份（getHostContext()
    //    读得到），但像 Excalidraw 那类 App 的 `onhostcontextchanged` 注册晚于
    //    initialized（见上），只靠初始回包它看不见。
    const payload = toolInfo
      ? { displayMode: display.displayMode, toolInfo }
      : { displayMode: display.displayMode };
    const pushDisplayMode = () => {
      if (signal?.aborted) return;
      void Promise.resolve(bridge.sendHostContextChange(payload)).catch((e: unknown) =>
        log(`   ✗ 推 displayMode 失败：${e instanceof Error ? e.message : String(e)}`),
      );
    };
    pushDisplayMode();
    const stop = resendLater(pushDisplayMode, {
      onError: (e) =>
        log(`   ✗ 重发 displayMode 失败：${e instanceof Error ? e.message : String(e)}`),
    });
    signal?.addEventListener("abort", stop, { once: true });
  });

  // ---- ⭐ G10：`ui/notifications/size-changed`（View → Host）----
  //
  // View 报自己渲染内容的尺寸（SDK 的 ResizeObserver 自动发，已 debounce）。
  //
  // ⚠️ **收到了，但不按它改 iframe 大小**：规范那条 MUST（「flexible 尺寸时宿主必须听
  //    size-changed 改 iframe」）只对灵活/无界尺寸成立；dock 面报的是**固定**
  //    `{width, height}`（全屏，宿主控尺寸，见 `containerDimensionsOf`）。
  //    若是按 View 报的宽高改 iframe，Excalidraw（报自己 body 的尺寸）会把右栏拉来拉去。
  //
  // 但照样收下来、emit 出去（runtimes 记进 `contentSize`）：
  //    ① 证明这条约没接丢；② 调试时能看到「View 觉得它自己多大」。
  // 用 addEventListener（多监听器）而不是 `onsizechange=`（单抢占，已 deprecated）。
  bridge.addEventListener("sizechange", (params) => {
    emit({ type: "size", width: params.width, height: params.height });
  });

  // ---- ⭐ #1677：`notifications/message`（View → Host，`app.sendLog`）----
  //
  // 单向通知、**无回执**；规范：不进对话、不进模型上下文，只给人和运维看（D12 §6）。
  // `hostCapabilities.logging` 上面声明了 ⇒ 守规矩的 View 会真的发 —— 两个落点都要有：
  //   ① 面板：`emit log` → runtimes 的 `logs`（调试时看得见）；
  //   ② 宿主日志：`$lib/logger` → `logWrite` IPC → `~/.legion/logs` 的 jsonl
  //      （release 下 LogWriter 只落 Warn 及以下：View 的 warning/error 落盘，info 只在 dev 落盘）。
  //
  // 拆开 level / logger / data（以前整包 JSON.stringify 截 80 字符，level 被淹、长 data 被截）。
  // ⚠️ 长度上限 + 限流：View 是不可信 HTML，`while(true) sendLog()` 不能把日志刷爆。
  let vlWindowAt = 0;
  let vlInWindow = 0;
  let vlDropped = 0;
  const flushDroppedViewLogs = () => {
    if (vlDropped === 0) return;
    const n = vlDropped;
    vlDropped = 0;
    log(`   ← View 日志：限流丢弃了上个窗口的 ${n} 条（上限 ${VIEW_LOG_PER_WINDOW} 条/${VIEW_LOG_WINDOW_MS / 1000}s）`);
  };
  bridge.onloggingmessage = (params) => {
    const now = Date.now();
    if (now - vlWindowAt >= VIEW_LOG_WINDOW_MS) {
      flushDroppedViewLogs();
      vlWindowAt = now;
      vlInWindow = 0;
    }
    if (vlInWindow >= VIEW_LOG_PER_WINDOW) {
      vlDropped++;
      return;
    }
    vlInWindow++;
    // 三个字段都来自不可信 View：类型不对就退默认值，长度也截（`level` / `logger` 也截）
    const level = (typeof params?.level === "string" ? params.level : "info").slice(0, 32);
    const who = (typeof params?.logger === "string" ? params.logger : "").slice(0, 64);
    const raw = oneLineText(params?.data);
    const cut = raw.length > VIEW_LOG_MAX_CHARS;
    const body = cut ? `${raw.slice(0, VIEW_LOG_MAX_CHARS)}…（截断，原 ${raw.length} 字符）` : raw;
    const tag = `[${level}]${who ? ` ${who}` : ""}`;
    log(`   ← View 日志 ${tag}: ${body}`);
    writeHostLog(viewLogLevel(level), `View 日志 ${tag}`, {
      viewLevel: level,
      viewLogger: who,
      data: body,
      truncated: cut,
    });
  };
  return bridge;
}

/**
 * ④ 把 bridge 接到 iframe 上，并**等 View 完成握手**。
 *
 * ⚠️ 顺序很重要：**先 connect，后导航**。
 *   如果先让 iframe 加载完，View 会立刻发 `ui/initialize`——
 *   此时若宿主还没监听，那条消息就丢了（实测表现为 View 报 `Method not found`）。
 */
/**
 * View 的来源 —— **两种**：
 *
 * | kind | 什么时候用 |
 * |---|---|
 * | `url`  | 夹具期 / 现成 URL（**简化路径**） |
 * | `html` | 从 `ui://` 读到的 HTML —— ⭐ **真实世界走这条** |
 *
 * ⚠️ `html` 模式下**不能**用普通导航：HTML 是字符串，得先变成浏览器能加载的东西。
 * 这里用 `srcdoc`。**隔离问题见 TODO**（标准里 View 应该走独立源）。
 */
export type ViewSource =
  | { kind: "url"; url: string }
  | {
      kind: "html";
      html: string;
      /** `_meta.ui.csp` —— 由 [`withCspMeta`] 注入成 `<meta http-equiv>`（没给 ⇒ 默认拒外网） */
      csp?: McpUiResourceCsp | null;
      /** `_meta.ui.permissions`（布尔形态，见 contract.ts）—— 翻成 iframe 的 `allow` 属性 */
      permissions?: McpUiResourcePermissions | null;
    };

/**
 * 算出**沙箱容器的地址** —— 跟宿主**不同源**的那一个。
 *
 * ## 为什么需要
 *
 * 标准要求 Host 与 Sandbox 必须不同源（见 `public/sandbox.html` 顶部注释）。
 *
 * ## 独立源从哪来（dev，零配置）
 *
 * 拿**另一个回环别名**当沙箱源即可 —— 不用起第二个服务：
 *
 *     http://localhost:1420   ≠   http://127.0.0.1:1420      ← 两个不同的 origin
 *
 * ## ⚠️⚠️ 这里踩过一个坑，别再踩回去（2026-11-02 实测）
 *
 * 上一版用的是 `localhost ↔ [::1]`。**那是错的** —— 因为
 * **vite dev 只监听 IPv4**：
 *
 * ```text
 * $ lsof -nP -iTCP:1420 -sTCP:LISTEN
 * TCP 127.0.0.1:1420 (LISTEN)          ← 只有 IPv4，没有 [::1]
 *
 * $ curl http://127.0.0.1:1420/sandbox.html   → 200
 * $ curl http://[::1]:1420/sandbox.html       → 000（连不上）
 * ```
 *
 * 后果：沙箱 iframe 加载失败，界面显示「工作台挂载失败 —— 沙箱容器 5s 内没有报 ready」。
 *
 * ⚠️ **那个报错在骗人**：它读起来像「沙箱容器内部没握手」，
 * 实际是**入口压根没通**。入口不通和内部故障的症状一模一样。
 *
 * ⇒ 判据：**先证明入口是通的，再谈内部逻辑**（`lsof` + `curl` 两行的事）。
 * 这也是 skill `mcp-app-dev` §3 坑① 记的同一条，我这次又踩了。
 *
 * ## 为什么用 `127.0.0.1 ↔ localhost` 这对
 *
 * 两者**都解析到 IPv4**（浏览器和 vite 都是），所以都能连通；
 * 而 host 字符串不同 ⇒ **仍是两个 origin** ✓ 满足「Host 与 Sandbox 必须不同源」。
 *
 * ⚠️ **只在 dev（http/https）成立**。生产（tauri）没有第二个别名 ⇒ 返回 `null`
 * （调用方降级到 [`FALLBACK_IFRAME_SANDBOX`]）。
 *
 * ## ⚠️ 为什么必须判 protocol（2026-12-19，#146 / G8）
 *
 * macOS 生产的 webview 是 `tauri://localhost` —— `location.hostname` **也叫
 * `"localhost"`**。不判 protocol 的话这里会算出 `tauri://127.0.0.1/sandbox.html`：
 * 它既不是「第二个源」，也不是能打开的地址（`sandbox.html` 的 referrer 白名单只认
 * http(s)）⇒ macOS 生产会走进「路径 A」，在 5s 后报一句骗人的
 * 「沙箱容器 5s 内没有报 ready」。
 *
 * ⇒ 协议不是 http/https 一律 `null`（走降级路径：不透明源隔离）。
 */
export function sandboxProxyUrl(
  loc: Pick<Location, "protocol" | "hostname" | "port"> = location,
): string | null {
  if (loc.protocol !== "http:" && loc.protocol !== "https:") return null;
  const alt = loopbackAlias(loc.hostname);
  if (!alt) return null;
  return `${loc.protocol}//${alt}${loc.port ? `:${loc.port}` : ""}/sandbox.html`;
}

/**
 * 降级路径（拿不到第二源：生产 tauri）时 iframe 的 `sandbox` —— **故意不带
 * `allow-same-origin`**。
 *
 * 没有 `allow-same-origin` ⇒ 文档的源是**不透明源**（opaque origin）⇒ 跟宿主不同源
 * ⇒ 碰不到宿主 DOM / 不带宿主的 cookie / localStorage。跟 `DOC_IFRAME_SANDBOX`
 * （HTML 报告，`lib/document/html.ts`）同一条隔离手法。
 *
 * ⚠️ 别加回 `allow-same-origin`：srcdoc 会继承宿主源（生产是 `tauri://localhost`）
 * ⇒ 等于跟宿主同源 ⇒ 隔离不成立。原来那行就是这么写的（G8）。
 */
export const FALLBACK_IFRAME_SANDBOX = "allow-scripts allow-forms";

/**
 * 给一个回环主机名，返回**另一个**回环别名（同服务、不同 origin）。
 *
 * ## ⚠️ 这条是纯函数，就是为了能被单测钉住
 *
 * 踩过的坑（2026-11-02，见 `sandboxProxyUrl` 的注释）：
 * 上一版返回 `[::1]`，而 **vite dev 只监听 IPv4** ⇒ 沙箱 iframe 连不上
 * ⇒ 界面报「沙箱容器 5s 内没有报 ready」（那个报错在骗人，实际是入口没通）。
 *
 * ⇒ `host.test.ts` 里有一条断言专门守着「**绝不返回 IPv6 字面量**」。
 * 判据：**能靠测试守住的，不靠注释提醒**（注释没人读，测试会红）。
 *
 * ## 为什么只认这两个
 *
 * 其它主机名（生产 `tauri://localhost`、局域网 IP）**没有第二个别名可用**
 * ⇒ 返回 `null`，调用方降级。别在这里硬编一个「像样的」地址糊弄过去。
 */
export function loopbackAlias(hostname: string): string | null {
  // ⚠️ 别改成 "[::1]" / "::1" —— vite 不听 IPv6（实测：curl 返回 000）
  if (hostname === "localhost") return "127.0.0.1";
  if (hostname === "127.0.0.1") return "localhost";
  return null;
}

/** 等沙箱容器报「我准备好了」（它加载完就发，走 window message 不经 bridge） */
function waitSandboxReady(iframe: HTMLIFrameElement, timeoutMs = 5000): Promise<void> {
  return new Promise((resolve, reject) => {
    const t = setTimeout(() => {
      window.removeEventListener("message", onMsg);
      reject(new Error("沙箱容器 5s 内没有报 ready"));
    }, timeoutMs);
    const onMsg = (e: MessageEvent) => {
      if (e.source !== iframe.contentWindow) return;
      if (e.data?.method !== "ui/notifications/sandbox-proxy-ready") return;
      clearTimeout(t);
      window.removeEventListener("message", onMsg);
      resolve();
    };
    window.addEventListener("message", onMsg);
  });
}

export async function attachView(
  bridge: AppBridge,
  iframe: HTMLIFrameElement,
  view: ViewSource,
  emit: HostEmit = () => {},
): Promise<void> {
  const log = logVia(emit);
  const win = iframe.contentWindow;
  if (!win) throw new Error("iframe.contentWindow 不可用");

  // ⚠️⚠️ **`initialized` 必须有超时**（2026-11-02 补）。
  //
  // 之前是裸 `await`，而它**永远不会 reject**。握手没完成时会怎样：
  // 日志停在「④ 把 HTML 交给沙箱…」，**没有任何错误**，界面就那样挂着。
  //
  // 实测撞到的场景：快通道（mock）下内层是静态说明页，它不接 AppBridge
  // ⇒ `ui/notifications/initialized` 永远不来 ⇒ 永久挂起。
  //
  // ⚠️ 「卡住且不报错」比「报错」糟糕得多 —— 用户不知道该去查什么。
  //    （skill `mcp-app-dev` §3 坑② 记的就是这个症状，但当时只记了原因，
  //     没记「如果不接就会这样无声无息地挂着」。）
  const INIT_TIMEOUT_MS = 10_000;
  const initialized = new Promise<void>((resolve, reject) => {
    const prev = bridge.oninitialized;
    const timer = setTimeout(() => {
      reject(
        new Error(
          `View 在 ${INIT_TIMEOUT_MS / 1000}s 内没有报 "initialized"。\n\n` +
            `## 最可能的原因\n` +
            `界面 HTML **没有接 AppBridge** —— 它必须执行 \`await app.connect()\`，\n` +
            `否则正常握手的 4 条消息里缺最后一条：\n\n` +
            `    ui/notifications/sandbox-proxy-ready\n` +
            `    ui/initialize\n` +
            `    ui/notifications/initialized      ← 缺的就是这条\n` +
            `    ui/notifications/size-changed\n\n` +
            `## 排查\n` +
            `在 View 里挂一个消息探针，看 \`postMessage\` 逐条录下来：\n\n` +
            `    window.addEventListener('message', e => console.log(e.data?.method))\n\n` +
            `有 1 条 vs 有 4 条，一眼分清「没起来」和「起来了没握上手」。`
        )
      );
    }, INIT_TIMEOUT_MS);

    bridge.oninitialized = (params) => {
      clearTimeout(timer);
      prev?.(params);
      log("   ✓ View 握手完成（ui/notifications/initialized）");
      resolve();
    };
  });

  const proxyUrl = view.kind === "html" ? sandboxProxyUrl() : null;

  // ---------- 路径 A：沙箱容器（⭐ 正路，隔离成立）----------
  if (view.kind === "html" && proxyUrl) {
    log(`③ 沙箱容器：${proxyUrl}（跟宿主不同源）`);
    iframe.setAttribute("sandbox", "allow-scripts allow-same-origin allow-forms");

    const ready = waitSandboxReady(iframe);
    iframe.src = proxyUrl;
    await ready;

    await bridge.connect(new PostMessageTransport(win, win));
    // ⭐ CSP 注入（阶段 1）：把 `_meta.ui.csp` 拼成 `<meta http-equiv>` 插在 HTML 最前面。
    //   没声明 ⇒ 默认拒外网（见 csp.ts）。
    const htmlWithCsp = withCspMeta(view.html, view.csp);
    // 同上：用真字节数，别用 `.length`
    log(`④ 把 ${byteLength(htmlWithCsp)} 字节 HTML 交给沙箱（它写进内层 iframe）…`);
    const perms = toSpecPermissions(view.permissions);
    await bridge.sendSandboxResourceReady({
      html: htmlWithCsp,
      // 没要权限就不带这个字段（别传 undefined 进 schema）
      ...(perms ? { permissions: perms } : {}),
    });

    await initialized;
    log("   ✓ 隔离成立：View 跑在独立源里，够不到宿主 DOM");
    return;
  }

  // ---------- 路径 B：没有第二源（生产 tauri）或 `url` 来源 ----------
  await bridge.connect(new PostMessageTransport(win, win));

  if (view.kind === "url") {
    log(`④ 加载 View（${view.url}）…`);
    iframe.src = view.url;
  } else {
    // ⭐ #146 / G8：没有第二个源 ⇒ 用**不透明源**隔离（iframe sandbox 不带
    //    `allow-same-origin`）。srcdoc 继承宿主源 —— 只有去掉 allow-same-origin
    //    才真正不同源。握手不受影响：App 的 `postMessage` 照常走（bridge 比的是
    //    `event.source`，不是 origin）。
    log(`④ 没有第二源 ⇒ srcdoc + 不透明源 sandbox（不同源 ✓）`);
    // ⭐ CSP 照样注入：连哪些外网域名按 `_meta.ui.csp` 卡死。
    iframe.setAttribute("sandbox", FALLBACK_IFRAME_SANDBOX);
    const allow = buildAllowAttribute(toSpecPermissions(view.permissions));
    if (allow) iframe.setAttribute("allow", allow);
    iframe.srcdoc = withCspMeta(view.html, view.csp);
  }

  await initialized;
}

/**
 * ⑤ 喂数据：`tool-input` → 调工具 → `tool-result`。
 *
 * ⭐ 标准要求的两条通知（spec：tool-input 是 MUST，tool-result 在工具执行完后 MUST）。
 *
 * **点图标拉起工作台**（没有对话触发）时：
 *   - `tool-input` 发**空参数** `{}`（标准没说必须非空）
 *   - 照样调一次工具、把结果发过去（否则 View 拿不到数据 = 停在 Loading）
 */
/**
 * `CallToolResult.isError === true` ⇒ 返回它的正文（给人看的原话）；否则 `null`。
 *
 * ⚠️ `isError` 在 MCP 里是**业务失败**（工具跑了、结果是错），走的是**正常返回**
 * 路径（Rust 侧 `client.rs` 的 `call_tool` 原样透传 JSON，不当 Err）——
 * 所以调用方只能自己看它。`#1627` B：不看它 = 把错标成 `ready`。
 */
export function toolErrorOf(result: unknown): string | null {
  if (!result || typeof result !== "object") return null;
  const r = result as { isError?: unknown; content?: unknown };
  if (r.isError !== true) return null;
  const text = textOf(r.content).trim();
  return text || "MCP 工具返回了 isError（没有说明文字）";
}

export async function feedTool(
  conn: ServerConnection,
  bridge: AppBridge,
  toolName: string,
  args: Record<string, unknown> = {},
  emit: HostEmit = () => {},
): Promise<void> {
  const log = logVia(emit);
  log(`⑤ 喂数据：${toolName}(${JSON.stringify(args)})`);
  bridge.sendToolInput({ arguments: args });
  // ⭐ 同一条 IPC（跟 View 自己点按钮调工具走的是**同一个命令**）——
  //    "宿主喂数据"和"View 要数据"在 MCP 层本来就是一回事。
  const result = await ipc.call("callMcpTool", {
    id: conn.id,
    tool: toolName,
    args,
  });
  // ⭐ `isError` 不能当成成功（#1627 B）：以前不看它，状态照样标 `ready`
  //    ⇒ 界面上是一块灰加一个「连接中…」也没有、错误也没有。
  const err = toolErrorOf(result);
  if (err) {
    log(`   ✗ 工具回了 isError：${err.slice(0, 200)}`);
    throw new Error(err);
  }
  bridge.sendToolResult(result as never);
  log("   ✓ 已推送 tool-result");
}

/**
 * ⑤' 喂**一次已经发生过的**工具调用（`tool-input` → `tool-result`）—— **不调 server**。
 *
 * ## 跟 [`feedTool`] 的区别
 *
 * | | `feedTool` | `pushToolCall`（本函数） |
 * |---|---|---|
 * | 什么时候 | 启动台点图标 / 没对话触发 | 对话里 agent **真调过**这个工具（#1617 阶段 3）|
 * | 参数 | 空 `{}` | 那次调用的**真 args**（Excalidraw：`elements`）|
 * | 会不会调 server | 会（`callMcpTool`）| **不会** —— 结果已经有了 |
 *
 * ## ⚠️ 为什么带种子的打开**绝不能**再调一次工具
 *
 * 对有状态的 server（Excalidraw）：空参/重调会建**新的 checkpoint** 或回 -32602
 * —— 用户要看的是「对话里刚画的那张」，不是一次新的调用。
 * ⇒ 种子路径只推通知，不碰 `callMcpTool`。
 */
export function pushToolCall(
  bridge: AppBridge,
  args: Record<string, unknown>,
  result: unknown,
  emit: HostEmit = () => {},
  opts: { quiet?: boolean } = {},
): void {
  // `quiet`：定时重发（#1627 C）时用 —— 同一条已经记过一次日志，别刷屏
  const log = opts.quiet ? () => {} : logVia(emit);
  log(`⑤ 喂数据（对话里那次调用，不重调）：args ${JSON.stringify(args).length} 字符`);
  bridge.sendToolInput({ arguments: args });
  bridge.sendToolResult(result as never);
  log("   ✓ 已推送 tool-input + tool-result");
}
