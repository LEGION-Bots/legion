/**
 * i18n 入口 —— 当前语言 + 消息表。
 *
 * ## 用法
 *
 * ```svelte
 * <script>import { t } from "$lib/i18n";</script>
 * <h1>{t.nav.tools}</h1>          <!-- 模板：响应式，切语言自动更新 -->
 * ```
 * ```ts
 * import { t } from "$lib/i18n";
 * say(t.workbench.claimedBy(name));   <!-- 普通 .ts：读当前值（一次性消息，不需响应式） -->
 * ```
 *
 * ## 为什么 `t` 能两用（关键）
 *
 * `t = $derived(TABLES[current])` 是**模块级 runes**：
 *   - 组件里读它 → 处在 effect 上下文 ⇒ **建立依赖**，切语言自动重渲染
 *   - 普通 `.ts` 里读它 → 只是**读当前值**（不建依赖）⇒ 正好适合一次性的运行时消息
 * 所以同一个 `t`，模板要响应式就有、命令式要快照就有，不用两套 API。
 *
 * ## 语言从哪来（优先级）
 *
 *   ① 用户显式选择（localStorage 持久化）
 *   ② 系统语言（`navigator.language`，BCP-47；WKWebView 里就是 macOS 的语言设置）
 *   ③ 兜底 `zh`
 *
 * ⚠️ 不急着上 `@tauri-apps/plugin-os`：`navigator.language` 在 Tauri 的 webview 里
 * **本来就反映系统语言**。真有精度需要（比如要区分 `zh-Hans` / `zh-Hant`）再换——
 * 判据同「先问端口，别急着造」。
 */

import { en } from "./messages/en";
import { zh, type Messages } from "./messages/zh";

/** 语言表。**新增语言：这里加一行 + 建 `messages/<locale>.ts`**（TS 会强制同形状） */
const TABLES = { zh, en };

export type Locale = keyof typeof TABLES;

/** 支持的语言列表（顺序 = 表里的定义顺序） */
export const LOCALES = Object.keys(TABLES) as Locale[];

export { type Messages };

const STORAGE_KEY = "legion.locale";
const FALLBACK: Locale = "zh";

/** 当前语言 —— 模块级 `$state`（可导出，导出的对象是响应式的） */
let current = $state<Locale>(FALLBACK);

/**
 * ⭐ 取当前消息表。模板里 `{t().nav.tools}` —— 切语言自动更新。
 *
 * ⚠️ **为什么是函数不是对象**：Svelte 5 编译器禁止从模块导出 `$derived`
 * （实测报错：`Cannot export derived state from a module. To expose the current
 * derived value, export a function returning its value`）—— 官方给出的答案
 * 就是「导出返回它的函数」。
 *
 * 为什么这样仍然响应式：调用发生在**消费端的响应式上下文**里（组件渲染 effect，
 * 或 `$derived`/`$effect`），函数体同步读 `current`（`$state`）⇒ 依赖被记录。
 * 普通 `.ts` 里调用则只是读当前值（不建依赖）—— 正好适合一次性的运行时消息。
 */
export function t(): Messages {
  return TABLES[current];
}

export function getLocale(): Locale {
  return current;
}

export function setLocale(locale: Locale): void {
  current = locale;
  try {
    localStorage.setItem(STORAGE_KEY, locale);
  } catch {
    /* 隐私模式 / 无 storage：忽略，不崩 */
  }
}

/**
 * 把 BCP-47 标签匹配到我们支持的语言。
 * `zh-Hans-CN` → `zh`；`en-US` → `en`；`fr` → null（不支持）
 */
export function matchLocale(tag: string | null | undefined): Locale | null {
  if (!tag) return null;
  const base = tag.toLowerCase().split("-")[0];
  return LOCALES.find((l) => l === base) ?? null;
}

/**
 * 初始化语言（App 启动时调一次）。
 *
 * @param systemTag 系统语言标签。缺省用 `navigator.language`；
 *                  Tauri 侧将来若要更精确，可传 `await pluginOs.locale()`。
 */
export function initLocale(systemTag?: string | null): Locale {
  let stored: string | null = null;
  try {
    stored = localStorage.getItem(STORAGE_KEY);
  } catch {
    /* 忽略 */
  }
  const tag =
    systemTag !== undefined
      ? systemTag
      : typeof navigator === "undefined"
        ? null
        : navigator.language;

  const picked = matchLocale(stored) ?? matchLocale(tag) ?? FALLBACK;
  current = picked;
  return picked;
}
