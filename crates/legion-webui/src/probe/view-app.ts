/**
 * View 侧（工作台）—— 最小 MCP App，用官方 `App` 类。
 *
 * 只做三件事，对应 D12 §6 的三条通道：
 *   ① `sendMessage()`          → ui/message
 *   ② `updateModelContext()`   → ui/update-model-context
 *   ③ `callServerTool()`       → tools/call（经 Host 转发给 server）
 *
 * 另外注册 `ontoolinput` / `ontoolresult` —— 验证 **Host → View 的反向通道**。
 */

import { App } from "@modelcontextprotocol/ext-apps";

const $status = document.getElementById("status")!;
const $io = document.getElementById("io")!;

const lines: string[] = [];
function io(s: string) {
  lines.unshift(`${new Date().toLocaleTimeString()}  ${s}`);
  $io.textContent = lines.slice(0, 12).join("\n");
  $io.style.display = "block";
}
function setStatus(s: string, cls = "") {
  $status.className = "status " + cls;
  $status.textContent = s;
}

const app = new App({ name: "probe-view", version: "0.0.1" });

// ---- Host → View 的反向通道：工具输入 / 结果 ----
app.ontoolinput = (params) => {
  io(`← ontoolinput：${JSON.stringify(params).slice(0, 140)}`);
};
app.ontoolresult = (params) => {
  io(`← ontoolresult：${JSON.stringify(params?.content ?? params).slice(0, 140)}`);
  setStatus("✓ 收到 Host 推来的 tool-result（反向通道通）", "ok");
};
app.onhostcontextchanged = (ctx) => {
  io(`← onhostcontextchanged：${JSON.stringify(ctx).slice(0, 120)}`);
};

// ---- ① ui/message：代用户说话 ----
document.getElementById("btn-msg")!.addEventListener("click", async (e) => {
  (e.currentTarget as HTMLElement).classList.add("sent");
  try {
    const r = await app.sendMessage({
      role: "user",
      content: [{ type: "text", text: "让阿呆帮我把这条剪了" }],
    });
    io(`→ ui/message ✓ ${JSON.stringify(r)}`);
    setStatus("① 已发出 ui/message —— 看宿主那边的「对话」有没有多一条", "ok");
  } catch (err) {
    io(`→ ui/message ✗ ${String(err)}`);
    setStatus(`① 失败：${String(err)}`, "err");
  }
});

// ---- ② ui/update-model-context：安静报状态 ----
let ctxSeq = 0;
document.getElementById("btn-ctx")!.addEventListener("click", async () => {
  ctxSeq++;
  const text = `当前选中：视频 A；草稿已存（第 ${ctxSeq} 次上报）`;
  try {
    await app.updateModelContext({ content: [{ type: "text", text }] });
    io(`→ update-model-context ✓ 第 ${ctxSeq} 次`);
    setStatus(
      `② 已上报第 ${ctxSeq} 次 —— 看宿主那边：快照在变，但「对话」<b>不该</b>多东西`,
      "ok",
    );
  } catch (err) {
    io(`→ update-model-context ✗ ${String(err)}`);
    setStatus(`② 失败：${String(err)}（Host 没注册 handler 就会这样）`, "err");
  }
});

// ---- ③ tools/call：请 Host 转发给 server ----
document.getElementById("btn-call")!.addEventListener("click", async () => {
  try {
    io("→ tools/call get-time …");
    const r = await app.callServerTool({ name: "get-time", arguments: {} });
    io(`→ tools/call ✓ ${JSON.stringify(r).slice(0, 160)}`);
    setStatus("③ 工具调用往返成功（View → Host → server → View）", "ok");
  } catch (err) {
    io(`→ tools/call ✗ ${String(err)}`);
    setStatus(`③ 失败：${String(err)}`, "err");
  }
});

// ---- 握手 ----
try {
  await app.connect();
  setStatus("✓ 已连上 Host（握手完成）", "ok");
  io("app.connect() 完成");

  // 读**初始** hostContext —— `onhostcontextchanged` 只在「变化时」触发，
  // 握手响应里带的那份要主动取（⭐ 色板注入就在这儿：styles.variables）
  const ctx = app.getHostContext();
  const vars: Record<string, string | undefined> =
    ctx?.styles?.variables ?? {};
  const names = Object.keys(vars);
  io(`← hostContext：theme=${ctx?.theme ?? "?"}，styles 有 ${names.length} 个变量`);
  if (names.length) {
    io(`   --color-background-primary = ${vars["--color-background-primary"]}`);
    io(`   --color-text-primary       = ${vars["--color-text-primary"]}`);
    io(`   --border-radius-md         = ${vars["--border-radius-md"]}`);
    // 调试出口：把收到的整份色板挂到 window，方便 CDP 里核对
    (window as unknown as { __hostStyles?: unknown }).__hostStyles = vars;
    setStatus(`✓ 收到宿主色板（${names.length} 个变量）—— 注入通道通`, "ok");
  } else {
    setStatus("⚠️ 连上了，但 hostContext.styles 是空的", "err");
  }
} catch (err) {
  setStatus(`✗ 连不上 Host：${String(err)}`, "err");
  io(`connect 失败：${String(err)}`);
}
