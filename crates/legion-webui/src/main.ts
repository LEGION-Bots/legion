import { mount } from "svelte";
import "./app.css";
// ⚠️ **必须排在 app.css 之后**：utilities 层要能盖住组件的 scoped 样式（#386 Phase 1）。
//    （@theme 的变量不会反过来覆盖 app.css —— 那是 unlayered > layered 的规则，见该文件头）
import "./tailwind.css";
import Root from "./Root.svelte";
import ViewerApp from "./ViewerApp.svelte";
import { initLocale } from "$lib/i18n/index.svelte";
import { initTheme } from "$lib/theme/theme.svelte";
import { getAvatarPrefs } from "$lib/appearance/avatar-prefs.svelte";
import { getFigurePrefs } from "$lib/appearance/figure-prefs.svelte";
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
/**
 * ⭐ **启动流程包在一个 async 函数里**（2026-11-12 修构建失败）。
 *
 * ## ⚠️⚠️ 不能用顶层 `await`
 *
 * 我一开始直接把 `await getAvatarPrefs().load();` 写在模块顶层 ——
 * **dev 能跑，`vite build` 挂**：
 *
 * ```text
 * [vite:esbuild-transpile] Transform failed:
 * ERROR: Top-level await is not available in the configured target environment
 *        ("chrome87", "edge88", "es2020", "firefox78", "safari14")
 * ```
 *
 * 原因：dev 走原生 ESM（浏览器直接支持 TLA），而生产构建要按 `build.target`
 * 降级到 ES2020 —— 那个 target 里没有顶层 await。
 *
 * ⚠️ 这个坑**快通道永远碰不到**：`npm run dev` 一路正常、typecheck 正常、
 *    测试全绿，只有真的打包才炸。⇒ **改 `main.ts` 之后要跑一次 `npm run build`。**
 *
 * ## 为什么仍然要 `await` 那个 load
 *
 * 它决定「水印在不在、头转动不动」。不 await 的话首帧用默认值渲染，
 * 用户会看到「水印先出来又消失」闪一下。
 * IPC 读一个本地 JSON 通常 <10ms，阻塞一下换掉这个闪烁是划算的。
 *
 * ⚠️ 失败不阻塞启动：`load()` 内部已经 catch（读不到就用默认值）。
 */
async function bootstrap(): Promise<void> {
  // ⭐ 语言 / 主题：**mount 之前**落到 DOM —— 免得先闪一下默认值再变
  initLocale();
  initTheme();

  await getAvatarPrefs().load();
  /**
   * ⭐ 图解展示模式也要**在 mount 之前**载入。
   *
   * ⚠️ 不 await 的话首帧用的是默认 `expanded`：选了 `collapsed` 的用户
   *    会看到「图先展开、然后突然收起来」—— 跟水印那个闪烁是同一类问题。
   *    读本地 JSON 通常 <10ms，不值得为它省这点时间。
   */
  await getFigurePrefs().load();

  /**
   * ⭐ **两个入口，按 URL 分**。
   *
   *
   * | 环境 | URL | 挂哪个 |
   * |---|---|---|
   * | Tauri 主窗口 | `tauri://localhost/` | `Root`（**登录门** → `App` / `LoginPage`）|
   * | **外部 viewer** | `/doc?file=…&token=…` | `ViewerApp`（**只有文档**） |
   * | `npm run dev` | `localhost:1420/` | `Root`（快通道，mock 数据） |
   *
   * 判据：外部窗口里**不该出现侧栏/聊天** —— 用户要的是看这份文档。
   *
   * ⚠️ 为什么在这里分而不是在 `App.svelte` 里 `{#if}`：
   * 在 App 里判断的话，那堆 store / 事件接线（`wireEvents` 等）
   * 会照跑一遍 —— 外部 viewer 里全是无用的初始化和副作用。
   *
   * ## ⭐ `Root` 是登录门（issue #552）—— 同一个判据，同一种理由
   *
   * 未登录时 `App.svelte` 的 `onMount` 会扫 `~/.legion/profiles/`、注册 MCP、
   * 预创建全部 agent。那些都不该在登录前发生 ⇒ 判断必须**在装配之前**。
   * 而登录/退出要来回切，`mount()` 只能调一次 ⇒ 中间垫一个最薄的 `Root`。
   *
   * ⚠️ `Root` 内部用 `{#if}`，但那是**懒的**：分支为假时子组件根本没被实例化。
   */
  const isViewer = window.location.pathname === "/doc";
  app = mount(isViewer ? ViewerApp : Root, {
    target: document.getElementById("app")!,
  });
}

/**
 * 挂载出来的 app —— 用 live binding 导出（`export { app as default }`），
 * 这样 `bootstrap()` 里后赋的值也能被读到。
 *
 * ⚠️ `export default app` 那种写法是**一次性求值**，这里会是 `undefined`。
 */
let app: ReturnType<typeof mount> | undefined;

void bootstrap();

export { app as default };
