/**
 * i18n 入口 —— 当前语言 + 消息表。
 *
 * ## 用法
 *
 * ```svelte
 * <script>import { t } from "$lib/i18n";</script>
 * <h1>{t().nav.tools}</h1>          <!-- 模板：响应式，切语言自动更新 -->
 * ```
 * ```ts
 * import { t } from "$lib/i18n";
 * say(t().workbench.claimedBy(name));   <!-- 普通 .ts：读当前值（一次性消息，不需响应式） -->
 * ```
 *
 * ## 为什么 `t` 能两用（关键）
 *
 * `t()` 返回 `TABLES[current]`，而 `current` 是**模块级 runes**：
 *   - 组件里读它 → 处在 effect 上下文 ⇒ **建立依赖**，切语言自动重渲染
 *   - 普通 `.ts` 里读它 → 只是**读当前值**（不建依赖）⇒ 正好适合一次性的运行时消息
 * 所以同一个 `t`，模板要响应式就有、命令式要快照就有，不用两套 API。
 *
 * ⚠️ **导出的是函数不是对象**：Svelte 5 编译器禁止从模块导出 `$derived`
 * （实测报错：`Cannot export derived state from a module. To expose the current
 * derived value, export a function returning its value`）。
 *
 * ## 语言从哪来（三态，不是两态）
 *
 * | `language` 里存的 | 表现 |
 * |---|---|
 * | `"system"` | 跟随系统（`navigator.language`）|
 * | `"zh"` / `"en"` | 强制该语言 |
 *
 * ⚠️⚠️ **「跟随系统」必须是一个能存住的值**（#859）。
 * 改之前用「localStorage 没值 = 跟随系统」表达 system —— 那个设计有个硬坑：
 * 用户一旦显式选了 `zh`，就**再也回不到「跟随系统」**了，因为没有任何值
 * 能表示「我想跟着系统走」。判据：**三态是三个状态，不是「有值 / 没值」**。
 *
 * ## 为什么不存 localStorage 了（#859）
 *
 * 硬理由不是洁癖：**感知在 Rust 侧，读不到 webview 的 localStorage**，
 * 而语言要注入感知（`sensing` 的 `language` 字段）。同一个值存两个地方
 * ⇒ 两套真相，早晚不一致。现在统一在 `~/.legion/preferences.json`，
 * 读写在同目录的 `locale-prefs.svelte.ts`。
 *
 * 实测：搬之前 `setLocale()` **零消费者**、`legion.locale` 这个键全仓
 * 只有定义处一行引用（`grep -F` 固定串确认）⇒ 线上不存在已存的值，
 * **不需要迁移逻辑**。
 */

import { en } from "./messages/en";
import { zh, type Messages } from "./messages/zh";

/** 语言表。**新增语言：这里加一行 + 建 `messages/<locale>.ts`**（TS 会强制同形状） */
const TABLES = { zh, en };

export type Locale = keyof typeof TABLES;

/** 支持的语言列表（顺序 = 表里的定义顺序） */
export const LOCALES = Object.keys(TABLES) as Locale[];

export { type Messages };

/**
 * `"跟随系统"` 的哨兵值。
 *
 * ⚠️ 它必须能被**存下来**（写进 `preferences.json` 的 `language`）。
 * 用「字段缺失」表达跟随系统会把「从没设过」和「我要跟着系统」混成一件事。
 */
export const LOCALE_SYSTEM = "system";

/** 用户的选择：三态。 */
export type LocaleChoice = Locale | typeof LOCALE_SYSTEM;

/** 系统语言我们不支持时的兜底。⚠️ 改它 = 改所有新用户的第一印象。 */
const FALLBACK: Locale = "zh";

/** 用户的选择（三态） */
let choice = $state<LocaleChoice>(LOCALE_SYSTEM);

/**
 * 系统语言（解析后的，`null` = 系统语言我们不支持）。
 *
 * ⚠️ **必须单独存一份**，不能只靠 `current` 反推。
 * 理由（真机抓到的 bug）：设置页要把「跟随系统」那一项显示成
 * 「当前：中文」，问的是「**如果我选跟随系统**，会是什么」。
 * 这个答案取决于**系统语言**，不取决于用户当前选了什么。
 *
 * 曾经用 `getLocale()`（当前生效语言）去填那个位置 —— 在选中项恰好是
 * `system` 时两个值重合、看着是对的；一旦用户显式选了 `en`，
 * 「跟随系统」那行就会写成当前的英文（错）。
 */
let system = $state<Locale | null>(null);

