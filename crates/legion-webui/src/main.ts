import { mount } from "svelte";
import "./app.css";
// ⚠️ **必须排在 app.css 之后**：utilities 层要能盖住组件的 scoped 样式（#386 Phase 1）。
//    （@theme 的变量不会反过来覆盖 app.css —— 那是 unlayered > layered 的规则，见该文件头）
import "./tailwind.css";
import Root from "./Root.svelte";
import App from "./App.svelte";
import ViewerApp from "./ViewerApp.svelte";
import { getLocalePrefs } from "$lib/i18n/locale-prefs.svelte";
import { initTheme } from "$lib/theme/theme.svelte";
import { getAvatarPrefs } from "$lib/appearance/avatar-prefs.svelte";
import { getFigurePrefs } from "$lib/appearance/figure-prefs.svelte";
import { shouldMountLoginGate as decideLoginGate } from "$lib/auth/login-gate";
import { setBuildMode } from "$lib/platform/build-mode";
import { installContextMenuPolicy } from "$lib/platform/context-menu-policy";
import { ipc } from "$lib/ipc";
import { installLogger } from "$lib/logger";
import { getHotkeyStore, initHotkeys } from "$lib/hotkeys/index.svelte";
import { installHotkeyDispatcher } from "$lib/hotkeys/dispatcher";
import { getBus } from "$lib/events/bus.svelte";
import { triggerAbortGate } from "$lib/chat/abort-gate.svelte";

// ⭐ **日志最早装** —— 装晚了，启动阶段的错误就漏了。
//
// 做两件事：① 重写 console.error/warn 顺手落盘 ② 接 `error` / `unhandledrejection`
// 两个全局钩子（后者才是前端真崩的主要来源）。
//
// ⚠️ 前端只做「尽力而为」：IPC 异步 ⇒ 崩的那一瞬途中的日志会丢，
//    而且 Tauri 捕获不到 WebView2 渲染进程崩溃。**有比没有强**（2026-10-19 煊定）。
//    真正的兜底是后端的 session 哨兵（有 start 无 end ⇒ 上次异常退出）。
installLogger();

