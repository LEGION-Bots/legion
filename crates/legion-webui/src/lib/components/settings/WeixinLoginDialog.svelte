<!--
  ⭐ 扫码登录微信的对话框（2026-11-29）

  # 这个对话框要解决的两件真事

  ## ① `qrcode_img_content` 名字带 img，内容是 URL

  上游返回的是：

  ```json
  {"qrcode":"ce0896…","qrcode_img_content":"https://liteapp.weixin.qq.com/q/7GiQu1?qrcode=…"}
  ```

  ⚠️ 直接塞进 `<img src>` 会显示成一张坏图（**而且不报错**，就是一片空白 ——
     跟「图片加载慢」长得一样）。所以这里拿它当**文本**，用 `qrcode` 包重新
     编码成一张真的二维码图。

  ## ② 绑给谁必须写在脸上

  用户是在「阿德」的页上点的「连接微信」，号就归阿德 —— 微信息也只投给阿德。
  不说的话他会以为「登了就是我的」，然后发现消息跑到别的伙伴那去了，
  而这**不会报任何错**。

  # ⭐ 登录成功 → **不用重启**（2026-11-29）

  扫码成功那一刻 `secrets/ilink_bot_token` 写好了，然后后端直接热重载：
  停旧循环（join 到底）→ 现读盘装配新的。所以 `done` 之后有两种结局：

  | `needsRestart` | 界面 |
  |---|---|
  | `false` | 「已生效 —— 现在就能收发微信了」 |
  | `true` | 「已保存，但没自动生效 —— 重启才生效」+ `applyError` 原话 |

  ⚠️ **两种都要说**：只写「登录成功」然后静默不生效，就是本单要修的那个 bug；
     只写「已生效」而不告诉失败的真相，就是另一种静默。
