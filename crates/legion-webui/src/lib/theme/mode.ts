/**
 * 主题模式的**纯逻辑** —— 不碰 DOM、不碰存储，所以能单测（AGENTS.md §2.3）。
 *
 * ## 三态怎么落到 CSS（机制）
 *
 * 项目里主题靠 `app.css` 的 `light-dark(浅, 深)` **一个变量表达两套值**，
 * 切主题**只改 `color-scheme` 一个属性**（见 `app.css` 文件头）。
 *
 * | 模式 | `data-theme` | `color-scheme` | 结果 |
 * |---|---|---|---|
 * | `auto`  | ⭐ **不设**（删掉属性） | `:root` 的 `light dark` | **跟随系统** |
 * | `light` | `"light"` | `light` | 强制浅色 |
 * | `dark`  | `"dark"` | `dark` | 强制深色 |
 *
 * ⚠️ **`auto` 靠"不设属性"实现**（不是设成 `auto`）—— 因为
 * `app.css` 的 `:root` 是 `color-scheme: light dark`（跟随系统），
 * 一旦设了 `[data-theme]` 就把它覆盖死了。⇒ **删属性 = 交还给系统**。
 */

/** 主题模式（三态） */
export type ThemeMode = "auto" | "light" | "dark";

/** 全部模式 —— 顺序 = 界面上的排列顺序（自动 / 浅色 / 深色） */
export const THEME_MODES: readonly ThemeMode[] = ["auto", "light", "dark"];

/** 存储键（localStorage） */
export const THEME_KEY = "legion.theme";

/**
 * 模式 → `data-theme` 属性该是什么。
 *
 * ⚠️ `auto` 返回 `null`（= **删掉属性**），不是字符串 `"auto"` —— 见文件头。
 */
export function attrFor(mode: ThemeMode): string | null {
  return mode === "auto" ? null : mode;
}

/**
 * 从存储里读出来的原始值 → 合法模式。
 *
 * ⚠️ **任何不认识的值都归到 `auto`**（含 `null` / 空串 / 被手改坏的值）——
 * 宁可跟随系统，也不要卡在一个无效状态上。
 */
export function parseMode(raw: string | null | undefined): ThemeMode {
  return THEME_MODES.includes(raw as ThemeMode) ? (raw as ThemeMode) : "auto";
}

/** 一个「能被设属性」的根元素（抽出来是为了可单测，不必真 DOM） */
export type ThemeRoot = {
  setAttribute(name: string, value: string): void;
  removeAttribute(name: string): void;
  getAttribute(name: string): string | null;
};

/**
 * 把模式应用到根元素。**幂等**（重复调同 mode 结果一致）。
 *
 * `auto` ⇒ 删属性（交还系统）；其余 ⇒ 设 `data-theme`。
 */
export function applyMode(root: ThemeRoot, mode: ThemeMode): void {
  const attr = attrFor(mode);
  if (attr === null) root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", attr);
}
