import { mount } from "svelte";
import "./app.css";
// ⚠️ **必须排在 app.css 之后**：utilities 层要能盖住组件的 scoped 样式（#386 Phase 1）。
//    （@theme 的变量不会反过来覆盖 app.css —— 那是 unlayered > layered 的规则，见该文件头）
import "./tailwind.css";
import App from "./App.svelte";
import ViewerApp from "./ViewerApp.svelte";
import { initLocale } from "$lib/i18n/index.svelte";
import { initTheme } from "$lib/theme/theme.svelte";
import { installLogger } from "$lib/logger";

// ⭐ **日志最早装** —— 装晚了，启动阶段的错误就漏了。
//
// 做两件事：① 重写 console.error/warn 顺手落盘 ② 接 `error` / `unhandledrejection`
// 两个全局钩子（后者才是前端真崩的主要来源）。
//
// ⚠️ 前端只做「尽力而为」：IPC 异步 ⇒ 崩的那一瞬途中的日志会丢，
//    而且 Tauri 捕获不到 WebView2 渲染进程崩溃。**有比没有强**（2026-10-19 煊定）。
//    真正的兜底是后端的 session 哨兵（有 start 无 end ⇒ 上次异常退出）。
installLogger();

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

/**
 * ⭐ 两个 **只在 dev 模式存在**的试穿页（2026-11-11）
 *
 * | 路径 | 文件 | 看什么 |
 * |---|---|---|
 * | `/demo` | `DemoShadcn.svelte` | shadcn 拼出 legion 全界面的样子 |
 * | `/demo-sidebar` | `DemoSidebarSettings.svelte` | 用 shadcn `sidebar` 重做设置面板左栏 |
 *
 * ⚠️ 用 `import.meta.env.DEV` 包起来而不是直接挂：
 *    · 静态 import 会进依赖图（除非 tree-shake 掉）
 *    · prod 里访问拿到空白页比拿到能用的 demo 更糟 ——
 *      前者是 bug，后者是信息泄露（把内部试验田暴露给用户）
 *
 * ⇒ dev 下动态 import（不污染启动路径），prod 下回落到 App。
 *
 * 🗑️ **归宿**：真实界面迁完后删掉（#386）。
 */
const isDemo = import.meta.env.DEV && window.location.pathname === "/demo";
// 🧪 主界面空骨架（#386）：按 shadcn sidebar-07 搭的三栏，零业务
const isApp2 = import.meta.env.DEV && window.location.pathname === "/app2";
const isSidebarDemo = import.meta.env.DEV && window.location.pathname === "/demo-sidebar";

let app;
if (isApp2) {
  const { default: App2 } = await import("./App2.svelte");
  app = mount(App2, { target: document.getElementById("app")! });
} else if (isSidebarDemo) {
  const { default: DemoSidebarSettings } = await import("./DemoSidebarSettings.svelte");
  app = mount(DemoSidebarSettings, { target: document.getElementById("app")! });
} else if (isDemo) {
  const { default: DemoShadcn } = await import("./DemoShadcn.svelte");
  app = mount(DemoShadcn, { target: document.getElementById("app")! });
} else {
  app = mount(isViewer ? ViewerApp : App, {
    target: document.getElementById("app")!,
  });
}

export default app;
