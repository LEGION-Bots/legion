import { mount } from "svelte";
import "./app.css";
import App from "./App.svelte";
import ViewerApp from "./ViewerApp.svelte";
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

/**
 * ⭐ **两个入口，按 URL 分**。
 *
 * | 环境 | URL | 挂哪个 |
 * |---|---|---|
 * | Tauri 主窗口 | `tauri://localhost/` | `App`（侧栏 + 聊天 + …） |
 * | **外部 viewer** | `/doc?file=…&token=…` | `ViewerApp`（**只有文档**） |
 * | `npm run dev` | `localhost:1420/` | `App`（快通道，mock 数据） |
 *
 * 判据：外部窗口里**不该出现侧栏/聊天** —— 用户要的是看这份文档。
 *
 * ⚠️ 为什么在这里分而不是在 `App.svelte` 里 `{#if}`：
 * 在 App 里判断的话，那堆 store / 事件接线（`wireEvents` / `registerDemoServers`）
 * 会照跑一遍 —— 外部 viewer 里全是无用的初始化和副作用。
 */
const isViewer = window.location.pathname === "/doc";

const app = mount(isViewer ? ViewerApp : App, {
  target: document.getElementById("app")!,
});

export default app;
