<script lang="ts">
  /**
   * ⭐ **登录页**（issue #552）—— 全屏，不登录进不去主界面。
   *
   * > 煊 2026-11-15：「legion 的设计里用户不登录就不能进入主界面，
   * > 所以这个登录是个完全全屏页面。退出登录也是回到这个页面。」
   *
   * ## 骨架来自 shadcn-svelte 官方 `login-02`，**但表单内容不是**
   *
   * 官方那两块（`login-02/+page.svelte` + `login-form.svelte`）的布局原样保留：
   * `grid min-h-svh lg:grid-cols-2`，左表单右视觉，`max-w-xs` 的窄列。
   *
   * ## ⚠️⚠️ 表单**重写了**，因为官方那版里四个动作 legion 一个都没有
   *
   * 我打开 `/view/login-02` 看了它渲染出来的真实 DOM，它有：
   *
   * | 官方有 | legion 实际 |
   * |---|---|
   * | Email + **Password** | **没有密码** —— 邮箱验证码，两段式 |
   * | Login with **GitHub** | 没有 OAuth |
   * | **Forgot your password?** | 不成立（没有密码可忘） |
   * | Don't have an account? **Sign up** | **不成立** —— `login()` 是首次自动建号 |
   *
   * ⇒ 照抄会得到一个**语义全错的页面**：用户填密码、点 GitHub、找注册入口，
   *    三个动作背后都没有东西。所以中间那截换成了：
   *
   * ```
   * ① 邮箱 → [发送验证码]
   * ② 验证码（6 位）→ [登录]       ← 带重发倒计时
   * ```
   *
   * ## ⚠️ 这一版**没有接线**（刻意的）
   *
   * 状态全在 `$lib/auth/state.svelte.ts`，那里是 mock。后端其实早就通了
   * （`dgc_account.rs`），缺的是 IPC 契约。见那个文件头的对照表。
   *
   * ## ⚠️ 为什么是**两个阶段**而不是一个表单里放两个输入框
   *
   * 因为「验证码」这个输入框在没发码之前**没有意义** —— 同时摆出来，
   * 用户会先盯着验证码框想「这码哪来的」。分两步是让顺序自己说话。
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
    isEmailShaped,
    normalizeCodeInput,
    type AuthStore,
  } from "$lib/auth/state.svelte";

  let { auth }: { auth: AuthStore } = $props();

  let email = $state("");
  let code = $state("");
  /** 格式错误提示（**不是**服务端错误 —— 这版没有服务端） */
  let error = $state("");
  /** 重发倒计时剩余秒数（0 = 可以点） */
  let secondsLeft = $state(0);

  const emailOk = $derived(isEmailShaped(email));
  const codeOk = $derived(isCodeShaped(code));

  /**
   * 倒计时。
   *
   * ⚠️ 用 `$effect` 的清理函数停掉 interval —— 组件卸载（登录成功切走）时
   *    必须停，否则它会在后台一秒一次地写一个已经没人看的 `$state`。
   */
  $effect(() => {
    if (secondsLeft <= 0) return;
    const id = setTimeout(() => {
      secondsLeft -= 1;
    }, 1000);
    return () => clearTimeout(id);
  });

  function startCountdown() {
    secondsLeft = RESEND_SECONDS;
  }

  function sendCode() {
    if (!emailOk) {
      error = t().auth.emailInvalid;
      return;
    }
    error = "";
    auth.requestCode(email);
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

  function changeEmail() {
    error = "";
    code = "";
    auth.backToEmail();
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
              <Field>
                <FieldLabel for="auth-email">{t().auth.emailLabel}</FieldLabel>
                <Input
                  id="auth-email"
                  type="email"
                  name="email"
                  autocomplete="email"
                  inputmode="email"
                  placeholder={t().auth.emailPlaceholder}
                  bind:value={email}
                  aria-invalid={error ? true : undefined}
                  autofocus
                />
                {#if error}
                  <FieldError>{error}</FieldError>
                {/if}
              </Field>

              <Field>
                <Button type="submit" disabled={!emailOk}>{t().auth.sendCode}</Button>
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
                  placeholder={"0".repeat(CODE_LENGTH)}
                  bind:value={code}
                  /*
                   * ⚠️ 边打边洗，不是提交时再洗 —— 用户从邮件里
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
                  ⭐ **倒计时不是按钮**（2026-11-15 截图量出来的）

                  第一版写的是 `<Button disabled>{n} 秒后可重新发送</Button>` ——
                  截图一看几乎看不见：ghost 本身已经淡，再乘 disabled 的 opacity 0.5，
                  剩一层灰，像坏掉了。

                  ⇒ 正在倒计时的时候它**不是可操作的东西**，就别画成按钮。
                  静文本（`text-muted-foreground`）+ 真按钮，两种状态形状不同。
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
                <Button type="button" variant="ghost" size="sm" onclick={changeEmail}>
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
    ═══════════ 右：视觉 ═══════════

    ⚠️ **这里是占位，等煊定**（issue #552 §7 待拍第 1 条）。
       官方 login-02 这半边是 `<img src="/placeholder.svg">` —— legion 里没有那个资源。
       我不编营销文案（「让 AI 成为你的伙伴」那种），所以只放一个极淡的应用标记：
       看得出「这半边是故意留白的」，又不假装它已经是最终设计。
  -->
  <!--
    ═══════════ 右：**先留空**（煊 2026-11-15 定）═══════════

    > 右半边留空，将来确定了要放什么图再补就好了。

    ⇒ 不放水印、不放占位图、不放任何图标。就是一块 `--sunken` 的静区。

    ## ⚠️ 为什么还是不能直接删这个 div

    两个理由：
    - 两栅骨架本身就是定稿的一部分（左表单右视觉），删了左半边会拉到整屏，
      那是一个**不同的设计**，不是这一稿。
    - 这个 div 就是将来放图的那个坑 —— 现在它只是空着，不是不存在。

    ## ⚠️ 底色用 `--sunken` 不是 `--muted`（之前截图量出来的）

    官方 login-02 用 `bg-muted`。深色下 `--muted` 比 `--background` 亮好几档，
    一块占半屏的灰底**比左边的表单还抢眼** —— 主角反了。

    `--sunken`（暗 `#101015` vs 底 `#08080a`）差 8 个灰阶：
    看得见「这是另一块地方」，但它不抢眼。

    ⚠️ 跟 #527 那条分界线是同一个教训：**底色差 8 个灰阶够分区，
       但不够做“视觉重心”**。要抢眼得靠内容，不靠底色。

    ⚠️ `border-l` 保留 —— 没有它两块同色区在中间会“糊”成一块，
       看不出是两栅。
  -->
  <div class="bg-[var(--sunken)] relative hidden overflow-hidden border-l lg:block">
    <!-- 将来放图的地方（现在故意是空的，见上面） -->
  </div>
</div>
