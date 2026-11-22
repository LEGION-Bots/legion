/**
 * #859 语言卡查证入口 —— 在**真浏览器**里渲染真的 `AppearanceSection`。
 *
 * 参数：
 * - `locale`：`system` / `zh` / `en`
 * - `sys`：系统语言标签（模拟不同机器），只影响「跟随系统」的解析结果
 *
 * ```
 * /appearance-probe.html?locale=system&sys=zh-CN
 * /appearance-probe.html?locale=system&sys=fr-FR   ← 兜底那条路
 * /appearance-probe.html?locale=en&sys=zh-CN       ← 英文界面
 * ```
 *
 * ## 为什么不用 SSR 测就够了（`AppearanceSection.test.ts` 已有 7 条）
 *
 * SSR 证明的是「HTML 里有那几个属性」。它证明不了**看起来对不对** ——
 * 卡片有没有挤成一坨、三列有没有溢出、文字有没有被切。
 * 那类问题 typecheck / 单测 / SSR 全绿时都看不见。
 *
 * ⚠️ 注意 `initTheme()` 没调 —— 主题不设 `data-theme` 时 `light-dark()`
 * 按 `color-scheme` 走。探针只想看布局，不想让主题成为变量。
 */

import { mount } from "svelte";
import AppearanceSection from "./lib/components/settings/AppearanceSection.svelte";
import { applyLocaleChoice, type LocaleChoice } from "./lib/i18n/index.svelte";

const q = new URLSearchParams(location.search);
const locale = (q.get("locale") ?? "system") as LocaleChoice;
const sys = q.get("sys"); // undefined ⇒ 读 navigator（真机器语言）

applyLocaleChoice(locale, sys);

const target = document.getElementById("app");
// i18n-exempt: 探针页的开发者异常，只在控制台看，不上屏
if (!target) throw new Error("探针页缺 #app 容器");

mount(AppearanceSection, { target });
