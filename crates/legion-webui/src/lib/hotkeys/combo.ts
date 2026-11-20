/**
 * 组合键的**解析 / 格式化 / 匹配** —— 纯函数，快捷键基建的地基。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么要有这一层（而不是让每个组件自己比 e.metaKey）
 * ══════════════════════════════════════════════════════════════
 *
 * 2026-11-09 摸底：全前端有 **55 处**散落的 `e.metaKey || e.ctrlKey`。
 * 那不是 55 个快捷键，那是 **55 个事实源** ——
 *
 *   · 用户改了键，没有任何一处知道该跟着变
 *   · mac / win 的显示在各处各写一遍（`⌘` vs `Ctrl`）
 *   · 冲突无从检测（A 和 B 都认领了同一个键，谁也不知道）
 *
 * ⇒ 全部收敛到这一个文件。组件只消费，不自己算。
 *
 * ══════════════════════════════════════════════════════════════
 * 核心约定：存储写 `Mod`，显示才分平台
 * ══════════════════════════════════════════════════════════════
 *
 * ⚠️ **绝不能把 `⌘N` 存进配置** —— 那样换台机器（或用户在 mac 上装）就废了。
 *
 * ```
 * 存储：  "Mod+N"        ← 平台中立，一份配置全局通用
 *   mac  → "⌘N"
 *   win  → "Ctrl+N"
 * ```
 *
 * `Mod` 的语义 = **「这个平台的主修饰键」**：mac 是 Command，其他是 Control。
 * 这正是 VS Code / JetBrains / Tauri 的 `CmdOrCtrl` 用的同一个约定。
 */

/**
 * 平台的显示风格。`osName` 来自 `ipc.call("osInfo")` 的 `std::env::consts::OS`。
 *
 * `"unknown"` = **还没问出来**（启动早期 / `osInfo` IPC 失败）。
 *
 * ⚠️ 它必须**显式**出现在联合里，不能被 `(string & {})` 那个兜底分支吃掉 ——
 *    issue #741 之前默认值是 `"macos"`，Windows 上永远显示 `⌘`，而**没有任何报错**。
 *    现在默认 `"unknown"`，`matchesCombo` / `formatCombo` 里 `isMac` 都是 false
 *    ⇒ 落到「Ctrl 风格」，多数派优先（取舍见 `store.svelte.ts` 默认参数处）。
 */
export type Platform = "macos" | "windows" | "linux" | "unknown" | (string & {});

/**
 * 修饰键的**规范顺序**。
 *
 * ⚠️ 顺序必须是固定的：`Alt+Mod+K` 和 `Mod+Alt+K` 是**同一个键位**，
 * 如果比较字符串，它们会被判成两个不同的绑定 ⇒ 冲突检测失效。
 * ⇒ 解析时一律按这个顺序重排。
 */
const MOD_ORDER = ["Mod", "Ctrl", "Alt", "Shift"] as const;
type ModName = (typeof MOD_ORDER)[number];

/** 一个键位的结构化表示 */
export type Combo = {
  mod: boolean;
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
  /** 规范化后的主键，例如 `K` / `Enter` / `,` / `ArrowDown` */
  key: string;
};

/** keydown 事件里我们关心的字段（结构化，方便单测构造，不依赖真 DOM） */
export type KeyLike = {
  key: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
};

/**
 * 主键的**规范名**。
 *
 * 为什么要归一：不同浏览器 / 平台对同一物理键报的 `e.key` 不一样 ——
 * 单字符的 `e.key` 在按下 Shift 时是**大写**，方向键是 `ArrowDown` 而老代码可能写 `Down`。
 * 归一之后「用户存的」和「事件来的」才比得上。
 */
const KEY_ALIAS: Record<string, string> = {
  // 方向键：接受长短两种写法
  Up: "ArrowUp",
  Down: "ArrowDown",
  Left: "ArrowLeft",
  Right: "ArrowRight",
  // 空白 / 特殊
  " ": "Space",
  Spacebar: "Space",
  Esc: "Escape",
  Del: "Delete",
  // 小键盘回车之类的别名
  Return: "Enter",
};

/**
 * 把 `e.key` 归一成存储用的形式。
 *
 * - 单字符 ⇒ 转大写（`k` → `K`）—— 否则 Shift+K 和 K 会变成两个键
 * - 方向键 / 特殊键 ⇒ 用别名表统一
 */
