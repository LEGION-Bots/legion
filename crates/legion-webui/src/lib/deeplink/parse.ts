/**
 * `legion://` 深链解析 —— **纯函数**（2026-12-22）。
 *
 * ## 认什么
 *
 * | URL | 结果 |
 * |---|---|
 * | `legion://mcp/install?json=<encodeURIComponent(JSON)>` | `{ kind: "mcp-install", draft: { kind: "json", text } }` |
 * | `legion://mcp/install?url=https%3A%2F%2F…&name=foo` | `{ kind: "mcp-install", draft: { kind: "remote", name, url } }` |
 * | 其他（`legion://ask` / 别的 host / 缺参数 / 参数不合法 / 超长） | `null`（**静默忽略**，不弹任何东西） |
 *
 * `json` 优先于 `url`（两个都给时用 `json`）。
 *
 * ## ⚠️ 只解析，不执行
 *
 * 返回的 draft 只够**预填安装对话框**。**绝不自动提交** ——
 * `legion://` 任何网页都能发，而 stdio 安装会执行命令；不设这道闸，
 * 一个链接就等于一次任意命令执行。人按下「安装」才落盘（见 store 的 `openInstallFromLink`）。
 *
 * ## 两种参数的格式
 *
 * - `json`：就是标准 `mcpServers` JSON（或 registry 原始条目）——
 *   跟对话框「JSON」页签吃的**同一个** `parseMcpJson`（`mcp/model.ts`）。
 *   **用 `encodeURIComponent` 拼**：`URLSearchParams` 会把 `+` 读成空格，
 *   所以 base64 那种带 `+` 的编码会被读坏。
 * - `url`：远程 MCP 的 http(s) 地址；别的 scheme（`javascript:` / `file:` …）一律拒。
 *   `name` 可选（短名，会填进表单；空着时提交会被「名称必填」拦住）。
 *
 * ## 长度上限
 *
 * Windows 创建进程的命令行上限是 32767 字符（URL 是当 argv 传进来的）⇒
 * 整条 URL 限 [MAX_URL_LENGTH]；解码后的 `json` 再单独限 [MAX_JSON_LENGTH]。
 */

/** 整条 URL 字符串长度上限（含百分号编码） */
export const MAX_URL_LENGTH = 16384;

/** 解码后 `json` 文本长度上限 */
export const MAX_JSON_LENGTH = 8192;

/** `name` 长度上限（超了截断 —— 它只是个预填的短名） */
export const MAX_NAME_LENGTH = 64;

/**
 * 深链带给安装对话框的预填。
 *
 * ⚠️ 跟 `InstallTarget` 的 `hub` 支（registry 条目）不同：这里**没有** `HubEntry`，
 * 所以不能进「题词」态（题词要主页/源码/包信息，那些只有 registry 有）。
 */
export type McpInstallDraft =
  | { kind: "json"; text: string }
  | { kind: "remote"; name: string; url: string };

/** 认出来的一条深链该做什么 */
export type DeepLinkAction = { kind: "mcp-install"; draft: McpInstallDraft };

function isHttpUrl(s: string): boolean {
  try {
    const u = new URL(s);
    return u.protocol === "http:" || u.protocol === "https:";
  } catch {
    return false;
  }
}

/**
 * 解析一条 `legion://` URL。不认识的返回 `null`（调用方静默忽略）。
 */
export function parseDeepLink(raw: string): DeepLinkAction | null {
  if (typeof raw !== "string") return null;
  const s = raw.trim();
  if (!s || s.length > MAX_URL_LENGTH) return null;

  let u: URL;
  try {
    u = new URL(s);
  } catch {
    return null;
  }

  // WHATWG URL 会把 scheme / hostname 归一成小写
  if (u.protocol !== "legion:") return null;

  // 路由：host = mcp，path = /install（容忍末尾多一个 `/`；大小写也宽 —— 站方手写链接不卡这个）
  if (u.hostname.toLowerCase() !== "mcp") return null;
  if (u.pathname.replace(/\/+$/, "").toLowerCase() !== "/install") return null;

  const p = u.searchParams;

  const json = p.get("json");
  if (json !== null) {
    if (!json.trim() || json.length > MAX_JSON_LENGTH) return null;
    return { kind: "mcp-install", draft: { kind: "json", text: json } };
  }

  const url = p.get("url")?.trim();
  if (url) {
    if (!isHttpUrl(url)) return null;
    const name = (p.get("name") ?? "").trim().slice(0, MAX_NAME_LENGTH);
    return { kind: "mcp-install", draft: { kind: "remote", name, url } };
  }

  return null;
}
