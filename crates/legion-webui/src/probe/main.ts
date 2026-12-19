/**
 * 通道试验台（宿主侧）—— **真 MCP server** + **产品 host 原语**。
 *
 * ## 这一步验的是什么（跟之前不同）
 *
 * 之前：桩 client —— 验的是**通道语义**（`ui/message` 等），不依赖外部。
 * 现在：**真 server** —— 验的是**端到端**：
 *
 *   连 HTTP MCP server → `tools/list` 发现 `ui://` → `resources/read` 拿 HTML
 *   → 塞进 iframe → 握手 → 喂 `tool-input` / `tool-result`
 *
 * ⚠️ 这条链路**之前一次都没跑过** —— 产品代码连的地址是 fixtures 里的假地址。
 *
 * ## server 是哪来的
 *
 * 官方 `ext-apps` 的 **quickstart** 示例（`get-time`），正好监听 3001
 * （= fixtures 里写的那个地址）。
 */

import {
  attachView,
  connectServer,
  createBridge,
  feedTool,
  readUiResource,
  type HostEvent,
  type ServerConnection,
} from "../lib/workbench/host";
import type { AppBridge } from "@modelcontextprotocol/ext-apps/app-bridge";
import { ipc } from "$lib/ipc";
import type { McpServerConfig } from "$lib/ipc/contract";

/**
 * ⭐ 2026-10-16 起：前端**不再直连** MCP server —— 它给的是一个 **server id**
 * （Rust 侧注册表里的键）。第一步要先 `registerMcpServer` 把配置灌给 Rust。
 *
 * （试验台里硬编码这一份是为了省事；产品路径上"配置从哪来"还没定，见 todo `mcp-config-store`。）
 */
const SERVER_ID = "probe-demo";
const SERVER_CONFIG: McpServerConfig = {
  id: SERVER_ID,
  name: "试验台 demo",
  transport: { kind: "http", url: "http://localhost:3001/mcp", headers: [] },
};

// ============ 三个落点 ============
const convo: { role: string; text: string }[] = [];
let snapshot: string | null = null;
const snapshotHistory: string[] = [];
const rounds: { req: string; res: string }[] = [];
const logs: string[] = [];

const $ = (id: string) => document.getElementById(id)!;
const escapeHtml = (s: string) =>
  s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);

function log(s: string) {
  logs.unshift(`${new Date().toLocaleTimeString()}  ${s}`);
  $("log").textContent = logs.slice(0, 40).join("\n");
}

function render() {
  $("convo").innerHTML = convo.length
    ? convo
        .map((m) => `<div class="msg"><span class="role">${m.role}</span>${escapeHtml(m.text)}</div>`)
        .join("")
    : `<div class="ph">（还没人说话）</div>`;
  $("snap").innerHTML = snapshot
    ? `<div class="msg">${escapeHtml(snapshot)}</div>`
    : `<div class="ph">（没有待发上下文）</div>`;
  $("snap-count").textContent = `${snapshotHistory.length} 次上报 → 只有最后 1 条进模型`;
  $("rounds").innerHTML = rounds.length
    ? rounds
        .map(
          (r) =>
            `<div class="round"><div class="req">→ ${escapeHtml(r.req)}</div><div class="res">← ${escapeHtml(r.res)}</div></div>`,
        )
        .join("")
    : `<div class="ph">（还没有工具调用）</div>`;
}

// ============ 事件出口（跟 App.svelte 里那个形状一样）============
function onEvent(e: HostEvent) {
  switch (e.type) {
    case "log":
      log(e.text);
      break;
    case "message":
      convo.push({ role: e.role, text: e.text });
      log(`① ui/message 落进对话：${e.text.slice(0, 40)}`);
      render();
      break;
    case "context":
      snapshot = e.text;
      snapshotHistory.unshift(e.text);
      log(`② 快照被覆盖（第 ${e.seq} 次）：${e.text.slice(0, 40)}`);
      render();
      break;
    case "open-link":
      log(`View 请求打开链接：${e.url}`);
      break;
  }
}

// ============ 真 Host + 真 server ============
let bridge: AppBridge | null = null;
let conn: ServerConnection | null = null;

/**
 * 每个工具调用的落点。
 *
 * ## ⚠️ 截的是 `request`，**不是** `callTool`（实测踩过）
 *
 * ⚠️ **2026-10-16 起这段失效了**：MCP client 搬到了 Rust
 * （stdio 前端物理够不到），前端**不再经手 tools/call 的转发**（那在 Rust 里）。
 *
 * ⇒ 工具往返的**观测点也从这儿搬走了**（要么看 Rust 日志，
 *   要么等事件总线接上 —— TODO(#event-bus)）。
 *
 * 这条痕迹留着有价值：它记下了「以前是怎么看见往返的」，以及
 * **为什么"截 client"这招现在不管用** —— 不是没写，是那个对象不在了。
 */

async function boot() {
  const iframe = $("view") as HTMLIFrameElement;

  // ① 让 **Rust** 起 server（配置先灌进去，再 start）—— 产品代码
  await ipc.call("registerMcpServer", { config: SERVER_CONFIG });
  conn = await connectServer(SERVER_ID, onEvent);
  $("server").textContent = `${SERVER_ID} · ${conn.tools.length} 个工具`;

  const uiTool = conn.uiTools[0];
  if (!uiTool) throw new Error("这个 server 没有带 UI 的工具（_meta.ui.resourceUri）");
  $("tool").textContent = `${uiTool.name} → ${uiTool.resourceUri}`;

  // ② 从 ui:// 读 HTML —— ⭐ 真实世界走这条（不是给 iframe 一个 URL）
  const { html, meta } = await readUiResource(conn, uiTool.resourceUri, onEvent);

  // ③ 建 bridge + 接上 View（先 connect，后导航）
  //    ⚠️ 版本号必须显式传（#365）—— 这里用真 IPC 拿，别写死。
  const version = await ipc.call("getVersion", {});
  // 面 = dock（这个探针页就是右栏住户在页面里的替身：整块 iframe 都是 App）
  bridge = createBridge(conn, onEvent, version, "dock", undefined, undefined, uiTool, {
    width: iframe.clientWidth,
    height: iframe.clientHeight,
  });
  await attachView(
    bridge,
    iframe,
    { kind: "html", html, csp: meta?.csp, permissions: meta?.permissions },
    onEvent,
  );

  $("handshake").textContent = "✓ 已握手";
  $("handshake").className = "badge ok";

  // ④ 喂数据（标准：`tool-input` 是 MUST）
  await feedTool(conn, bridge, uiTool.name, {}, onEvent);
  log("✅ 端到端跑通：连 server → 发现 ui:// → 读 HTML → 渲染 → 喂数据");
}

// ============ 反向通道：Host 主动推 tool-result 给 View ============
$("btn-feed").addEventListener("click", async () => {
  if (!bridge || !conn) return;
  const tool = conn.uiTools[0]?.name ?? "get-time";
  await feedTool(conn, bridge, tool, {}, onEvent);
});

render();
boot().catch((err) => {
  onEvent({ type: "log", text: `✗ boot 失败：${String(err)}` });
  $("handshake").textContent = `✗ ${String(err).slice(0, 40)}`;
  $("handshake").className = "badge err";
});
