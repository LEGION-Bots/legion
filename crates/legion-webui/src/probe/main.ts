/**
 * 通道试验台（宿主侧）—— 用**产品的 host 原语**（`lib/workbench/host.ts`）
 * + **桩 server**，把 D12 §6 的三条通道跑通、看它们怎么工作。
 *
 * ## 屏幕上三块落点
 *
 *   【对话】      ← `ui/message` 落这里（role: "user"，人看得见）
 *   【待发上下文】 ← `ui/update-model-context` 落这里（**覆盖**，只留最后一条）
 *   【工具往返】  ← `tools/call` 的请求 / 响应
 *
 * ## ⚠️ 这里**不复制 host 逻辑**
 * 早先这一版自己写了一遍 bridge/handler —— 那等于"验了个副本"，产品代码没被验到。
 * 现在直接调 `createBridge` / `attachView`（就是 webui 里跑的那两个函数），
 * 只把**网络对面**（MCP server）换成桩。
 */

import { createStubClient } from "./stub-client";
import { attachView, createBridge, type HostEvent } from "../lib/workbench/host";
import type { AppBridge } from "@modelcontextprotocol/ext-apps/app-bridge";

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

const escapeHtml = (s: string) =>
  s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);

function render() {
  $("convo").innerHTML = convo.length
    ? convo
        .map(
          (m) =>
            `<div class="msg"><span class="role">${m.role}</span>${escapeHtml(m.text)}</div>`,
        )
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

// ============ 事件出口（跟 App.svelte 里那个是同一个形状）============
function onEvent(e: HostEvent) {
  switch (e.type) {
    case "log":
      log(e.text);
      break;
    case "message":
      // ① ui/message → 落进对话
      convo.push({ role: e.role, text: e.text });
      log(`① ui/message 落进对话：${e.text.slice(0, 40)}`);
      render();
      break;
    case "context":
      // ② 覆盖快照，不进对话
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

// ============ 桩 server ============
const client = createStubClient({
  log: (s) => onEvent({ type: "log", text: s }),
  onToolCall: (name, args, result) => {
    rounds.unshift({
      req: `${name}(${JSON.stringify(args ?? {})})`,
      res: JSON.stringify((result as { content?: unknown }).content ?? result).slice(0, 160),
    });
    render();
  },
});

// ============ 真 Host（产品代码）+ 桩 server ============
let bridge: AppBridge | null = null;

async function boot() {
  const iframe = $("view") as HTMLIFrameElement;

  // ③ tools/call：不设 oncalltool → 用 SDK 默认转发给上面的桩 client（开箱即通）
  bridge = createBridge(client, onEvent);
  onEvent({ type: "log", text: "③ tools/call：未接管 oncalltool，走 SDK 默认转发" });

  await attachView(bridge, iframe, "/view.html", onEvent);

  $("handshake").textContent = "✓ 已握手";
  $("handshake").className = "badge ok";
}

// ============ Host → View 的反向通道 ============
$("btn-feed").addEventListener("click", () => {
  if (!bridge) return;
  bridge.sendToolInput({ arguments: {} });
  void client
    .request({ method: "tools/call", params: { name: "get-time", arguments: {} } })
    .then((r) => {
      bridge!.sendToolResult(r as never);
      onEvent({ type: "log", text: "⑥ 已推 tool-input + tool-result 给 View（反向通道）" });
    });
});

render();
boot().catch((err) => {
  onEvent({ type: "log", text: `✗ boot 失败：${String(err)}` });
  $("handshake").textContent = `✗ ${String(err).slice(0, 40)}`;
  $("handshake").className = "badge err";
});
