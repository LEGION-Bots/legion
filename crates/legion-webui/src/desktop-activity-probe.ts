/**
 * 电脑操控活跃检测 probe（#1688）—— 在**真浏览器**里挂真组件，验两件事：
 *
 * 1. **长得对**：Al 定稿（浅蓝底 + 深蓝进度 + 字随边界反色）在真 token 下长什么样、
 *    两种主题下是否一样（岛不跟主题翻）。
 * 2. **切换对**：蓝 → 绿 → 回蓝 各发没说对那句话（`__MOCK_SUBMITTED__` 是 mock 记的账）。
 *
 * ⚠️ 为什么不远征操作主界面：主界面要真调一次 desktop 才亮，而且一次只出现一种状态。
 *
 * 用法：`npm run dev` 后开 `/desktop-activity-probe.html`；
 * 页面上的按钮直接改 `globalThis.__DESKTOP_ACTIVITY__`（mock 的 `desktopActivityStatus` 读它）。
 */
import { mount } from "svelte";
import DesktopActivityIsland from "$lib/components/DesktopActivityIsland.svelte";

type Snap = {
  agentId: string | null;
  ttlSecs: number;
  agentRemainingMs: number;
  userRemainingMs: number;
};
const g = globalThis as { __DESKTOP_ACTIVITY__?: Snap; __MOCK_SUBMITTED__?: { agentId: string; text: string }[] };

function setBlue() {
  g.__DESKTOP_ACTIVITY__ = {
    agentId: "yan",
    ttlSecs: 30,
    agentRemainingMs: 20_000,
    userRemainingMs: 0,
  };
}
function setGreen() {
  g.__DESKTOP_ACTIVITY__ = {
    agentId: "yan",
    ttlSecs: 30,
    agentRemainingMs: 20_000,
    userRemainingMs: 12_000,
  };
}
function setOff() {
  g.__DESKTOP_ACTIVITY__ = undefined;
}
function setTtl(secs: number) {
  g.__DESKTOP_ACTIVITY__ = {
    agentId: "yan",
    ttlSecs: secs,
    agentRemainingMs: secs * 1000,
    userRemainingMs: 0,
  };
}

const panel = document.createElement("div");
panel.id = "probe-panel";
panel.innerHTML = `
  <h1>#1688 电脑操控活跃检测 · probe</h1>
  <p>按钮只改 <code>globalThis.__DESKTOP_ACTIVITY__</code>（mock 的 <code>desktopActivityStatus</code> 读它）。</p>
  <p>
    <button data-act="blue">蓝 · agent 在操控</button>
    <button data-act="green">绿 · 用户接管</button>
    <button data-act="off">清空（条消失）</button>
    <button data-act="ttl5">T=5s</button>
    <button data-act="ttl60">T=60s</button>
    <button data-act="theme">切主题</button>
  </p>
  <pre id="probe-out"></pre>
`;
document.getElementById("app")!.appendChild(panel);

const out = panel.querySelector("#probe-out") as HTMLPreElement;
function refreshOut() {
  out.textContent = `__MOCK_SUBMITTED__:\n${JSON.stringify(g.__MOCK_SUBMITTED__ ?? [], null, 2)}`;
}
panel.addEventListener("click", (e) => {
  const b = (e.target as HTMLElement).closest("button");
  if (!b) return;
  const act = b.dataset.act;
  if (act === "blue") setBlue();
  else if (act === "green") setGreen();
  else if (act === "off") setOff();
  else if (act === "ttl5") setTtl(5);
  else if (act === "ttl60") setTtl(60);
  else if (act === "theme") {
    const h = document.documentElement;
    h.dataset.theme = h.dataset.theme === "dark" ? "light" : "dark";
  }
  refreshOut();
});

// 读账的轮询（mock 是异步记的）
setInterval(refreshOut, 400);

mount(DesktopActivityIsland, { target: document.getElementById("app")! });