export function normalizeKey(raw: string): string {
  if (KEY_ALIAS[raw]) return KEY_ALIAS[raw];
  // 单字符（含 , . / 这类符号）：统一大写。
  // ⚠️ 符号的大小写转换是幂等的（"," .toUpperCase() 还是 ","），所以安全。
  if (raw.length === 1) return raw.toUpperCase();
  return raw;
}

/**
 * 解析 `"Mod+Alt+K"` → 结构。
 *
 * ⚠️ 未知片段**不抛错**，而是当成主键保留 —— 存储可能被手改过，
 * 一个坏组合不该让整个设置页打不开（同 `parseSubmitMode` 的判据）。
 */
export function parseCombo(combo: string | null | undefined): Combo | null {
  if (!combo || !combo.trim()) return null;

  const parts = combo.split("+").map((p) => p.trim()).filter(Boolean);
  if (parts.length === 0) return null;

  const out: Combo = { mod: false, ctrl: false, alt: false, shift: false, key: "" };

  for (const p of parts) {
    // 大小写不敏感地认修饰键：`mod` / `Mod` / `MOD` 都行
    const low = p.toLowerCase();
    if (low === "mod" || low === "cmdorctrl") out.mod = true;
    else if (low === "ctrl" || low === "control") out.ctrl = true;
    else if (low === "alt" || low === "option") out.alt = true;
    else if (low === "shift") out.shift = true;
    else out.key = normalizeKey(p); // 主键（后面出现的覆盖前面，正常输入下不会有多个）
  }

  // 只有修饰键、没有主键 ⇒ 不是有效绑定
  if (!out.key) return null;
  return out;
}

/** 结构 → 规范字符串（修饰键按固定顺序，方便比较和去重） */
export function stringifyCombo(c: Combo): string {
  const parts: string[] = [];
  if (c.mod) parts.push("Mod");
  if (c.ctrl) parts.push("Ctrl");
  if (c.alt) parts.push("Alt");
  if (c.shift) parts.push("Shift");
  parts.push(c.key);
  return parts.join("+");
}

/**
 * 从 keydown 事件生成**配置用的**组合串（录键时用）。
 *
 * ⚠️ 关键判断：mac 上的 `metaKey` 归一成 `Mod`，**不是** `Meta` ——
 * 这样录出来的配置在 Windows 上依然有效（变成 Ctrl）。
 * 而 Windows 上的 `ctrlKey` 也归一成 `Mod`。
 * ⇒ 跨平台录键得到的是同一份配置。
 *
 * ⚠️ 于是 `Ctrl` 这个修饰在本项目里几乎用不到（因为 Mod 已吃掉 Ctrl）。
 *    留着它是为了将来可能需要「Ctrl 与 Mod 区分」的场景（mac 上 Ctrl 是独立键）。
 *
 * 返回 `null` 表示这次按键不适合当快捷键（只按了修饰键、或主键不可绑）。
 */
export function comboFromEvent(e: KeyLike, platform: Platform): string | null {
  // 只按了修饰键 ⇒ 等用户按主键，不生成
  if (["Meta", "Control", "Alt", "Shift"].includes(e.key)) return null;

  const isMac = platform === "macos";
  const parts: string[] = [];

  // 主修饰键：mac 认 meta，其余认 ctrl —— 都归一成 Mod
  if (isMac ? e.metaKey : e.ctrlKey) parts.push("Mod");
  // 非主修饰键：mac 上的 ctrl 是独立键，要单独记
  else if (isMac && e.ctrlKey) parts.push("Ctrl");
  // 反过来，win 上的 meta（Win 键）不当快捷键用 —— 它会被系统吃掉
  if (e.altKey) parts.push("Alt");
  if (e.shiftKey) parts.push("Shift");

  parts.push(normalizeKey(e.key));

  return parts.join("+");
}

/**
 * 这个 keydown 事件是不是**按下了**这个组合键？
 *
 * ⚠️ 判据要**严格**：`Mod+K` 只匹配「恰好 Mod+K」，
 * 不该被 `Mod+Shift+K` 也命中 —— 否则 Shift 组合会顺带触发非 Shift 的动作。
 *
 * ⚠️ 对 `Mod`：mac 上认 `metaKey`，其余认 `ctrlKey`。
 *    这里**不接受**「mac 上 ctrlKey 也算 Mod」—— 那会让 mac 的 Ctrl+K 误触发 Mod+K。
 */
