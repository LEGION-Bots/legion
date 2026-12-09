<script lang="ts">
  /**
   * ⭐ **登录页**（issue #552，版式改版 #1304）—— 全屏。
   *
   * > 煊 2026-11-15：「legion 的设计里用户不登录就不能进入主界面，
   * > 所以这个登录是个完全全屏页面。退出登录也是回到这个页面。」
   *
   * ## ✅ 已经挂在启动流程上（#594 接线之后）
   *
   * `Root.svelte` 的 `{#if auth.signedIn}` 决定显示这一页还是主界面。
   * 登录态从磁盘读（`~/.legion/session.toml`），不再有 mock。
   *
   * ⚠️ 想单独看这一页：`http://localhost:1420/?login=1`。
   *
   * ## 版式（#1304，2026-12-07）
   *
   * **单栅居中**：LEGION 大字在上、无框表单在下，背景是一张会自己「长出秩序」的粒子场。
   * 设计稿见 `docs/design/feature/login-page/v01-center-wordmark.html`（**排版权威来源**）。
   *
   * ⚠️ 上一版是 shadcn `login-02` 的**双栅**骨架：左表单 + 右半屏一块**空的**
   * `--sunken` 静区。那半个屏不是设计，是「将来放图」占的坑 ——
   * 而那个「将来」从 2026-11-15 到 12-07 一直没来。煊拍了：删掉，改单栅。
   *
   * ⚠️ 参照的是 shadcn `login-05`（纯黑 + 无框表单），但**代码没抄** ——
   * login-05 的骨架只有 9 行（`min-h-svh` 居中 div 包 `max-w-sm`），
   * 而它的 `login-form.svelte` 里 Email+Password / Apple / Google / Sign up / Terms
   * 五个东西 legion 一个都用不上。抄它的表单等于先删五行再写回来。
   *
   * ## 背景的寓意 —— 为什么不是随便一张粒子图
   *
   * 四个机制分别对应煊给的四个关键词（详见 `login-bg.ts` 文件头）：
   * 蜂群/无中心 = 没有领队的漂移；连接/协同 = 距离内连线；
   * **记忆** = 线亮度来自一个会衰减的强度值（18s 半衰期，赫布定律），不是距离；
   * **涌现** = Kuramoto 相位同步 —— 跑 20~40 秒整片才自己开始同频呼吸。
   *
   * ⚠️ 那层动效**静态截图上看不出来**，agent 验不了。版式和闸门我能验，好不好看归煊。
   *
   * ## ⚠️⚠️ 表单**重写了**，因为官方那版里四个动作 legion 一个都没有
   *
   * | 官方有 | legion 实际 |
   * |---|---|
   * | Email + **Password** | **没有密码** —— 邮箱/手机 验证码，两段式 |
   * | Login with **GitHub** | 没有 OAuth |
   * | **Forgot your password?** | 不成立（没有密码可忘） |
   * | Don't have an account? **Sign up** | **不成立** —— `login()` 是首次自动建号 |
   *
   * ## ⭐ 两条路：邮箱 / 手机号（煊 2026-11-15）
   *
   * > 「我们是 邮箱 + 手机 两个验证码登录的。」
   *
   * ✅ **两条都通了**：`email` 走 `/v1/auth/email/code`，
   * `sms` 走 `/v1/auth/sms/code`（渠道值由 `contract.ts` 的 `AuthChannel` 定义，
   * 是 `"email" | "sms"` —— **不是** `"phone"`）。
   */

  import { fly } from "svelte/transition";
  import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from "$lib/components/ui/field/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { loginField } from "$lib/components/login-bg";
  import { t } from "$lib/i18n/index.svelte";
  import {
    CODE_LENGTH,
    RESEND_SECONDS,
    isCodeShaped,
    isIdentifierShaped,
    normalizeCodeInput,
    normalizePhoneInput,
    type AuthChannel,
    type AuthStore,
  } from "$lib/auth/state.svelte";
  import type { AuthFailureReason } from "$lib/ipc/contract";
  import { isDevBuild } from "$lib/platform/build-mode";
  import { BRAND_HOLD_MS } from "$lib/auth/brand-timing";

  /**
   * `branding` / `brandGateDone` 都跟 `Root.svelte` 双向绑定：
   * - `branding`：「过场演到哪」的发布端，置 true 时本页切到品牌过场态。
   * - `brandGateDone`：「品牌门放没放行」——`Root` 的主界面门同时看它和 `signedIn`。
   *   登录动作这条路径由 submit 演完 3s 后置 true 放行；启动已登录那条由 Root 的 effect 置。
   */
  let {
    auth,
    branding = $bindable(false),
    brandGateDone = $bindable(false),
  }: {
    auth: AuthStore;
    branding?: boolean;
    brandGateDone?: boolean;
  } = $props();

  /**
   * 登录框那块 DOM —— 只用来让背景的**中心暗区跟着它走**。
   *
   * ⚠️ 必须 `bind:this` 在 canvas **之前**（DOM 顺序见模板末尾的注释）：
   * 这样 action 初始化时它已经有值，第一帧的暗区就是对的，不会先闪一下窗口中心。
   */
  let stackEl = $state<HTMLElement | null>(null);

  /**
   * 是不是 dev 构建 —— **只用来决定「跳过登录」这一个入口出不出现**。
   *
   * ⚠️ 必须问 `buildInfo`（`$lib/platform/build-mode`），不许用 `import.meta.env.DEV`：
   * 后者是 vite 的开关，跟 Rust 的 `cfg!(dev)` 可以任意混搭，混错了**不报错** ——
   * 最坏的结果是 release 包里长出一个点了没用的入口（见 `build_info` 的文档）。
   *
   * ⚠️ `isDevBuild()` 读不到时返回 `null` ⇒ `=== true` 是 `false` ⇒ 不渲染。
   * 拿不准就当 release，跟 `login-gate.ts` 同一个安全默认。
   */
  const isDev = isDevBuild() === true;

  /**
   * 走**已经存在**的那条逃生阀：`?skip-login=1`。
   *
   * ⚠️ 不在这儿另造一条「前端直接 `auth.signedIn = true`」的路 —— 那是第二个开关，
   * 迟早跟 `decideLoginGate` 持反。这里只是把那个 URL 变成一次点击。
   *
   * ⚠️ 跳转而不是原地改状态：`main.ts` 只在启动时读一次 URL，重载才能让它重新判。
   */
  function skipLogin(): void {
    location.search = "?skip-login=1";
  }

  let identifier = $state("");
  let code = $state("");
  /** 本地**格式**错误（服务端错误在 `auth.error` 里，见下面的 `errorText`） */
  let localError = $state("");
  /** 重发倒计时剩余秒数（0 = 可以点） */
  let secondsLeft = $state(0);

  /**
   * 失败原因 → 文案。
   *
   * ⚠️ **按 `reason` 分，不按 `message` 分** —— `message` 是技术原文
   * （可能长得像 `登录：[{"detail":"验证码无效或已过期"}]`），给用户看是灾难。
   *
   * ⚠️ `invalid_request` **不给「重试」暗示** —— 那是我方请求拼错，
   * 用户重试一万次也一样。诚实说「这是我们的问题」比给个点不通的按钮强。
   */
  function reasonText(r: AuthFailureReason | null): string {
    const a = t().auth;
    switch (r) {
      case null:
        return "";
      case "bad_code":
        return a.errBadCode;
      case "rate_limited":
        return a.errRateLimited;
      case "session_expired":
        return a.errSessionExpired;
      case "network":
        return a.errNetwork;
      case "not_signed_in":
        return a.errNotSignedIn;
      case "misconfigured":
        return a.errMisconfigured;
      case "invalid_request":
        return a.errInvalidRequest;
      case "unknown":
        return a.errUnknown;
    }
  }

  /** 一个位置显示两种错误：本地格式优先（用户刚改完输入框，那是更新的信息） */
  const errorText = $derived(localError || reasonText(auth.error));

  const isEmail = $derived(auth.channel === "email");
  const identifierOk = $derived(isIdentifierShaped(auth.channel, identifier));
  const codeOk = $derived(isCodeShaped(code));

  /**
   * 倒计时。
   *
   * ⚠️ 用 `$effect` 的清理函数停掉 timeout —— 组件卸载（登录成功切走）时
   *    必须停，否则它会在后台一秒一次地写一个已经没人看的 `$state`。
   */
  $effect(() => {
    if (secondsLeft <= 0) return;
    const id = setTimeout(() => {
      secondsLeft -= 1;
    }, 1000);
    return () => clearTimeout(id);
  });

  /**
   * 切换邮箱 / 手机。
   *
   * ⚠️ **清空输入框**：`13800138000` 留着当邮箱是垃圾，`a@b.com` 留着当手机号也是。
   *    不清的话用户会看到一个「形状合法但归属不对」的值，还得自己判断要不要删。
   */
  function switchChannel(next: AuthChannel) {
    if (next === auth.channel) return;
    auth.setChannel(next);
    identifier = "";
    localError = "";
  }

  function startCountdown() {
    secondsLeft = RESEND_SECONDS;
  }

  /**
   * 发验证码。
   *
   * ⚠️ **倒计时只在真发出去之后才开始** —— 先起倒计时会让「发失败了」
   * 变成「60 秒内还不能重发」，用户被锁在一个什么都没发生的界面上。
   */
  async function sendCode() {
    if (!identifierOk) {
      localError = isEmail ? t().auth.emailInvalid : t().auth.phoneInvalid;
      return;
    }
    localError = "";
    const sent = await auth.requestCode(identifier);
    if (sent) startCountdown();
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (auth.phase === "email") {
      await sendCode();
      return;
    }
    if (!codeOk) {
      localError = t().auth.codeInvalid;
      return;
    }
    localError = "";

    // ⭐ 关门 + 表单消失 + LEGION 居中（煊 2026-12-09）。
    //    必须在 signIn 之前置位：signIn 成功会立刻把 auth.signedIn 拉成 true，
    //    那时 Root 看到 branding=true 才不会抢着把这一页卸掉。
    branding = true;
    const startedAt = Date.now();
    // 失败时 `auth.error` 会有值，界面据此显示文案；这里退出过场、恢复表单
    const ok = await auth.signIn(code);
    if (!ok) {
      branding = false;
      return;
    }
    // 成功：IPC 耗时算在停留内，停满 BRAND_HOLD_MS 再放行主界面
    const rest = BRAND_HOLD_MS - (Date.now() - startedAt);
    if (rest > 0) await new Promise((resolve) => setTimeout(resolve, rest));
    branding = false;
    // ⭐ 品牌门放行（煊 2026-12-09 打回后拆出来的第二道门）：
    //    Root 的门现在是 `signedIn && brandGateDone`，登录动作这条路径在这里置位。
    //    启动已登录那条不经过 submit，由 Root 的 effect 置位。
    brandGateDone = true;
  }

  function changeIdentifier() {
    localError = "";
    code = "";
    auth.backToIdentifier();
  }
