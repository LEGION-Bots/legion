/**
 * `use:hotkeyTip` 的**最小探针**（临时验证用，不进产品代码）。
 *
 * 目的：action 是 DOM 操作，而项目没有 jsdom ⇒ 单测跑不了。
 * 照 `code-probe.html` 的先例做一个真浏览器里的最小挂载。
 *
 * ⚠️ 这里**引真的** `hotkeyTip` 和**真的** store（走 mock ipc），
 * 不是复制一份逻辑 —— 否则验的是别的东西。
 */
import { hotkeyTip } from "$lib/hotkeys/hotkeyTip";
import { initHotkeys, getHotkeyStore } from "$lib/hotkeys/index.svelte";

const stage = document.getElementById("stage")!;
const out = document.getElementById("out")!;

function log(s: string) {
  out.textContent += "\n" + s;
}

async function main() {
  // 先初始化 store（mock ipc 会返回默认值）
  await initHotkeys();
  const store = getHotkeyStore();
  log(`platform = ${store.platform}`);
  log(`chat.abort 绑定 = ${store.bindings["chat.abort"]}`);

  // ① inline 模式
  const a = document.createElement("button");
  a.textContent = "停止生成";
  a.id = "btn-inline";
  stage.appendChild(a);
  hotkeyTip(a, { command: "chat.abort", mode: "inline" });

  // ② tooltip 模式（纯图标）
  const b = document.createElement("button");
  b.textContent = "■";
  b.id = "btn-tip";
  stage.appendChild(b);
  hotkeyTip(b, { command: "chat.abort", label: "停止生成", mode: "tooltip" });

  await new Promise((r) => setTimeout(r, 200));

  const inlineEl = a.querySelector(".hotkey-inline");
  log(`inline 元素 = ${inlineEl ? `"${inlineEl.textContent}" display=${getComputedStyle(inlineEl).display}` : "无"}`);

  const tipEl = b.querySelector(".hotkey-tip");
  log(`tooltip 元素 = ${tipEl ? `存在 opacity=${getComputedStyle(tipEl).opacity}` : "无"}`);

  // ③ 模拟悬停 → 等 320ms 延迟 → 应该出现
  b.dispatchEvent(new PointerEvent("pointerenter", { bubbles: false }));
  await new Promise((r) => setTimeout(r, 450));
  log(`悬停后 opacity = ${tipEl ? getComputedStyle(tipEl).opacity : "N/A"}`);

  // ④ 改键 → inline 应该立刻跟着变（这是「单一事实源」的核心断言）
  const before = a.querySelector(".hotkey-inline")?.textContent;
  await store.setKey("chat.abort", "Mod+Shift+X");
  await new Promise((r) => setTimeout(r, 100));
  const after = a.querySelector(".hotkey-inline")?.textContent;
  log(`改键前 = ${before}  → 改键后 = ${after}  (变了=${before !== after})`);

  log("=== PROBE DONE ===");
}

void main();