-->
<script lang="ts">
  import { onDestroy } from "svelte";
  import QRCode from "qrcode";
  import { ipc } from "$lib/ipc";
  import { t } from "$lib/i18n/index.svelte";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { Button } from "$lib/components/ui/button/index.js";

  let {
    open = $bindable(false),
    agentId,
    agentName,
    /** 落盘成功之后调 —— 父组件用它重新查绑定状态 */
    onDone,
  }: {
    open?: boolean;
    agentId: string;
    agentName: string;
    onDone?: () => void;
  } = $props();

  /**
   * 这一步走到哪了。
   *
   * ⚠️ 每个值对应**一句不同的话**。合并成「加载中 / 好了」的代价是：
   *    二维码过期了用户还在盯着屏幕等，而它永远不会好了。
   */
  type Phase =
    | "starting" // 正在要二维码
    | "qr" // 有二维码，等人扫
    | "scanned" // 扫了，等他点确认
    | "applying" // 凭据已落盘，正在停旧循环 + 起新的（最长几十秒）
    | "applied" // 热生效成功 —— 现在真能收发了
    | "confirmed" // 落盘了，但热生效失败 ⇒ 得重启
    | "expired"
    | "needVerifyCode"
    | "alreadyBound"
    | "error";

  let phase = $state<Phase>("starting");
  let qrDataUrl = $state<string | null>(null);
  let errorText = $state<string | null>(null);
  /** 热生效失败的原因（只有 `confirmed` 那一格用）。 */
  let applyError = $state<string | null>(null);
  /** 会话 id。⚠️ 收到第一条事件才认下来 —— 见下面 `start()` 的注释。 */
  let loginId: string | null = null;
  let unlisten: (() => void) | null = null;

  /** 把 URL 编成二维码。PNG data URL，直接给 `<img src>`。 */
  async function renderQr(url: string) {
    try {
      // margin 1：默认 4 的白边在这个卡片里太空。width 220：够扫，不占满一屏。
      qrDataUrl = await QRCode.toDataURL(url, { margin: 1, width: 220 });
    } catch (e) {
      // ⚠️ 编码失败是**我们这边**的问题（URL 太长 / 库坏了），不是「二维码过期」。
      //    混成同一个界面会让用户反复点「换一张」而每次都一样。
      phase = "error";
      errorText = e instanceof Error ? e.message : String(e);
    }
  }

  function reset() {
    phase = "starting";
    qrDataUrl = null;
    errorText = null;
    applyError = null;
    loginId = null;
  }

  async function start() {
    reset();
    unlisten?.();
    unlisten = null;

    // ⚠️ **先订阅，再发起**。
    //
    // 反过来的话有一个真实的竞态：`weixin_login_start` 返回时后台线程
    // 可能已经把 `qr` 事件 emit 出来了（最快几十毫秒），而那时我们还没开始听
    // ⇒ 界面永远停在「正在要二维码」。这个 bug 在本地跑不一定复现，
    // 在慢机器上必现。
    //
    // 代价：订阅的时候还不知道 `loginId`。所以第一条事件到了才认下来，
    // 之后只认这一个（`loginId` 非 null 时严格比对）。
    unlisten = await ipc.listen("weixin:login", (payload: unknown) => {
      const p = payload as {
        loginId?: string;
        kind?: string;
        content?: string;
        status?: string;
        message?: string;
      };
      if (!p?.loginId || !p.kind) return;
      if (loginId === null) {
        loginId = p.loginId; // 第一条 —— 认下
      } else if (p.loginId !== loginId) {
        return; // 别的会话（比如上一次没取消干净的）
      }

      switch (p.kind) {
        case "qr":
          phase = "qr";
          if (p.content) void renderQr(p.content);
          break;
        case "status":
          switch (p.status) {
            case "scaned":
              phase = "scanned";
              break;
            case "applying":
              phase = "applying";
              break;
            case "expired":
              phase = "expired";
              break;
            case "bindedRedirect":
              phase = "alreadyBound";
              break;
            case "needVerifyCode":
              phase = "needVerifyCode";
              break;
            case "unknown":
              phase = "error";
              errorText = t().settings.loginUnknownStatus(p.status);
              break;
          }
          break;
        case "done": {
          const d = payload as { needsRestart?: boolean; applyError?: string | null };
          if (d.needsRestart) {
            // 落盘了，但热生效失败 —— 那句「重启」现在才是真的
            phase = "confirmed";
            applyError = d.applyError ?? null;
          } else {
            phase = "applied";
          }
          onDone?.();
          break;
        }
        case "error":
          phase = "error";
          errorText = p.message ?? t().settings.loginQrFailed;
          break;
        case "cancelled":
          // 我们自己点的取消 —— 界面已经在关了，不用改 phase
          break;
      }
    });

    try {
      const r = await ipc.call("weixinLoginStart", { agentId });
      // ⚠️ 如果事件比这个返回还早到，`loginId` 已经被填上了 —— 别覆盖它
      //    （覆盖了之后后续事件全部对不上，界面卡在二维码上永远不动）。
      if (loginId === null) loginId = r.loginId;
    } catch (e) {
      phase = "error";
      errorText = e instanceof Error ? e.message : String(e);
    }
  }

  /** 关掉：取消后端那个还在轮询的线程。 */
  async function close() {
    const id = loginId;
    open = false;
    unlisten?.();
    unlisten = null;
    // ⚠️ 后端 `poll` 一次最长阻塞 35 秒，不取消的话关掉之后它还在打上游。
    if (id) {
      try {
        await ipc.call("weixinLoginCancel", { loginId: id });
      } catch {
        // 取消失败不影响用户 —— 那个线程最多等到二维码过期就自己退了
      }
    }
  }

  $effect(() => {
    if (open) void start();
    return () => {
      unlisten?.();
      unlisten = null;
    };
  });

  onDestroy(() => {
    unlisten?.();
    unlisten = null;
  });

  function statusText(p: Phase): string {
    switch (p) {
      case "starting":
        return t().settings.partnersLoading;
      case "qr":
        return t().settings.loginWaiting;
      case "scanned":
        return t().settings.loginScanned;
      case "applying":
        return t().settings.loginApplying;
      case "applied":
        return t().settings.loginApplied;
      case "confirmed":
        // 落盘了，但热生效失败 —— 原因优先于笼统的「重启吧」
        return applyError ? t().settings.loginApplyFailed(applyError) : t().settings.loginRestartNote;
      case "expired":
        return t().settings.loginExpired;
      case "needVerifyCode":
        return t().settings.loginNeedVerifyCode;
      case "alreadyBound":
        return t().settings.loginAlreadyBound;
      case "error":
        return errorText ?? t().settings.loginQrFailed;
    }
  }
