/**
 * 通道试验台（宿主侧）—— 用**真 Host**（`lib/workbench/host.ts` 的同一批原语）
 * + **桩 server**，把 D12 §6 的三条通道跑通、看它们怎么工作。
 *
 * ## 屏幕上三块落点
 *
 *   【对话】      ← `ui/message` 落这里（role: "user"，人看得见）
 *   【待发上下文】 ← `ui/update-model-context` 落这里（**覆盖**，只留最后一条）
 *   【工具往返】  ← `tools/call` 的请求 / 响应
 *
 * ## 三条通道在这段代码里的确切位置（这就是"摸清管道"的答案）
 *
 *   ① ui/message              → `bridge.onmessage`
 *   ② ui/update-model-context → `bridge.onupdatemodelcontext`
 *      ⚠️ 实测：**不注册它，View 侧调用会失败**，报 `ProtocolError: Method not found`
 *         （不是静默忽略 —— 所以它是"必须显式接上"的一条通道）
 *   ③ tools/call              → `bridge.oncalltool`（不设 = 默认转发给 client）
 */

import { AppBridge, PostMessageTransport } from "@modelcontextprotocol/ext-apps/app-bridge";
import { HOST_INFO } from "../lib/workbench/host";
import { createStubClient } from "./stub-client";

// ============ 三个落点 ============
const convo: { role: string; text: string }[] = [];
/** 快照：只有这一条会进模型（标准原文：Each request **overwrites** the previous） */
let snapshot: string | null = null;
/** 历史：证明"被覆盖"—— 它们**不会**进模型 */
const snapshotHistory: string[] = [];
const rounds: { req: string; res: string }[] = [];
const logs: string[] = [];

// ============ 渲染 ============
const $ = (id: string) => document.getElementById(id)!;

function log(s: string) {
  logs.unshift(`${new Date().toLocaleTimeString()}  ${s}`);
  $("log").textContent = logs.slice(0, 40).join("\n");
}

function render() {
  // ① 对话
  $("convo").innerHTML = convo.length
    ? convo
        .map(
          (m) =>
            `<div class="msg"><span class="role">${m.role}</span>${escapeHtml(m.text)}</div>`,
        )
        .join("")
    : `<div class="ph">（还没人说话）</div>`;

  // ② 快照
  $("snap").innerHTML = snapshot
    ? `<div class="msg">${escapeHtml(snapshot)}</div>`
    : `<div class="ph">（没有待发上下文）</div>`;
  $("snap-count").textContent = `${snapshotHistory.length} 次上报 → 只有最后 1 条进模型`;

  // ③ 工具往返
  $("rounds").innerHTML = rounds.length
    ? rounds
        .map(
          (r) =>
            `<div class="round"><div class="req">→ ${escapeHtml(r.req)}</div><div class="res">← ${escapeHtml(r.res)}</div></div>`,
        )
        .join("")
    : `<div class="ph">（还没有工具调用）</div>`;
}

const escapeHtml = (s: string) =>
  s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);

// ============ 真 Host ============
const client = createStubClient({
  log,
  onToolCall: (name, args, result) => {
    rounds.unshift({
      req: `${name}(${JSON.stringify(args ?? {})})`,
      res: JSON.stringify((result as { content?: unknown }).content ?? result).slice(0, 160),
    });
    render();
  },
});

const bridge = new AppBridge(
  client,
  HOST_INFO,
  { openLinks: {}, serverTools: {}, serverResources: {} },
  {
    hostContext: {
      theme: "dark",
      platform: "desktop",
      displayMode: "inline",
      availableDisplayModes: ["inline"],
      containerDimensions: { maxHeight: 6000 },
    },
  },
);

// ---- ① ui/message：落进对话（role: "user" ⇒ 人看得见 = 可审计）----
bridge.onmessage = async (params) => {
  const text = (params.content ?? [])
    .map((c: { type?: string; text?: string }) => c.text ?? "")
    .join("");
  convo.push({ role: params.role ?? "user", text });
  log(`① ui/message 落进对话：${text.slice(0, 40)}`);
  render();
  return {};
};

// ---- ② ui/update-model-context：覆盖快照（**不进对话**）----
// 实测：连点 3 次 → 计数 3，但快照只剩最后 1 条（标准原文 "overwrites the previous"）
bridge.onupdatemodelcontext = async (params) => {
  const text = (params.content ?? [])
    .map((c: { type?: string; text?: string }) => c.text ?? "")
    .join("");
  snapshot = text; // ← 覆盖，不是追加
  snapshotHistory.unshift(text);
  log(`② 快照被覆盖（第 ${snapshotHistory.length} 次）：${text.slice(0, 40)}`);
  render();
  return {};
};

// ---- ③ tools/call：**故意不设** oncalltool ----
// 不设 = 用 AppBridge 的默认实现 → 自动转发给上面的 client。
// 这一条本身就是断言：默认实现存在，通道 ③ 开箱即通。
log("③ tools/call：未注册 oncalltool，走 AppBridge 默认转发");

bridge.onloggingmessage = (params) => log(`View 日志：${JSON.stringify(params).slice(0, 90)}`);
bridge.onopenlink = async () => ({});

// ============ 接上 View ============
async function boot() {
  const iframe = $("view") as HTMLIFrameElement;
  const win = iframe.contentWindow;
  if (!win) throw new Error("iframe.contentWindow 不可用");

  // ⚠️ 先 connect（开始监听），后导航 —— 反了就漏掉 ui/initialize
  await bridge.connect(new PostMessageTransport(win, win));
  log("bridge.connect() 完成，开始监听 View");

  iframe.src = "/view.html";

  bridge.oninitialized = () => {
    log("✓ 握手完成（收到 ui/notifications/initialized）");
    $("handshake").textContent = "✓ 已握手";
    $("handshake").className = "badge ok";
  };
}

// ============ Host → View 的反向通道（喂数据）============
$("btn-feed").addEventListener("click", async () => {
  bridge.sendToolInput({ arguments: {} });
  // 桩 server 的结果，通过标准通知推给 View
  const result = await client.request({ method: "tools/call", params: { name: "get-time", arguments: {} } });
  bridge.sendToolResult(result as never);
  log("⑥ 已推 tool-input + tool-result 给 View（反向通道）");
});

render();
boot().catch((err) => {
  log(`✗ boot 失败：${String(err)}`);
  $("handshake").textContent = `✗ ${String(err).slice(0, 40)}`;
  $("handshake").className = "badge err";
});
