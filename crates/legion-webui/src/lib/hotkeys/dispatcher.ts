/**
 * 全局 keydown 派发 —— 把按键变成命令。
 *
 * ```
 * keydown  →  resolve 出命中哪个命令  →  exec(id)  →  消费方注册的函数
 * ```
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么挂在 window 上（而不是每个组件自己听）
 * ══════════════════════════════════════════════════════════════
 *
 * 「每个组件自己听 keydown」正是要治的病 —— 55 处各写各的，
 * 用户改了键没有任何一处知道该跟着变。
 * 现在**只有这一处**听，其余全是 `registerHandler`。
 *
 * ⚠️ 事件顺序：用**冒泡**阶段而不是捕获阶段。
 * 捕获阶段会在组件处理之前抢走事件 —— 那会破坏组件自身的交互
 * （输入框的方向键、菜单的 Escape 等）。
 */

import { parseCombo, matchesCombo, shouldHandle } from "./combo";
import { COMMANDS } from "./registry";
import { getHotkeyStore } from "./index.svelte";

/** 一个已注册的监听器（返回解除函数，给组件 onDestroy 用） */
export type Unlisten = () => void;

/**
 * 启动全局监听。**整个应用只调一次**（在 `main.ts` / 根组件挂载时）。
 *
 * 返回解除函数（主要给测试用；真应用活到进程结束）。
 */
export function installHotkeyDispatcher(): Unlisten {
  const store = getHotkeyStore();

  function onKeyDown(e: KeyboardEvent) {
    // ⚠️ 正在录制键位时不派发 —— 否则用户录 `Mod+K` 会**立刻触发**那个命令
    if (recordingDepth > 0) return;

    const activeEl = document.activeElement;

    for (const cmd of COMMANDS) {
      const raw = store.bindings[cmd.id];
      const combo = parseCombo(raw);
      if (!combo) continue;

      if (!matchesCombo(e, combo, store.platform)) continue;

      // ⚠️ 裸键在输入框里要让路（否则打字的 `n` 会变成「新会话」）
      if (!shouldHandle(e, combo, activeEl)) continue;

      e.preventDefault();
      e.stopPropagation();
      // ⚠️ 不 await —— 命令可能是异步的（读文件之类），
      // 但事件处理不该等它，否则界面会卡
      void store.exec(cmd.id);
      return; // 一个按键只触发一个命令（第一个命中的赢）
    }
  }

  window.addEventListener("keydown", onKeyDown, false); // false = 冒泡阶段
  return () => window.removeEventListener("keydown", onKeyDown, false);
}

/**
 * 录制深度计数 —— 录制期间暂停派发。
 *
 * 用**计数**而不是布尔：设置界面可能有多个录制器（同一个键在两个地方录），
 * 布尔会被后关闭的那个错误清掉。
 */
let recordingDepth = 0;

/**
 * 开始录制：暂停全局派发。
 *
 * ⚠️ 必须在录制器上 `try/finally` 确保调用 `endRecording` ——
 * 漏了会让整个应用的快捷键永久失效（很难查的 bug）。
 */
export function beginRecording(): void {
  recordingDepth++;
}

export function endRecording(): void {
  recordingDepth = Math.max(0, recordingDepth - 1);
}

/** 现在是不是在录制（给 UI 判断用） */
export function isRecording(): boolean {
  return recordingDepth > 0;
}
