<script lang="ts">
  /**
   * ⭐ **登录页**（issue #552）—— 全屏。
   *
   * > 煊 2026-11-15：「legion 的设计里用户不登录就不能进入主界面，
   * > 所以这个登录是个完全全屏页面。退出登录也是回到这个页面。」
   *
   * ## ⚠️ 这一页**没有挂到启动流程上**（煊 2026-11-15 拍板）
   *
   * 看它：`http://localhost:1420/?login=1`
   *
   * 理由见 `main.ts` 那段长注释 —— 一句话：**登录还是 mock 的，
   * 不能让它挡在主路径上**（万一打包后 mock 坏了，用户就再也进不去）。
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
   * ⚠️ **后端现在只有 email 一条**：`dgc_account.rs::request_code()` 里
   * 路径写死 `/v1/auth/email/code`、`channel` 写死 `"email"`。
   * 手机那条要接线时得后端先补 —— 见 `auth/state.svelte.ts` 的 `AuthChannel`。
   */

  import GalleryVerticalEnd from "@lucide/svelte/icons/gallery-vertical-end";
  import { Field, FieldDescription, FieldError, FieldGroup, FieldLabel } from "$lib/components/ui/field/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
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

  let { auth }: { auth: AuthStore } = $props();

  let identifier = $state("");
  let code = $state("");
  /** 格式错误提示（**不是**服务端错误 —— 这版没有服务端） */
  let error = $state("");
  /** 重发倒计时剩余秒数（0 = 可以点） */
  let secondsLeft = $state(0);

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
    error = "";
  }

  function startCountdown() {
    secondsLeft = RESEND_SECONDS;
  }

  function sendCode() {
    if (!identifierOk) {
      error = isEmail ? t().auth.emailInvalid : t().auth.phoneInvalid;
      return;
    }
    error = "";
    auth.requestCode(identifier);
    startCountdown();
  }

  function submit(e: SubmitEvent) {
    e.preventDefault();
    if (auth.phase === "email") {
      sendCode();
      return;
    }
    if (!codeOk) {
      error = t().auth.codeInvalid;
      return;
    }
    error = "";
    auth.signIn();
  }

  function changeIdentifier() {
    error = "";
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
          <GalleryVerticalEnd class="size-4" />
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
                <button
                  type="button"
                  class={!isEmail
                    ? "bg-background text-foreground rounded-sm font-medium shadow-sm"
                    : "rounded-sm"}
                  onclick={() => switchChannel("phone")}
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
                  aria-invalid={error ? true : undefined}
                  autofocus
                />
                {#if error}
                  <FieldError>{error}</FieldError>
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
                <Button type="submit">{t().auth.sendCode}</Button>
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
                  aria-invalid={error ? true : undefined}
                  autofocus
                />
                <FieldDescription>{t().auth.codeSentTo(auth.identifier)}</FieldDescription>
                {#if error}
                  <FieldError>{error}</FieldError>
                {/if}
              </Field>

              <Field>
                <Button type="submit" disabled={!codeOk}>{t().auth.signIn}</Button>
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
                  <Button type="button" variant="ghost" size="sm" onclick={sendCode}>
                    {t().auth.resendNow}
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