</script>

<Dialog.Root bind:open onOpenChange={(v) => !v && void close()}>
  <Dialog.Content class="sm:max-w-sm" data-testid="weixin-login-dialog">
    <Dialog.Header>
      <Dialog.Title>{t().settings.loginTitle}</Dialog.Title>
      <Dialog.Description>{t().settings.loginBindNote(agentName)}</Dialog.Description>
    </Dialog.Header>

    <div class="flex flex-col items-center gap-3 py-2">
      {#if phase === "qr" || phase === "scanned"}
        {#if qrDataUrl}
          <!-- ⚠️ 白底是必须的：二维码是深色模块 + 白色静区，透明底扫不出来 -->
          <div class="rounded-lg bg-white p-2" data-testid="weixin-qr-wrap">
            <img
              src={qrDataUrl}
              alt={t().settings.loginScanHint}
              class="block size-[220px]"
              data-testid="weixin-qr"
            />
          </div>
        {:else}
          <div class="bg-muted size-[220px] animate-pulse rounded-lg"></div>
        {/if}
        <span class="text-muted-foreground text-[12.5px]">{t().settings.loginScanHint}</span>
      {/if}

      {#if phase === "applied"}
        <div
          class="flex w-full flex-col gap-1 rounded-lg bg-emerald-500/10 px-3 py-2.5"
          data-testid="weixin-login-applied"
        >
          <span class="text-[13px] font-medium text-emerald-600 dark:text-emerald-400">
            {t().settings.loginConfirmed}
          </span>
          <!-- ⚠️ 这是常态路径 —— 不出现「重启」两个字 -->
          <span class="text-muted-foreground text-[12px] leading-relaxed">
            {t().settings.loginApplied}
          </span>
        </div>
      {/if}

      {#if phase === "confirmed"}
        <div
          class="flex w-full flex-col gap-1 rounded-lg bg-amber-500/10 px-3 py-2.5"
          data-testid="weixin-login-done"
        >
          <span class="text-[13px] font-medium text-amber-600 dark:text-amber-400">
            {t().settings.loginConfirmed}
          </span>
          <!-- ⚠️ 只有热生效真的失败时才走到这里，而且把原因一并给出来 -->
          <span class="text-muted-foreground text-[12px] leading-relaxed">
            {applyError
              ? t().settings.loginApplyFailed(applyError)
              : t().settings.loginRestartNote}
          </span>
        </div>
      {/if}

      <span
        class="text-[12.5px] {phase === 'error'
          ? 'text-destructive'
          : phase === 'expired' || phase === 'alreadyBound' || phase === 'needVerifyCode'
            ? 'text-amber-600 dark:text-amber-400'
            : 'text-muted-foreground'}"
        data-testid="weixin-login-status"
      >
        {statusText(phase)}
      </span>
    </div>

    <Dialog.Footer>
      {#if phase === "expired" || phase === "error"}
        <Button
          variant="outline"
          size="sm"
          data-testid="weixin-login-retry"
          onclick={() => void start()}
        >
          {t().settings.loginExpiredRetry}
        </Button>
      {/if}
      <Button variant="ghost" size="sm" data-testid="weixin-login-close" onclick={() => void close()}>
        {t().settings.loginCancel}
      </Button>
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