</script>

<!--
  ⚠️ `min-h-svh` 不是 `min-h-screen`：iOS / Tauri webview 里 `100vh` 会被地址栏
  挤出去一截，`svh`（small viewport height）才是「最小可见高度」。

  ⚠️ `pt-[8vh] pb-4` 不是随手写的：整块内容要**重心下移一点**。
  完全垂直居中时 LEGION 大字会顶在天灵盖上，下面空出一截。

  ⚠️ 上边取 8vh 而不是设计稿里的 9vh，是因为**真表单比设计稿高**：
  设计稿只有「tab + 输入框 + 按钮」三件（256px），真表单多了 label / 错误位 /
  验证码态的「重发 + 换一个」，实测 419px（含 dev 的跳过登录块）。
  750×485 下 9vh + 24px 底边距一共 68px，加上 419 就是 487 > 485 ⇒ **溢出 2px 被裁掉**。
  8vh + 16px 降到 471，留 14px 余量。

  ⚠️ `bg-background` 是**背景层的硬依赖**：`login-bg.ts` 直接读这个元素的
  `background-color` 当余晖/暗区的底色。根节点透明 ⇒ 读到 rgba(0,0,0,0) ⇒
  画面会被越擦越黑。别为了「透明底」把这个类删掉。
-->
<!--
  ⚠️ `pt-[8vh]` 是表单态专用的重心下移。品牌过场态要把 LEGION 大字放到**正中央**，
  所以过场时去掉这 8vh 偏移，让 `place-items-center` 真正把它居中。