export function matchesCombo(e: KeyLike, combo: Combo, platform: Platform): boolean {
  const isMac = platform === "macos";

  if (isMac) {
    // mac：Mod = ⌘(meta)，Ctrl 是**独立**修饰键，两者分别判定
    if (combo.mod !== e.metaKey) return false;
    if (combo.ctrl !== e.ctrlKey) return false;
  } else {
    /*
     * ⚠️ 非 mac：**Mod 和 Ctrl 是同一个物理键**（都落到 `e.ctrlKey`）。
     *
     * 这里踩过一次：先判 `combo.mod !== e.ctrlKey`，再判 `combo.ctrl !== e.ctrlKey`
     * ⇒ 配置写 `Mod+K`（combo.ctrl = false）遇到真事件 ctrlKey = true
     * ⇒ 第二次判定永远 false ⇒ **Windows 上所有 Mod 快捷键全部失效**。
     * 而 mac 上测不出来（那边 Mod 走 metaKey）。
     *
     * ⇒ 非 mac 上把两者合并成「要不要 Ctrl」这一个布尔。
     */
    const wantCtrl = combo.mod || combo.ctrl;
    if (wantCtrl !== e.ctrlKey) return false;
  }

  if (combo.alt !== e.altKey) return false;
  if (combo.shift !== e.shiftKey) return false;

  return normalizeKey(e.key) === combo.key;
}

// ══════════════════════════════════════════════════════════════
// 显示：存储层平台中立，这一层才分平台
// ══════════════════════════════════════════════════════════════

/**
 * mac 的符号。⚠️ 用的是**官方键帽符号**，不是文字缩写 ——
 * 用户扫一眼就该认出（跟系统菜单里的写法一致）。
 */
const MAC_SYMBOL: Record<ModName, string> = {
  Mod: "⌘",
  Ctrl: "⌃",
  Alt: "⌥",
  Shift: "⇧",
};

const WIN_WORD: Record<ModName, string> = {
  Mod: "Ctrl",
  Ctrl: "Ctrl",
  Alt: "Alt",
  Shift: "Shift",
};

/** 方向键：mac 用箭头符号，其他用词。⚠️ 第一版漏了这个，mac 上显示成 `⌘⌥DOWN`，不伦不类。 */
const MAC_ARROW: Record<string, string> = {
  ArrowUp: "↑",
  ArrowDown: "↓",
  ArrowLeft: "←",
  ArrowRight: "→",
};
const WIN_ARROW: Record<string, string> = {
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
};

/** 特殊键在两种平台下的写法（mac 习惯用符号 / 缩写，win 用词） */
const MAC_SPECIAL: Record<string, string> = {
  Enter: "↩",
  Escape: "⎋",
  Space: "␣",
  Delete: "⌫",
  Tab: "⇥",
  Backspace: "⌫",
};
const WIN_SPECIAL: Record<string, string> = {
  Enter: "Enter",
  Escape: "Esc",
  Space: "Space",
  Delete: "Del",
  Tab: "Tab",
  Backspace: "Backspace",
};

/**
 * 把配置里的组合串格式化成**给人看**的键位文本。
 *
 * ```
 * formatCombo("Mod+Alt+K", "macos")   → "⌘⌥K"
 * formatCombo("Mod+Alt+K", "windows") → "Ctrl+Alt+K"
 * ```
 *
 * ⚠️ 空 / 无效组合返回空串（调用方据此决定隐藏提示），**不返回 "无"** ——
 * 「没有绑定」这件事该由界面表达（比如灰色斜体的「未绑定」），不该由这个函数编。
 */
export function formatCombo(combo: string | null | undefined, platform: Platform): string {
  const c = parseCombo(combo);
  if (!c) return "";

  const isMac = platform === "macos";
  const modMap = isMac ? MAC_SYMBOL : WIN_WORD;
  const arrowMap = isMac ? MAC_ARROW : WIN_ARROW;
  const specialMap = isMac ? MAC_SPECIAL : WIN_SPECIAL;

  const mods: string[] = [];
  if (c.mod) mods.push(modMap.Mod);
  if (c.ctrl) mods.push(modMap.Ctrl);
  if (c.alt) mods.push(modMap.Alt);
  if (c.shift) mods.push(modMap.Shift);

  const keyText = arrowMap[c.key] ?? specialMap[c.key] ?? c.key;

  // mac：符号连着写（⌘⌥K）；win：用 + 分隔（Ctrl+Alt+K）
  return isMac ? mods.join("") + keyText : [...mods, keyText].join("+");
}

