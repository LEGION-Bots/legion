/**
 * ⭐ **语法高亮的唯一一份语言注册表**（2026-11-28，#918 的老毛病换了个地方）。
 *
 * ## 为什么单独一个文件
 *
 * 在这之前注册表长在 `markdown/render-bubble.ts` 里（聊天气泡 / 文档 md 用它）。
 * 代码视图（`CodeView.svelte`）也要同一批语言 —— 如果各写一份，
 * 表现是「**同一段 Rust 在 md 代码块里有色、在代码视图里没色**」，
 * 不报错、不崩、测试全绿。那正是「同一件事的第二份实现」。
 *
 * | 谁 | 用它干什么 |
 * |---|---|
 * | `markdown/render-bubble.ts` | md 里的 ` ```lang ` 代码块 |
 * | `components/CodeView.svelte` | 整份源码文件 |
 *
 * ## ⚠️ 只注册认识的语言，不整包引
 *
 * 整包 `highlight.js` 是 386 种语言 / 近 1MB。白名单在这里，
 * 没注册的语言**走降级**（转义后原样输出），不报错、内容不丢。
 *
 * 加一门语言 = ① 这里一行 import + 一行 register
 *              ② `scripts/check-hljs-coverage.mjs` 加样本（否则配色漏了没人知道）
 *
 * ⚠️ 这两个地方**必须一起改**：那个脚本拿样本跑一遍 hljs，把产出的 class
 * 跟 `bubble.css` 对差集 —— 漏一个 class 的表现是「某个 token 静默退成正文色」。
 */
import hljs from "highlight.js/lib/core";

import bash from "highlight.js/lib/languages/bash";
import c from "highlight.js/lib/languages/c";
import cpp from "highlight.js/lib/languages/cpp";
import css from "highlight.js/lib/languages/css";
import diff from "highlight.js/lib/languages/diff";
import go from "highlight.js/lib/languages/go";
import ini from "highlight.js/lib/languages/ini";
import java from "highlight.js/lib/languages/java";
import javascript from "highlight.js/lib/languages/javascript";
import json from "highlight.js/lib/languages/json";
import kotlin from "highlight.js/lib/languages/kotlin";
import markdown from "highlight.js/lib/languages/markdown";
import python from "highlight.js/lib/languages/python";
import rust from "highlight.js/lib/languages/rust";
import sql from "highlight.js/lib/languages/sql";
import swift from "highlight.js/lib/languages/swift";
import typescript from "highlight.js/lib/languages/typescript";
import xml from "highlight.js/lib/languages/xml"; // html / svelte / vue 也走它
import yaml from "highlight.js/lib/languages/yaml";

/**
 * ⭐ 语言别名 —— 把用户/后缀写的名字归一到 **hljs 的注册名（小写）**。
 *
 * ## ⚠️ 为什么 hljs 自己能认，还要这张表
 *
 * 两个理由，都是实测 + 有测试钉着的：
 *
 * ① **写进 HTML 的 `language-xxx` class 要是规范名**。
 *    `getLanguage("ts").name` 返回的是 `"TypeScript"` —— 带大写、带空格，
 *    不能直接当 class/选择器用。`render-bubble.test.ts` 钉着 ```ts 必须产出
 *    `language-typescript`（归一之前是 `language-ts`，两段代码同一个语言却是
 *    两个 class，CSS 只认其中一个）。
 *
 * ② `getLanguage` 认它不代表我们的代码路径都走得到它 —— 表在这里，就不需要
 *    任何调用方知道「哪些名字 hljs 自带别名」。
 *
 * ## ⚠️ 不过度映射
 *
 * `cs` / `rb` / `php` / `lua` / `scss` / `fish` 这类**故意不映射**：
 * 我们没注册那几门语言，硬映射到别的语言只会画成**错的**颜色，
 * 不如不着色（`CodeView` 会明说「这个文件类型暂未支持语法高亮」）。
 */
