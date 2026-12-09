<script lang="ts">
  /**
   * ⭐ **应用根 —— 登录门**（issue #552）。
   *
   * > 煊 2026-11-15：「legion 的设计里用户不登录就不能进入主界面，
   * > 所以这个登录是个完全全屏页面。退出登录也是回到这个页面。」
   *
   * ## ⚠️⚠️ 为什么需要这一层，不能直接在 `App.svelte` 里 `{#if}`
   *
   * `App.svelte` 的 `onMount` 里是一整条主界面启动链：
   *
   * ```text
   * wb.loadAgents()        → 扫 ~/.legion/profiles/
   * registerDemoServers()  → 注册 MCP
   * wb.prewarmAll()        → 预创建全部 agent
   * wireEvents() / chat.connect() / murmur.connect()
   * ```
   *
   * 如果登录判断放在 `App.svelte` **内部**，这一整串在**未登录时照样跑一遍** ——
   * 不只是浪费：它真的去读了用户的 profiles 目录。
   *
   * ⇒ 判断必须在**装配之前**。而 `main.ts` 里 `mount()` 只能调一次
   * （登录/退出要来回切），所以中间垫这一层最薄的东西。
   *
   * ⭐ **`{#if}` 在 Svelte 5 里是懒的**：分支为假时子组件**根本没被实例化**，
   * 所以 `App.svelte` 的 `onMount` 一行都不会执行。
   * （`main.ts` 里那个 `isViewer` 分支是同一个道理，见那里关于外部 viewer 的注释。）
   *
   * ## ⚠️ 退出登录时 `App.svelte` 会被**销毁**，不是藏起来
   *
   * 它自己有清理（`$effect(() => () => { unwire?.(); murmur.disconnect(); })`），
   * 所以事件订阅会解开。这正是「退出登录」该有的语义 ——
   * 不是盖一层遮罩，是**真的把主界面卸掉**。
   */
  import { untrack } from "svelte";
  import App from "./App.svelte";
  import LoginPage from "$lib/components/LoginPage.svelte";
  import { getAuth } from "$lib/auth/state.svelte";
  import { BRAND_HOLD_MS, nextBrandGate } from "$lib/auth/brand-timing";

  const auth = getAuth();

  /**
   * 登录**品牌过场**进行中 —— 由 `LoginPage`（登录动作）或下面的 effect（启动已登录）置位。
   * 煊 2026-12-09：停留 3s 展现品牌（表单消失、LEGION 大字移到正中）。
   */
  let branding = $state(false);

  /**
   * 品牌门是否已放行 —— **主界面的门同时看 `auth.signedIn` 和它**。
   *
   * 为什么多这一道（煊 2026-12-09 打回）：原来门只看 `signedIn`，而 `signedIn` 是异步读盘的
   * 快照 —— 启动即从磁盘读到凭证的用户会**直奔主界面、不演过场**。煊要的是：
   * **已有凭证时也在品牌阶段停留 3s**。于是把「门开」从「已登录」拆成
   * 「已登录 **且** 品牌过场演完」，两条路径都写 `brandGateDone` 放行：
   *
   * | 路径 | 谁演过场 | 谁置 `brandGateDone` |
   * |---|---|---|
   * | 登录动作 | `LoginPage.submit`（置 `branding`） | `LoginPage.submit` |
   * | 启动已登录 | 下面的 effect（置 `branding`） | 下面的 effect |
   */
  let brandGateDone = $state(false);

  /**
   * 启动已登录路径：从磁盘读到凭证后演一次品牌过场。
   *
   * ⚠️ `auth.signedIn` 是异步读盘的快照（`getAuth()` 首调发 `load()`，false → true），
   *    所以这条必须用 `$effect` 等它翻真，不能在组件初始化时按初值判断 —— 初值恒 false。
   *
   * ⚠️ 为什么不和登录动作共用 `LoginPage.submit` 的那套：`submit` 在 `signIn()` **之前**
   *    就置 `branding=true`，那时 `signedIn` 还是 false；`signIn()` 成功后 `signedIn=true`
   *    且 `branding=true`，本 effect 见 `branding` 已置位就跳过 —— 登录动作不重复演。
   *    `branding` 用 `untrack` 读，避免它自己的置位把本 effect 重新触发。
   */
  $effect(() => {
    // 门状态机住在 brand-timing.ts 的纯函数里（单测钉死），这里只做副作用：
    // ready/signedIn/brandGateDone 响应式读，branding untrack（它的置位不该重跑本 effect）。
    const out = nextBrandGate({
      ready: auth.ready,
      signedIn: auth.signedIn,
      branding: untrack(() => branding),
      brandGateDone,
    });
    // 门状态有变才写（幂等，避免无谓自激重跑）
    if (out.brandGateDone !== brandGateDone) brandGateDone = out.brandGateDone;
    if (!out.startSplash) return;
    branding = true;
    const timer = setTimeout(() => {
      branding = false;
      brandGateDone = true;
    }, BRAND_HOLD_MS);
    return () => clearTimeout(timer);
  });
</script>

{#if auth.signedIn && brandGateDone}
  <App />
{:else}
  <LoginPage {auth} bind:branding bind:brandGateDone />
{/if}