// ══════════════════════════════════════════════════════════════
// 冲突检测
// ══════════════════════════════════════════════════════════════

/**
 * 找出**绑到同一个键位**的命令。
 *
 * 返回 `Map<规范组合串, 命令 id 数组>`，只包含**冲突的**（数组长度 > 1）。
 *
 * ⚠️ 判据：**冲突必须让用户当场看见，不能静默让后者赢** ——
 * 静默覆盖的症状是用户觉得「我明明设了啊」，而且无从排查。
 *
 * ⚠️ 空值 / 无效组合不参与检测（「未绑定」的多个命令不算冲突）。
 */
export function findConflicts(
  bindings: Record<string, string | null | undefined>,
): Map<string, string[]> {
  const seen = new Map<string, string[]>();

  for (const [id, combo] of Object.entries(bindings)) {
    const c = parseCombo(combo);
    if (!c) continue; // 未绑定，跳过
    const norm = stringifyCombo(c);
    const list = seen.get(norm);
    if (list) list.push(id);
    else seen.set(norm, [id]);
  }

  const conflicts = new Map<string, string[]>();
  for (const [combo, ids] of seen) {
    if (ids.length > 1) conflicts.set(combo, ids);
  }
  return conflicts;
}

/**
 * 某个命令的键位**冲突对象**（给界面显示「与「停止生成」重复」用）。
 * 没有冲突返回 `null`。
 */
export function conflictOf(
  id: string,
  bindings: Record<string, string | null | undefined>,
): { combo: string; others: string[] } | null {
  const mine = parseCombo(bindings[id]);
  if (!mine) return null;
  const norm = stringifyCombo(mine);

  const others = Object.keys(bindings).filter((k) => {
    if (k === id) return false;
    const c = parseCombo(bindings[k]);
    return c != null && stringifyCombo(c) === norm;
  });

  if (others.length === 0) return null;
  return { combo: norm, others };
}

// ══════════════════════════════════════════════════════════════
// 输入框判定（裸键不劫持）
// ══════════════════════════════════════════════════════════════

/**
 * 焦点是不是在**文本输入区域**里？
 *
 * 这决定「裸键要不要让路」：
 * ```
 * 焦点在输入框  按 n  → 应该打出字母 n，不能触发「新会话」
 * 焦点在输入框  Mod+N → 仍然触发（有修饰键 = 明确意图）
 * 焦点在别处    按 n  → 看绑定，可以触发单键快捷键
 * ```
 *
 * ⚠️ 这也是 VS Code 的行为，不是我们发明的。
 *
 * ⚠️ 必须连 `contentEditable` 一起判 —— ProseMirror（rich 内核）的编辑区
 * 就是个 `contenteditable` div，不算 `input` / `textarea`。
 * 漏了它 ⇒ **rich 输入框里打字的 `n` 会触发快捷键**（而 plain 内核不会）——
 * 两个输入框行为不一致，且只有 rich 那个出问题。
 */
export function isTextInput(el: Element | null): boolean {
  if (!el) return false;
  const tag = el.tagName;
  if (tag === "INPUT" || tag === "TEXTAREA") return true;
  // contenteditable 有三种写法：属性 = "" / "true" / "plaintext-only"
  const ce = (el as HTMLElement).isContentEditable;
  if (ce) return true;
  const attr = el.getAttribute?.("contenteditable");
  return attr === "" || attr === "true" || attr === "plaintext-only";
}

/**
 * 这次按键该不该被快捷键系统接管。
 *
 * 规则：**带修饰键 ⇒ 接管；裸键且焦点在输入框 ⇒ 让路**。
 */
export function shouldHandle(e: KeyLike, combo: Combo, activeEl: Element | null): boolean {
  const hasModifier = combo.mod || combo.ctrl || combo.alt || combo.shift;
  if (hasModifier) return true;

  // 裸键：在输入框里就让路，让用户正常打字
  if (!combo.key.startsWith("Arrow") && isTextInput(activeEl)) return false;
  // ⚠️ 方向键例外：输入框里方向键是移光标，也应该让路
  if (combo.key.startsWith("Arrow") && isTextInput(activeEl)) return false;

  return true;
}
