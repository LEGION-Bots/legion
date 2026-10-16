import { mount } from "svelte";
import "./app.css";
import App from "./App.svelte";
import { initLocale } from "$lib/i18n/index.svelte";
import { initTheme } from "$lib/theme/theme.svelte";

// ⭐ 语言：**默认跟随系统**（第一版没有切换入口 —— 设置工作台还没做）
//
// 来源优先级（见 i18n/index.svelte.ts）：用户显式选择 > 系统语言 > 兜底 zh。
// 系统语言用 `navigator.language`（BCP-47）。Tauri 的 WKWebView 里它反映
// macOS 的语言设置 —— ⚠️ 这一条是**分析未实测**（快通道浏览器里成立；
// 慢通道真窗口待验证）。若需要更精确（如区分 zh-Hans / zh-Hant），
// 换成 `@tauri-apps/plugin-os` 的 `locale()`，传进 initLocale 即可。
initLocale();

// ⭐ 主题：mount **之前**把存的主题落到 DOM —— 免得先闪一下默认主题再变
// （跟上面 initLocale 同一个位置、同一个理由）
initTheme();

const app = mount(App, {
  target: document.getElementById("app")!,
});

export default app;