export const LANG_ALIASES: Record<string, string> = {
  ts: "typescript",
  tsx: "typescript",
  js: "javascript",
  jsx: "javascript",
  sh: "bash",
  shell: "bash",
  zsh: "bash",
  py: "python",
  rs: "rust",
  yml: "yaml",
  md: "markdown",
  toml: "ini",
  html: "xml",
  vue: "xml",
  svelte: "xml",
  golang: "go",
  kt: "kotlin",
  conf: "ini",
  cfg: "ini",
};

/**
 * 注册（模块加载时就跑）。
 *
 * ⚠️ 有副作用，但这是**故意的**：让「忘了注册」在结构上不可能发生 ——
 * import 这个模块就必然注册过。改成导出一个 `register()` 让人手动调，
 * 第一个忘掉调用的地方就会静默失去高亮。
 */
function registerLanguages(): void {
  const langs: [string, typeof typescript][] = [
    ["bash", bash],
    ["c", c],
    ["cpp", cpp],
    ["css", css],
    ["diff", diff],
    ["go", go],
    ["ini", ini],
    ["java", java],
    ["javascript", javascript],
    ["json", json],
    ["kotlin", kotlin],
    ["markdown", markdown],
    ["python", python],
    ["rust", rust],
    ["sql", sql],
    ["swift", swift],
    ["typescript", typescript],
    ["xml", xml],
    ["yaml", yaml],
  ];
  for (const [name, def] of langs) hljs.registerLanguage(name, def);
}

registerLanguages();

/**
 * 把用户写的语言名归一到 hljs 的注册名（**不校验注没注册**）。
 *
 * 不认识的原样返回 —— 调用方拿它拼 `language-xxx` class（CSS 的语言标签要读它），
 * 也可能拿它去 `getLanguage` 然后失败、走降级。
 */
export function languageFor(raw: string | undefined | null): string {
  const key = raw?.trim().toLowerCase() ?? "";
  if (!key) return "";
  return LANG_ALIASES[key] ?? key;
}

/**
 * 高亮一段代码，返回**可以塞进 `{@html}` 的 HTML**。
 *
 * `null` = 该走降级路径（语言不认识 / 没写语言 / 高亮抛错）。
 *
 * ## ⚠️ 降级路径比高亮路径更重要
 *
 * 绝不能让代码块消失或变成空白 —— 那是丢用户内容。
 * 调用方拿到 `null` 之后必须**自己转义输出**（`hljs` 返回的那份是它自己转义好的，
 * 原文那份不是）。
 */
export function highlightToHtml(text: string, language: string): string | null {
  if (!language || !hljs.getLanguage(language)) return null;
  try {
    // 半截代码 / 语法没写完不能炸（agent 的输出经常不完整）
    return hljs.highlight(text, { language, ignoreIllegals: true }).value;
  } catch {
    return null;
  }
}

/** 这门语言着色认不认识（给「要不要提示用户」这类判断用）。 */
export function isKnownLanguage(language: string): boolean {
  return !!language && !!hljs.getLanguage(language);
}

/**
 * 路径的后缀（小写、不带点）；没后缀 = 空串。
 *
 * ⚠️ 只按分隔符切，不猜内容：`Makefile` / `.gitignore` 这类没后缀的
 * 一律空串 ⇒ 不着色（但行号、等宽照常）。
 * ⚠️ 反斜杠一起认 —— Windows 路径也得能算（跟 `DocApp` 的 `baseName` 同一个口径）。
 */
export function extensionOf(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  // `dot <= 0` 同时排除「没有点」和「.gitignore 这种以点开头的隐藏文件」
  if (dot <= 0) return "";
  return name.slice(dot + 1).toLowerCase();
}

/**
 * 这份文件用哪种语言着色。空串 = 认不出来 ⇒ 调用方走「不着色但照常显示」。
 *
 * ⚠️ **不查「注没注册」**：那是 `highlightToHtml` 的事。分开的意思是——
 * 「这是什么语言」和「我们能不能给它着色」是两个问题，混在一起会变成
 * 「没注册的语言 ⇒ 当成未知文件 ⇒ 连行号都没了」，那才是真的降级过头。
 */
export function languageOfPath(path: string): string {
  return languageFor(extensionOf(path));
}
