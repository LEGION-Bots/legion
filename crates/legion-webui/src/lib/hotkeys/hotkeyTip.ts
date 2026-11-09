/**
 * ⭐ `use:hotkeyTip` —— **按需引入**的键位提示（Svelte action）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么是 action 而不是「全局统一 tooltip 组件」
 * ══════════════════════════════════════════════════════════════
 *
 * 2026-11-09 煊定的方向：
 *
 * > 「可以设计成按需引入的组件。比如已有按钮或者 item，它可以加一个这个
 * >   component 的方式实现效果，而不是统一全局的 component 都加一个 tooltip。」
 *
 * 这个提法比「统一组件」好，因为：
 *
 * | 统一组件 | ✅ action |
 * |---|---|
 * | 逼所有按钮改结构 / 传 props | **现有组件内部一行不改**，加个属性就有 |
 * | 一次改 50 处，风险大 | 渐进式：先给 3 个加，其余不动也不影响 |
 * | 不想要得回滚 50 处 | 删那一行就完事 |
 *
 * ⇒ 判据：**能力应该能「贴」上去，而不是要求被改造。**
 *
 * ══════════════════════════════════════════════════════════════
 * 用法
 * ══════════════════════════════════════════════════════════════
 *
 * ```svelte
 * <!-- 纯图标按钮：没地方放文字，键位进 tooltip -->
 * <button use:hotkeyTip={{ label: t().chat.newSession, command: "session.new" }}>
 *   ＋
 * </button>
 *
 * <!-- 文字按钮：键位挂在右侧（不用 tooltip） -->
 * <button use:hotkeyTip={{ command: "session.new", mode: "inline" }}>
 *   新会话
 * </button>
 * ```
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么延迟 320ms
 * ══════════════════════════════════════════════════════════════
 *
 * 鼠标扫过按钮时不该弹提示 —— 那是噪音。系统 tooltip 的习惯延迟是
 * 300-500ms（Windows 默认 500，macOS 约 300）。取 320ms：
 * 既不会「扫过去就闪」，也不会「停住了还不出来」。
 *
 * ⚠️ 这个值**只在这里定义一次** —— 将来所有 tooltip 都读它，
 * 不许各处各写一个延迟（那是又长出一个事实源）。
 */

import { formatCombo } from "./combo";
import { getHotkeyStore } from "./index.svelte";

/** tooltip 出现的延迟（毫秒）—— 见文件头注释 */
export const TIP_DELAY_MS = 320;

export type HotkeyTipParams = {
  /**
   * 命令 id（`chat.abort`）。键位文本从注册表 + 用户配置**实时**取 ——
   * 用户改了键，这里显示的东西自动跟着变，不需要任何通知。
   */
  command: string;
  /** tooltip 里的动作说明（纯图标按钮才需要，文字按钮已经有了） */
  label?: string;
  /**
   * `tooltip`（默认）= 悬停出气泡，适合纯图标；
   * `inline` = 在元素**后面**追加一个弱化的键位文本，适合文字按钮。
   */
  mode?: "tooltip" | "inline";
};

/**
 * Svelte action。
 *
 * ⚠️ action 的返回值是 `{ update, destroy }` —— `update` 让 `command` / `label`
 * 变化时能重新渲染（比如同一个按钮被复用于不同命令）。
 */