-->
<div
  class="bg-background relative grid min-h-svh place-items-center overflow-hidden {branding
    ? ''
    : 'pt-[8vh] pb-4'}"
>
  <!--
    ═══════════ 主列：LEGION 大字 + 无框表单 ═══════════

    ⚠️ `relative z-10` 不是可选的：canvas 在 DOM 里排在**后面**（这样 `bind:this`
    先于 action 赋值，见下面 canvas 的注释），所以必须靠 z-index 把它压到底下。
  -->
  {#if branding}
    <!--
      ⭐ **品牌过场**（煊 2026-12-09）：表单消失、LEGION 大字移到正中央、转圈等待。

      这层和 `Root.svelte` 的 `bind:branding` 门配套 —— 门关着时 `auth.signedIn`
      哪怕已经 true，主界面也上不来，这层就稳稳占住屏；停满 `BRAND_HOLD_MS` 后这里把 `branding`
      置回 false，门开，`Root` 才切到主界面。

      ⚠️ 过场态**不渲染** `stackEl`（表单主列）—— `canvas` 的 `loginField` action
      会把 focus 退回画布中心，中心暗区正好跟着大字走，不用额外处理。
    -->
    <div class="relative z-10 flex flex-col items-center gap-6" in:fly={{ y: 18, duration: 450 }}>
      <h1
        class="text-foreground text-center text-[clamp(56px,13vw,120px)] leading-none font-semibold tracking-[0.22em] uppercase [text-indent:0.22em] select-none"
      >
        {t().auth.appName}
      </h1>
      <div class="text-muted-foreground flex items-center gap-2.5 text-sm" aria-live="polite">
        <!-- 跟 TopupDialog 同款 token spinner：border-foreground/30 底 + border-t-foreground 转圈 -->
        <span
          class="border-foreground/30 border-t-foreground size-4 animate-spin rounded-full border-2"
          aria-hidden="true"
        ></span>
        <span>{t().auth.signingIn}</span>
      </div>
    </div>
  {:else}
  <div class="relative z-10 w-full max-w-sm px-6" bind:this={stackEl}>
    <header class="mb-7 flex flex-col items-center gap-2.5">
      <!--
        ⭐ **LEGION 大字** —— 版式的视觉锚点。

        ⚠️ 文本走 `t().auth.appName`（值是 `legion`），大写靠 CSS `uppercase` 转 ——
        **不在消息表里写死 `LEGION`**：那是渲染选择，不是文案。将来真要改品牌写法，
        改一处 CSS 就够，不用动两个语言的表。

        ⚠️ `tracking` + `text-indent` 必须**成对**：`letter-spacing` 会在最后一个字母
        后面也加一份空隙，整行看起来右偏。`text-indent` 补回同样的量才真正居中。
      -->
      <h1
        class="text-foreground text-center text-[clamp(34px,7.5vw,72px)] leading-none font-semibold tracking-[0.22em] uppercase [text-indent:0.22em] select-none"
      >
        {t().auth.appName}
      </h1>
      <p class="text-muted-foreground text-center text-sm text-balance">{t().auth.subtitle}</p>
    </header>

    <!-- 无卡片、无边框包壳：表单直接浮在粒子场上（对照 login-05 的「无框」） -->
    <form class="flex flex-col gap-6" onsubmit={submit} novalidate>
      <FieldGroup>
        {#if auth.phase === "email"}
          <!--
            ⭐ **邮箱 / 手机 两个 tab**（煊 2026-11-15）。

            ⚠️ 为什么用 tab 而不是「一个输入框自动识别」：
            自动识别要用户先打几个字符才看得出是哪种，中途行为会变
            （刚打 `138` 时算不算手机？）；tab 一眼就说清「有两种方式」。
          -->
          <div class="bg-muted text-muted-foreground grid grid-cols-2 gap-1 rounded-md p-1 text-sm">
            <button
              type="button"
              class={isEmail
                ? "bg-background text-foreground rounded-sm font-medium shadow-sm"
                : "rounded-sm"}
              onclick={() => switchChannel("email")}
            >
              {t().auth.channelEmail}
            </button>
            <!--
              ⚠️ 传的是 **`"sms"`** 不是 `"phone"` —— 这是投递通道，不是输入类型。
              见 `contract.ts::AuthChannel` 那段（曾经两处各定义一份，改一处漏一处）。
            -->
            <button
              type="button"
              class={!isEmail
                ? "bg-background text-foreground rounded-sm font-medium shadow-sm"
                : "rounded-sm"}
              onclick={() => switchChannel("sms")}
            >
              {t().auth.channelPhone}
            </button>
          </div>

          <Field>
            <FieldLabel for="auth-identifier">
              {isEmail ? t().auth.emailLabel : t().auth.phoneLabel}
            </FieldLabel>
            <Input
              id="auth-identifier"
              type={isEmail ? "email" : "tel"}
              name="identifier"
              autocomplete={isEmail ? "email" : "tel"}
              inputmode={isEmail ? "email" : "numeric"}
              placeholder={isEmail ? t().auth.emailPlaceholder : t().auth.phonePlaceholder}
              bind:value={identifier}
              /* ⚠️ 手机号顺手洗掉空格/横线（复制来的号码常带），邮箱不动 */
              oninput={(e) => {
                if (!isEmail) {
                  identifier = normalizePhoneInput((e.currentTarget as HTMLInputElement).value);
                }
              }}
              aria-invalid={errorText ? true : undefined}
              autofocus
            />
            {#if errorText}
              <FieldError>{errorText}</FieldError>
            {/if}
          </Field>

          <Field>
            <!--
              ⚠️ **不 disabled**（煊 2026-11-15 实测反馈）。

              第一版写成 `disabled={!identifierOk}`，效果是「没填就是灰的、点不了」。
              煊：「我也点不了」—— 他不知道要先填对格式。
              灰按钮把「为什么点不了」藏起来了。
              ⇒ 一直可点，点了才告诉你缺什么。跟浏览器原生表单一个脾气。
            -->
            <!--
              ⚠️ 等 Rust 回来的时候**必须禁用**：真会等 2-5 秒（真的在发邮件）。
              不禁用的话用户会连点，发三封邮件、三分钟后收到三条码。
            -->
            <Button type="submit" disabled={auth.busy}>
              {auth.busy ? t().auth.sending : t().auth.sendCode}
            </Button>
          </Field>
        {:else}
          <Field>
            <FieldLabel for="auth-code">{t().auth.codeLabel}</FieldLabel>
            <Input
              id="auth-code"
              name="code"
              inputmode="numeric"
              autocomplete="one-time-code"
              maxlength={CODE_LENGTH}
              bind:value={code}
              /*
               * ⚠️ 边打边洗，不是提交时再洗 —— 用户从邮件/短信里
               * 复制「您的验证码是 123456」粘进来时，这一步让它直接可用。
               */
              oninput={(e) => {
                code = normalizeCodeInput((e.currentTarget as HTMLInputElement).value);
              }}
              aria-invalid={errorText ? true : undefined}
              autofocus
            />
            <FieldDescription>{t().auth.codeSentTo(auth.identifier)}</FieldDescription>
            {#if errorText}
              <FieldError>{errorText}</FieldError>
            {/if}
          </Field>

          <Field>
            <Button type="submit" disabled={!codeOk || auth.busy}>
              {auth.busy ? t().auth.signingIn : t().auth.signIn}
            </Button>
          </Field>

          <div class="flex items-center justify-between gap-2">
            <!--
              ⭐ **倒计时不是按钮**（截图量出来的）

              第一版写的是 `<Button disabled>{n} 秒后可重新发送</Button>` ——
              截图一看几乎看不见：ghost 本身已经淡，再乘 disabled 的 opacity 0.5，
              剩一层灰，像坏掉了。

              ⇒ 正在倒计时的时候它**不是可操作的东西**，就别画成按钮。
            -->
            {#if secondsLeft > 0}
              <span class="text-muted-foreground px-2 text-xs tabular-nums">
                {t().auth.resendIn(secondsLeft)}
              </span>
            {:else}
              <Button type="button" variant="ghost" size="sm" disabled={auth.busy} onclick={sendCode}>
                {auth.busy ? t().auth.sending : t().auth.resendNow}
              </Button>
            {/if}
            <Button type="button" variant="ghost" size="sm" onclick={changeIdentifier}>
              {t().auth.changeEmail}
            </Button>
          </div>
        {/if}
      </FieldGroup>
    </form>

    {#if isDev}
      <!--
        ⭐ **dev 构建的「跳过登录」**（煊 2026-11-23）。

        ## 为什么需要它

        `tauri:dev` 的窗口**没有地址栏** —— `?skip-login=1` 那条逃生阀一直存在，
        但敲不进去。装 devtools 再手打 `location.search = …` 是可用但荒谬的流程。
        而实际后果是：dev 没配 `DGC_BASE_URL` ⇒ `authState` 返回未登录、
        发码直接 `misconfigured` ⇒ **一个能点的东西都没有，dev 完全进不去**。

        ## ⚠️ 它不破坏「release 里没有任何办法跳过登录」

        三道判据同时成立才出现：

        | 判据 | 谁给的 |
        |---|---|
        | `isDev === true` | Rust 的 `buildInfo`（同一个 `cfg!(dev)`） |
        | 真能跳过去还要 `?skip-login=1` | `login-gate.ts`，**只有 `isDev===true` 才认** |
        | `isDevBuild()` 读不到 ⇒ `null` ⇒ 这里不渲染 | 安全默认（拿不准按 release）|

        release 包里：`buildInfo.isDev === false` ⇒ 这一块**不渲染**；
        就算有人手动把 URL 改成 `?skip-login=1`，`decideLoginGate` 也不认。

        ⚠️ 上面这个条件块同时是 **i18n 闸门的豁免标记**（`check-i18n.mjs`
        认「条件表达式里带 isDev」这个形状）。把条件改成恒真，下面这堆中文
        立刻会被扫成「硬编码 UI 文案」而报错 ——
        **那条红灯就是「这些字真的只在 dev 出现」的机械证明。**

        ---

        ⚠️⚠️ **这段注释自己就踩过一个坑（2026-11-23 实测到）**：
        原来这里把那个 token 原样写了出来（花括号 + `#if` + isDev），
        而闸门在 `devDepth` 一经触发后就**整块 `continue`** ——
        于是这行注释**又把豁免重新拉了起来**，底下两行真文案被跳过。
        结果：把条件改成恒真，闸门**仍然是绿的**（假绿）。
        ⇒ 写「关于闸门自己的注释」时，不要把触发 token 原样写出来。
      -->
      <div class="border-border/60 mt-6 rounded-md border border-dashed p-3">
        <p class="text-muted-foreground text-xs leading-relaxed">
          tauri:dev · 没配 DGC_BASE_URL 时走本地模式（providers.toml）。
          登录服务连不上就别在这儿耗着了。
        </p>
        <Button
          id="dev-skip-login"
          type="button"
          variant="outline"
          size="sm"
          class="mt-2 w-full"
          onclick={skipLogin}
        >
          跳过登录 →
        </Button>
      </div>
    {/if}
  </div>
  {/if}

  <!--
    ═══════════ 背景：粒子场 ═══════════

    ⚠️ **DOM 顺序是有意的**：canvas 排在主列**后面**，所以主列的 `bind:this`
    先赋值、canvas 的 action 后初始化 —— 第一帧的暗区就已经对着登录框，
    不会先按窗口中心画一帧再跳过去。

    ⚠️ `pointer-events-none`：背景不接鼠标事件（扰动监听挂在 window 上）。
    ⚠️ `aria-hidden`：它是纯装饰，屏幕阅读器不该念它。
  -->
  <canvas
    use:loginField={{ focus: stackEl }}
    class="pointer-events-none absolute inset-0 size-full"
    aria-hidden="true"
  ></canvas>
</div>