// ⭐ 语言：三态，存在 `~/.legion/preferences.json` 的 `language`（#859）
//
// | 存的值 | 表现 |
// |---|---|
// | `"system"`（默认）| 跟随系统语言 |
// | `"zh"` / `"en"` | 强制该语言 |
//
// 系统语言用 `navigator.language`（BCP-47）。Tauri 的 webview 里它反映
// 系统语言 —— ⚠️ 这一条是**分析未实测**（快通道浏览器里成立；
// 慢通道真窗口待验证）。若需要更精确（如区分 zh-Hans / zh-Hant），
// 换成 `@tauri-apps/plugin-os` 的 `locale()`，作为 `systemTag` 传给 `applyLocaleChoice`。
//
// ⚠️ 为什么变成 await（#859）：用户的选择在 preferences.json 里，读它是异步的。
// 不 await 的话，显式选了英文的用户会看到「中文 → 英文」闪一下。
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
  /*
   * ⭐ **禁掉 WebView2 的原生右键菜单**（#1297）—— 放在所有 await 之前。
   *
   * 它不依赖任何异步读到的东西（不像语言 / 主题 / 热键），只跟「用户能不能
   * 右键」有关 ⇒ 没有理由把它排在后面。放这儿 = 启动路径上能最早生效的位置。
   *
   * ⚠️ **主窗口和 `?file=` 的 viewer 都在这一处接上** —— 两个入口共用本文件，
   * 分开接就会出现「文档窗口里右键还能弹出刷新/另存为」这种半拉状态。
   *
   * ⚠️ 仍然存在的缝：页面 JS 跑到这一行**之前**的那一瞬，右键还是原生的。
   * 那要用 WebView2 层开关才能补上，而那个开关没有「输入框放行」的粒度
   * —— 取舍写在 `context-menu-policy.ts` 文件头。
   */
  installContextMenuPolicy();

  // ⭐ 语言 / 主题：**mount 之前**落到 DOM —— 免得先闪一下默认值再变
  /**
   * ⚠️ 语言**必须 await**（#859）：选择存在 preferences.json 里，读它是异步的。
   * 主题仍然同步（它存 localStorage，读得到就拿来）。
   */
  await getLocalePrefs().load();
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

  /*
   * ⚠️ 联网开关（#855）**不能**在这里读 —— 它是 **per-agent** 的，
   * 而启动这时还不知道用户会打开哪个 agent。
   *
   * 由 `CapabilityChip` 自己的 `$effect` 在 `agentId` 就绪后读（切 agent 也重读）。
   * 首帧显示「关」，然后读回真值 —— 闪的方向是「关 → 真值」，
   * 只会让人以为没开（保守），不会让人以为开着去点（那样反而会关掉）。
   */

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
   * ## ✅ 登录门**默认挂**（2026-11-16 接线完成后翻转）
   *
   * > 煊 2026-11-16：「登录门现在可以正式了，正式走登录流程了。
   * > 当时东西没接好要默认进登录门，我可能就没法打新包验收了。」
   *
   * ## 当时为什么是「默认不挂」（历史，别删 —— 它解释了逃生阀为什么存在）
   *
   * > 煊 2026-11-15：「万一你套上去了，我打个新包进不去咋办？」
   *
   * 三条风险，**现在都不成立了**：
   *
   * | 当时 | 现在 |
   * |---|---|
   * | 登录是 mock 的，一条 IPC 都没接 | #598 已接真线（`ipcAuthApi`），真机 e2e 验过 |
   * | 打包版 `sessionStorage` 是空的 ⇒ 每次全新启动都停在登录页 | 登录态在 `~/.legion/session.toml`，**磁盘是唯一事实源**（那个 storage 层已删）|
   * | 登录页没定稿（手机号后端没有） | sms 渠道已通 |
   *
   * ## ⚠️ 但「打新包进不去」这个担心依然值得留一个逃生阀
   *
   * 判据：**登录页是唯一入口时，它坏了就等于应用坏了。**
   * 所以 dev 构建留一条 `?skip-login=1`。
   *
   * ## 开关规则（按优先级）
   *
   * | 构建 | URL | 挂哪个 |
   * |---|---|---|
   * | release | 任意 | **`Root`（登录门）** —— `?skip-login` **无效** |
   * | dev | 默认 | `Root`（登录门）|
   * | dev | `?skip-login=1` | `App`（跳过登录 —— 验收/调试用）|
   * | 任意 | `?login=1` | `Root`（**幂等**，旧链接仍然有效）|
   *
   * ⚠️ **`isDev` 必须问 Rust**（`buildInfo`），不许用 `import.meta.env.DEV` ——
   * 见 `contract.ts::buildInfo` 那段（两个开关可以任意混搭，混搭错了不会报错）。
   *
   * ⚠️ **`buildInfo` 拿不到时按 release 处理**（安全默认）：
   * 宁可多要一次登录，也不要把没登录的人放进主界面。
   */
  const isViewer = window.location.pathname === "/doc";

  /**
   * ⭐ **登录门开关** —— 默认挂 `Root`（见上面那段）。
   *
   * ⚠️ 不是 `Root` 里那个 `{#if}`，是「要不要挂 `Root`」这个开关。
   */
  // ⭐ 构建模式：**一次启动问一次**，全局共用一个值（#640）
  //
  // 原来只在 URL 带 `?skip-login` 时才问 —— 因为那时只有登录门要它。
  // 现在 release 版简化错误文案也要同一个事实，再各问一次就是
  // 「一个事实多个来源」，迟早有地方持反，而持反不报错。
  //
  // ⚠️ 必须在这里 `await` 完再 `mount` —— 组件渲染时读到 `unknown`
  //    会按 release 处理（安全侧），但 dev 里就看不清原文了，属于假故障。
  const isDev = await readBuildMode();

  const wantLogin = decideLoginGate(window.location.search, isDev);

  const screen = isViewer ? ViewerApp : wantLogin ? Root : App;

  /*
   * ⭐ **热键：载配置在 `mount` 之前**（issue #741）
   *
   * `initHotkeys()` 干两件事：问 `osInfo` 定平台（`⌘` vs `Ctrl`）、读用户的键位配置。
   * 放在 `mount` 之前是为了**首帧就显示对** —— 否则 Windows 用户会看到
   * 先闪一下 `⌘` 再变成 `Ctrl`。跟水印 / 图解模式同一个理由。
   *
   * ⚠️ 代价是启动多两次 IPC（本地 JSON，通常 <10ms）。`initHotkeys` 内部
   *    两个都 catch 了，失败不会阻塞启动。
   *
   * ⚠️ viewer 窗口**不要** —— 那里没有侧栏 / 聊天，装快捷键只是白转。
   */
  if (!isViewer) await initHotkeys();

  app = mount(screen, {
    target: document.getElementById("app")!,
  });

  /*
   * ⭐ **派发器：`mount` 之后**
   *
   * 它只往 `window` 挂一个 `keydown`，顺序上放前面也行；但放 `mount` 之后
   * 能保证「组件级 handler 已经就位」的时序更清楚 —— 虽然 `dispatcher`
   * 每次按键都现查 `hasHandler`，不依赖这个。
   *
   * ⚠️ **登录页也装**（`screen === Root`）：`Root` 里的 `{#if}` 是懒的，
   * 登录成功才会实例化 `App` —— 而 `App` 里的 `HotkeyHost` 会自己注册剩下的两个。
   * 登录页上按 `Ctrl+.` 会 `emit` 一个没人听的 `chat/stop`，无害。
   */
  if (!isViewer) wireHotkeys();
}