/**
 * 解析后的当前语言。
 *
 * ⚠️⚠️ **模块 import 期不读宿主语言**（2026-11-22，CI 实锤的教训）。
 *
 * 中间有一版写成 `system = systemLocale(); current = resolve(choice, system);`
 * 放在模块顶层 —— 本地 1735 条全绿，CI 上 8 条红。原因：
 *
 *   - Node 的 `navigator.language` 是**跑测机器**的语言。
 *     本机 `zh-CN` ⇒ 默认解析成中文 ⇒ 断言中文的测试全过；
 *     CI 容器 `en-US` ⇒ 默认解析成英文 ⇒ 同一条测试全红。
 *   - 于是**整套测试的成败取决于跑测机器的系统语言** ——
 *     这不是「CI 环境不同」，是把宿主的全局状态混进了模块加载。
 *
 * 判据：**模块默认值必须是确定的**。宿主语言只在 `bootstrap()` 里读一次
 * （`main.ts` 的 `await getLocalePrefs().load()`，**在 `mount` 之前**），
 * 所以真机上仍然没有「中文 → 英文」的闪烁。
 *
 * ⇒ import 到的 `t()` 在 bootstrap 之前固定是兜底 `zh`；
 *   SSR / 探针 / 测试都拿到同一个确定值，不随机器变。
 */
let current = $state<Locale>(FALLBACK);

/** 取当前消息表。模板里 `{t().nav.tools}` —— 切语言自动更新。 */
export function t(): Messages {
  return TABLES[current];
}

/** 解析后的当前语言。 */
export function getLocale(): Locale {
  return current;
}

/** 用户的选择（三态：`"system"` / `"zh"` / `"en"`）。 */
export function getLocaleChoice(): LocaleChoice {
  return choice;
}

/**
 * ⭐ 「**如果**选跟随系统，现在会是什么语言」。
 *
 * 这是设置页「跟随系统」那一项要显示的答案 —— 它问的是**假设**，
 * 与用户当前选了什么无关。别拿 `getLocale()`（当前生效）去填那个位置：
 * 用户选了 `en` 时两个值不同，会写出一句错的。
 */
export function getSystemResolved(): Locale {
  return resolve(LOCALE_SYSTEM, system);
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
 * 系统语言（解析后的）。匹配不上 ⇒ `null`（调用方自己决定兜底）。
 *
 * @param tag 显式传入的标签（测试 / 将来换成 `@tauri-apps/plugin-os` 时用）。
 *            缺省读 `navigator.language` —— 在 Tauri 的 webview 里它反映系统语言。
 */
export function systemLocale(tag?: string | null): Locale | null {
  if (tag !== undefined) return matchLocale(tag);
  return typeof navigator === "undefined" ? null : matchLocale(navigator.language);
}

/**
 * ⭐ **纯函数**：三态 → 实际语言。无副作用，好测。
 *
 * @param system 系统语言；`null` = 系统语言我们不支持 ⇒ 用兜底。
 */
export function resolve(c: LocaleChoice, system: Locale | null): Locale {
  return c === LOCALE_SYSTEM ? (system ?? FALLBACK) : c;
}

/**
 * 规范化外部来的值（`preferences.json` 里的 `language`）。
 *
 * | 输入 | 输出 | 为什么 |
 * |---|---|---|
 * | `undefined` / `null` / 非字符串 | `"system"` | 用户没设过 ⇒ 跟随系统 |
 * | `"system"` | `"system"` | |
 * | `"zh"` / `"en-US"` / `"zh-Hans-CN"` | `"zh"` / `"en"` | 按基语言匹配 |
 * | 我们不支持的语言（`"ja"`） | `"system"` | ⚠️ 见下 |
 *
 * ⚠️ **不支持的语言归 `"system"`，不是原样保留** —— 前端的 `TABLES` 里没有它，
 * 保留下来只会让界面进未知状态。代价要说清：Rust 侧是**保真**存的
 * （`normalize_language` 不裁不支持的语言），所以用户手写 `"ja"` 再改任何
 * 别的偏好触发整份回写时，它会变成 `"system"`。这个损失是自洽的 ——
 * 界面上那个选择本来就等于「跟随系统」（系统是 ja 时兜底中文）。
 */
export function normalizeLocaleChoice(raw: unknown): LocaleChoice {
  if (typeof raw !== "string") return LOCALE_SYSTEM;
  const v = raw.trim();
  if (v === LOCALE_SYSTEM) return LOCALE_SYSTEM;
  return matchLocale(v) ?? LOCALE_SYSTEM;
}

/**
 * 应用一个选择（只改内存 + 触发响应式）。返回解析后的语言。
 *
 * ⚠️ 这里**不落盘** —— 落盘是 `locale-prefs.svelte.ts` 的事。
 * 判据：读一个值不该顺手写文件。
 */
export function applyLocaleChoice(c: LocaleChoice, systemTag?: string | null): Locale {
  choice = c;
  // ⚠️ 无条件刷新 system —— 否则先设了一次系统标签、再切几次语言，
  //    `getSystemResolved()` 会停在第一次那个快照上。
  //    `undefined` = 读 navigator（真环境），`null` = 明确没有。
  // ⚠️ 这里**必须**处理 `undefined`：模块 import 期不再读宿主语言了，
  //    所以 `load()`（不带 tag）是生产环境唯一读 navigator 的地方。
  //    写成 `if (systemTag !== undefined)` 会让它永远停在 null ⇒
  //    英文系统的用户被钉在中文（真机上就是「跟随系统」不生效）。
  system = systemLocale(systemTag);
  current = resolve(c, system);
  return current;
}
