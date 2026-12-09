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
  import App from "./App.svelte";
  import LoginPage from "$lib/components/LoginPage.svelte";
  import { getAuth } from "$lib/auth/state.svelte";

  const auth = getAuth();

  /**
   * 登录**品牌过场**进行中 —— 由 `LoginPage` 通过 `bind:branding` 置位。
   *
   * 煊 2026-12-09：登录要故意停留 5s 展现品牌（表单消失、LEGION 大字移到正中）。
   * `auth.signIn()` 成功后 `auth.signedIn` 立刻变 true，但这段过场期间**不切主界面** ——
   * 门关上，等过场满 5s、`LoginPage` 自己把 `branding` 置回 false，这里才放行。
   *
   * ⚠️ 默认 `false` 是刻意的：启动即从磁盘读到已登录的用户**直奔主界面**，
   *    不走过场（过场是「这一次登录动作」的礼节，不是每次启动都演一遍）。
   */
  let branding = $state(false);
</script>

{#if auth.signedIn && !branding}
  <App />
{:else}
  <LoginPage {auth} bind:branding />
{/if}