/**
 * 热键接线的**全部**解除函数（`installHotkeyDispatcher` + 各 `registerHandler`）。
 *
 * ⚠️ **两种泄漏的形状不一样**，别拿一条理由当全部：
 *
 * | 接口 | 内部 | 不收会怎样 |
 * |---|---|---|
 * | `installHotkeyDispatcher()` | `window.addEventListener` | **真叠罗汉** —— 两次调用 = 两个 listener，按一次跑两遍 handler |
 * | `registerHandler(id, fn)` | `Map.set(id, fn)` | **不叠加**（同名覆盖），但旧闭包继续活着 |
 *
 * 第二条容易被当成「反正会覆盖，不收也行」—— 不对：`Map` 里坐着的那个
 * `fn` 可能闭包着**已经销毁的组件实例**（退出登录后 `App` 是真被卸载的）。
 * ⇒ 一律收，不论哪一项。
 */
let unwireHotkeys: (() => void)[] = [];

/** 先拆旧的再装 —— 幂等，HMR / 重复调用都安全 */
function wireHotkeys(): void {
  for (const fn of unwireHotkeys) fn();
  unwireHotkeys = [];

  const store = getHotkeyStore();

  unwireHotkeys.push(installHotkeyDispatcher());

  /*
   * ⭐ 这是**唯一**能放在这里的命令：`bus` 是模块级单例（`getBus()`）。
   *
   * `settings.open` / `panel.toggleSidebar` 依赖 `shell` store 实例和
   * `useSidebar()` 的 context，**只能**在组件里注册 —— 见 `HotkeyHost.svelte`。
   */
  unwireHotkeys.push(
    store.registerHandler("chat.abort", () => {
      /*
       * ⚠️ **必须过闸**（issue #739）—— 不能直接 `bus.emit`。
       *
       * 闸是模块级单例，跟 `ChatPane` 的停止按钮**同一份 state**
       * ⇒ 鼠标点一下 + 键盘按一下 = 两次「第一下」，永不 fire。
       * 反过来：鼠标 arm 之后用键盘确认也是成立。
       *
       * `triggerAbortGate()` 返回 `armed`（第一下，别中断）/ `fired`（确认了）
       * / `ignored`（没东西可停）。只有 `fired` 才真的发。
       *
       * ## ⚠️ `ignored` 时按键已经被 `preventDefault` 了
       *
       * dispatcher 在调本 handler **之前**就已经 `preventDefault()`。
       * 对 `Ctrl+.` 来说无害 —— WebView 里它没有默认行为。
       * 要是将来给一个带浏览器默认行为的键配上中断，得把闸拿到
       * dispatcher 那层去问（那是另一件事，现在不做）。
       */
      if (triggerAbortGate() !== "fired") return;
      getBus().emit({ type: "chat/stop" });
    }),
  );
}

/**
 * 问 Rust 要**构建模式**，顺手存进 `$lib/platform/build-mode`。
 *
 * ⚠️ 它不再是「登录门专用」—— 全局只该有这一次 IPC。加第二个消费方时
 * 用 `isDevBuild()` 读，**别再问一遍**。
 *
 * ⚠️ `buildInfo` 是 IPC，可能失败（命令没注册 / 序列化变了）。
 * 失败时 `null` ⇒ 所有消费方按 release 处理 ⇒ **不会给 release 开后门**，
 * 也不会把后端细节漏到界面上。
 *
 * @returns `true` = dev / `false` = release / `null` = 读不到
 */
async function readBuildMode(): Promise<boolean | null> {
  try {
    const info = await ipc.call("buildInfo", {});
    setBuildMode(info.isDev);
    return info.isDev;
  } catch (e) {
    // ⚠️ 这里失败了**不抛** —— 构建模式读不到不该让应用起不来
    console.error("[main] 读 buildInfo 失败，按 release 处理", e);
    setBuildMode(null);
    return null;
  }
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