export function hotkeyTip(node: HTMLElement, params: HotkeyTipParams) {
  let p = params;
  let tipEl: HTMLDivElement | null = null;
  let inlineEl: HTMLSpanElement | null = null;
  let showTimer: ReturnType<typeof setTimeout> | null = null;

  /** 当前该显示的键位文本（空串 = 未绑定 ⇒ 什么都不显示） */
  function keyText(): string {
    const store = getHotkeyStore();
    // ⚠️ 从 store 读，不是从参数传 —— 这样「改了键立刻变」是**结构性成立**的
    return formatCombo(store.bindings[p.command], store.platform);
  }

  function buildTooltip() {
    if (tipEl) return;
    tipEl = document.createElement("div");
    tipEl.className = "hotkey-tip";
    tipEl.setAttribute("role", "tooltip");
    tipEl.style.cssText = [
      "position:absolute",
      "bottom:calc(100% + 8px)",
      "left:50%",
      "transform:translateX(-50%)",
      "display:flex",
      "align-items:center",
      "gap:9px",
      "padding:6px 9px",
      "border-radius:8px",
      "white-space:nowrap",
      "pointer-events:none",
      "opacity:0",
      "transition:opacity .12s",
      "z-index:60",
      // 颜色走 token（AGENTS.md §2.3 硬约束）—— 这里写 var() 而不是色值字面量
      "background:var(--pane-2)",
      "border:1px solid var(--border-strong)",
      "box-shadow:var(--shadow-pop)",
    ].join(";");
    node.appendChild(tipEl);
    // 宿主必须能定位子元素；已经是 relative/absolute 的不动它
    const pos = getComputedStyle(node).position;
    if (pos === "static") node.style.position = "relative";
  }

  function renderTooltip() {
    if (!tipEl) return;
    const k = keyText();
    const label = p.label ?? "";

    tipEl.replaceChildren();
    if (label) {
      const l = document.createElement("span");
      l.textContent = label;
      l.style.cssText = "font-size:12px;color:var(--text-1)";
      tipEl.appendChild(l);
    }
    if (k) {
      const kb = document.createElement("span");
      kb.textContent = k;
      kb.style.cssText = [
        "font-family:var(--font-mono)",
        "font-size:10.5px",
        "color:var(--text-3)",
        "background:var(--sunken)",
        "border:1px solid var(--border)",
        "border-radius:4px",
        "padding:2px 5px",
      ].join(";");
      tipEl.appendChild(kb);
    }
  }

  function renderInline() {
    if (!inlineEl) return;
    const k = keyText();
    // 未绑定 ⇒ 整个元素隐藏，不留空白
    inlineEl.style.display = k ? "inline" : "none";
    inlineEl.textContent = k;
  }

  function render() {
    if (p.mode === "inline") {
      if (!inlineEl) {
        inlineEl = document.createElement("span");
        inlineEl.className = "hotkey-inline";
        inlineEl.setAttribute("aria-hidden", "true"); // 纯装饰，屏读跳过
        inlineEl.style.cssText = [
          "margin-left:8px",
          "padding-left:8px",
          "border-left:1px solid var(--border)",
          "font-family:var(--font-mono)",
          "font-size:10.5px",
          "color:var(--text-5)",
        ].join(";");
        node.appendChild(inlineEl);
      }
      // ⚠️ tooltip 模式下建过就别留着（mode 可能被 update 改）
      if (tipEl) {
        tipEl.remove();
        tipEl = null;
      }
      renderInline();
    } else {
      buildTooltip();
      if (inlineEl) {
        inlineEl.remove();
        inlineEl = null;
      }
      renderTooltip();
    }
  }

  function onEnter() {
    if (p.mode === "inline") return;
    showTimer = setTimeout(() => {
      if (tipEl) tipEl.style.opacity = "1";
    }, TIP_DELAY_MS);
  }

  function onLeave() {
    if (showTimer) {
      clearTimeout(showTimer);
      showTimer = null;
    }
    if (tipEl) tipEl.style.opacity = "0";
  }

  // 键盘可达性：聚焦时立刻显示（不等延迟 —— 键盘用户已经「明确到达」了）
  function onFocus() {
    if (p.mode === "inline") return;
    if (tipEl) tipEl.style.opacity = "1";
  }

  render();
  node.addEventListener("pointerenter", onEnter);
  node.addEventListener("pointerleave", onLeave);
  node.addEventListener("focus", onFocus);
  node.addEventListener("blur", onLeave);

  /*
   * ⚠️ **必须订阅**，否则「改了键提示跟着变」是假的。
   *
   * action 是直接写 DOM 的，读 `store.bindings` 时不在 Svelte 的响应式上下文里
   * ⇒ `$state` 变了它收不到。实测过（2026-11-09 探针）：不订阅时改键，
   * 按钮上那个 `Ctrl+.` 一动不动。
   */
  const unsubscribe = getHotkeyStore().subscribe(() => {
    if (p.mode === "inline") renderInline();
    else renderTooltip();
  });

  return {
    update(next: HotkeyTipParams) {
      const modeChanged = (next.mode ?? "tooltip") !== (p.mode ?? "tooltip");
      p = next;
      if (modeChanged) render();
      else if (p.mode === "inline") renderInline();
      else renderTooltip();
    },
    destroy() {
      if (showTimer) clearTimeout(showTimer);
      unsubscribe(); // ⚠️ 不退订 = 组件销毁后还往 DOM 写，内存泄漏 + 报错
      tipEl?.remove();
      inlineEl?.remove();
      node.removeEventListener("pointerenter", onEnter);
      node.removeEventListener("pointerleave", onLeave);
      node.removeEventListener("focus", onFocus);
      node.removeEventListener("blur", onLeave);
    },
  };
}
