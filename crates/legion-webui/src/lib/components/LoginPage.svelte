<script lang="ts">
  /**
   * ⭐ **登录页**（issue #552）—— 全屏。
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
   * ## 骨架来自 shadcn-svelte 官方 `login-02`，**但表单内容不是**
   *
   * 官方那两块（`login-02/+page.svelte` + `login-form.svelte`）的布局原样保留：
   * `grid min-h-svh lg:grid-cols-2`，左表单右视觉，`max-w-xs` 的窄列。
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

  import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from "$lib/components/ui/field/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { LEGION_MARK } from "$lib/components/icons";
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

  let { auth }: { auth: AuthStore } = $props();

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
    // 失败时 `auth.error` 会有值，界面据此显示文案；成功则 Root 直接切走
    await auth.signIn(code);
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
-->
<div class="bg-background grid min-h-svh lg:grid-cols-2">
  <!-- ═══════════ 左：表单 ═══════════ -->
  <div class="flex flex-col gap-4 p-6 md:p-10">
    <!--
      ⚠️ 官方的 logo 是个 `<a href="##">` —— 那个链接**没有目的地**（点了什么都不发生）。
      这里改成 `<div>`：不画一个假的链接，比画一个点了没反应的更像话。
    -->
    <div class="flex justify-center gap-2 md:justify-start">
      <div class="flex items-center gap-2 font-medium">
        <div
          class="bg-primary text-primary-foreground flex size-6 items-center justify-center rounded-md"
        >
          <!-- 品牌标记，形状在 `$lib/components/icons`（同侧栏那张卡片） -->
          <span class="size-4 [&>svg]:size-full">{@html LEGION_MARK}</span>
        </div>
        {t().auth.appName}
      </div>
    </div>

    <div class="flex flex-1 items-center justify-center">
      <div class="w-full max-w-xs">
        <form class="flex flex-col gap-6" onsubmit={submit} novalidate>
          <FieldGroup>
            <div class="flex flex-col items-center gap-1 text-center">
              <h1 class="text-2xl font-bold">{t().auth.title}</h1>
              <p class="text-muted-foreground text-sm text-balance">{t().auth.subtitle}</p>
            </div>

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
                  <Button
                    type="button"
                    variant="ghost"
                    size="sm"
                    disabled={auth.busy}
                    onclick={sendCode}
                  >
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
      </div>
    </div>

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

        ⚠️ 上面这个 `#if` 块同时是 **i18n 闸门的豁免标记**（`check-i18n.mjs`
        认「`#if` 表达式里带 isDev」这个形状）。把条件改成恒真，下面这堆中文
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
      <div class="border-border/60 rounded-md border border-dashed p-3">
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

  <!--
    ═══════════ 右：**先留空**（煊 2026-11-15 定）═══════════

    > 右半边留空，将来确定了要放什么图再补就好了。

    ⇒ 不放水印、不放占位图、不放任何图标。就是一块 `--sunken` 的静区。

    ## ⚠️ 为什么还是不能直接删这个 div

    - 两栅骨架本身就是定稿的一部分（左表单右视觉），删了左半边会拉到整屏，
      那是一个**不同的设计**，不是这一稿。
    - 这个 div 就是将来放图的那个坑 —— 现在它只是空着，不是不存在。

    ## ⚠️ 底色用 `--sunken` 不是 `--muted`（截图量出来的）

    官方 login-02 用 `bg-muted`。深色下 `--muted` 比 `--background` 亮好几档，
    一块占半屏的灰底**比左边的表单还抢眼** —— 主角反了。

    ⚠️ 跟 #527 那条分界线是同一个教训：**底色差 8 个灰阶够分区，
       但不够做“视觉重心”**。

    ⚠️ `border-l` 保留 —— 没有它两块同色区在中间会“糊”成一块。
  -->
  <div class="bg-[var(--sunken)] relative hidden overflow-hidden border-l lg:block">
    <!-- 将来放图的地方（现在故意是空的，见上面） -->
  </div>
</div>
