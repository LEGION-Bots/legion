<script lang="ts">
  /**
   * ⭐ **更新弹窗**（#700 S4b）—— 四段式：有新版 → 下载 → 下载完 → 安装。
   *
   * ## 为什么是「点一下再装」而不是静默自动装
   *
   * 煊 2026-12-02 拍板：**不做静默自动装**。理由不是技术，是分寸 ——
   * 替换用户正在用的程序、还可能弹一次系统密码框，这件事得让他自己点头。
   *
   * 顺带它也解决了一个真问题：**安装这一步在三平台上不一样**
   * （Windows 关应用弹 UAC / Linux 弹 polkit 密码框 / mac 换 .app 后重启）。
   * 静默装的话，用户会在毫无预期的时候看到「legion 消失了」。
   *
   * ## 更新公告就长在这个框里
   *
   * 不发单独的通知 —— `latest.json` 里本来就有 `notes`（发版时 release body 的
   * `## 用户可见` 那一节），把它和「有新版本」放一起，用户在一个地方看全。
   *
   * ## ⚠️ 关掉弹窗 ≠ 放弃更新
   *
   * 下载完（`downloaded`）之后按 Esc 关掉，包**还在内存里**，再点菜单项能继续装。
   * 真放弃要显式点「以后再说」（那会调 `updateDiscard` 把几十 MB 还回去）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { updater } from "./store.svelte";
  import {
    alarming,
    formatBytes,
    formatReleaseDate,
    progressPercent,
    retryable,
  } from "./model";

  const state = $derived(updater.state);
  const tt = $derived(t().update);

  /** 下载百分比（`null` = 服务器没给总量） */
  const percent = $derived(
    state.phase === "downloading" ? progressPercent(state.downloaded, state.total) : null,
  );

  /**
   * 失败时那句主文案 —— 按原因分开写。
   *
   * ⚠️ 不用 `message` 当主文案：那是给排障的人看的（里面有 `minisign`、
   * `extract_path` 这种词）。用户看的是「我现在该干什么」。
   */
  const failureText = $derived.by(() => {
    if (state.phase !== "failed") return "";
    switch (state.reason) {
      case "not_configured":
        return tt.failNotConfigured;
      case "network":
        return tt.failNetwork;
      case "bad_signature":
        return tt.failBadSignature;
      case "unsupported_platform":
        return tt.failUnsupportedPlatform;
      case "install_failed":
        return tt.failInstallFailed;
      case "unknown":
        return tt.failUnknown;
      default:
        return tt.failUnknown;
    }
  });

  /** `installing` 期间禁止关窗 —— 用户会以为点了取消，其实装到一半 */
  const closable = $derived(state.phase !== "installing");
</script>

<Dialog.Root
  open={updater.isOpen}
  onOpenChange={(v) => {
    if (!v) updater.close();
  }}
>
  <Dialog.Content class="sm:max-w-lg" data-testid="update-dialog">
    <Dialog.Header>
      <Dialog.Title>{tt.dialogTitle}</Dialog.Title>
      {#if state.phase === "available"}
        <Dialog.Description>{tt.availableTitle(state.version)}</Dialog.Description>
      {:else if state.phase === "up-to-date"}
        <Dialog.Description>{tt.upToDate(state.current)}</Dialog.Description>
      {:else if state.phase === "downloaded"}
        <Dialog.Description>{tt.downloadedHint(formatBytes(state.size))}</Dialog.Description>
      {:else if state.phase === "installed"}
        <Dialog.Description>{tt.installedTitle(state.version)}</Dialog.Description>
      {:else if state.phase === "failed"}
        <Dialog.Description>{failureText}</Dialog.Description>
      {:else if state.phase === "cancelled"}
        <Dialog.Description>{tt.cancelled}</Dialog.Description>
      {/if}
    </Dialog.Header>

    <div class="flex flex-col gap-3 py-1 text-sm">
      {#if state.phase === "checking"}
        <p class="text-muted-foreground" data-testid="update-checking">{tt.checking}</p>
      {:else if state.phase === "available"}
        {#if state.date !== null}
          <p class="text-muted-foreground text-xs">
            {tt.releasedOn(formatReleaseDate(state.date) ?? "")}
          </p>
        {/if}
        <div class="flex flex-col gap-1">
          <p class="text-xs font-medium">{tt.notesHeading}</p>
          {#if state.notes}
            <!--
              ⚠️ `whitespace-pre-wrap`：notes 是 markdown 列表文本（`- xxx` 换行排开），
              不保留换行会挤成一坨。这里**不渲染 markdown**：它是发版时人写的两三条，
              为它引一个渲染器 + 一份 XSS 面的成本不值。
            -->
            <pre
              class="bg-muted/40 max-h-64 overflow-auto rounded-md p-2 text-xs whitespace-pre-wrap"
              data-testid="update-notes">{state.notes}</pre>
          {:else}
            <!-- 没写就是没写 —— 别渲染空白或转圈 -->
            <p class="text-muted-foreground text-xs" data-testid="update-no-notes">{tt.noNotes}</p>
          {/if}
        </div>
      {:else if state.phase === "downloading"}
        <div class="flex flex-col gap-1.5" data-testid="update-downloading">
          <p class="text-muted-foreground text-xs">
            {percent !== null
              ? tt.downloading(`${percent}%`)
              : tt.downloadingUnknown(formatBytes(state.downloaded))}
          </p>
          <div class="bg-muted h-1.5 w-full overflow-hidden rounded-full">
            <div
              class="bg-primary h-full transition-[width] duration-200"
              style="width: {percent ?? 0}%"
            ></div>
          </div>
          {#if state.total !== null}
            <p class="text-muted-foreground text-[0.7rem]">
              {formatBytes(state.downloaded)} / {formatBytes(state.total)}
            </p>
          {/if}
        </div>
      {:else if state.phase === "installing"}
        <div class="flex flex-col gap-1" data-testid="update-installing">
          <p>{tt.installing}</p>
          <p class="text-muted-foreground text-xs">{tt.installingHint}</p>
          <p class="text-muted-foreground text-xs">{tt.installingHintQuit}</p>
        </div>
      {:else if state.phase === "installed"}
        <p class="text-muted-foreground text-xs" data-testid="update-installed">
          {tt.installedHint}
        </p>
      {:else if state.phase === "failed"}
        <div
          class={alarming(state.reason)
            ? "border-destructive/40 bg-destructive/5 text-destructive rounded-md border p-2 text-xs"
            : "border-border bg-muted/40 text-muted-foreground rounded-md border p-2 text-xs"}
          data-testid="update-failure"
          data-reason={state.reason}
        >
          {failureText}
        </div>
        <!-- 原始错误：给要报 bug 的人。不默认展开（正常人不需要看） -->
        <details class="text-muted-foreground text-xs">
          <summary class="cursor-pointer select-none">{tt.detailToggle}</summary>
          <pre class="mt-1 whitespace-pre-wrap break-all" data-testid="update-failure-raw"
            >{state.message}</pre>
        </details>
      {/if}
    </div>

    <Dialog.Footer>
      {#if state.phase === "available"}
        <Button variant="outline" onclick={() => void updater.discard()} data-testid="update-later">
          {tt.later}
        </Button>
        <Button onclick={() => void updater.download()} data-testid="update-download">
          {tt.download}
        </Button>
      {:else if state.phase === "downloaded"}
        <Button variant="outline" onclick={() => void updater.discard()} data-testid="update-later">
          {tt.later}
        </Button>
        <Button onclick={() => void updater.install()} data-testid="update-install">
          {tt.installNow}
        </Button>
      {:else if state.phase === "installed"}
        <Button variant="outline" onclick={() => updater.close()} data-testid="update-close">
          {tt.close}
        </Button>
        <Button onclick={() => updater.relaunch()} data-testid="update-relaunch">
          {tt.relaunch}
        </Button>
      {:else if state.phase === "failed"}
        <Button
          variant="outline"
          onclick={() => updater.close()}
          data-testid="update-close"
        >
          {tt.close}
        </Button>
        <!-- ⚠️ 只在「重试有意义」时给这个按钮：见 model.ts 的 `retryable` -->
        {#if retryable(state.reason)}
          <Button onclick={() => void updater.check(true)} data-testid="update-retry">
            {tt.retry}
          </Button>
        {/if}
      {:else if state.phase !== "installing" && state.phase !== "downloading"}
        <Button
          variant="outline"
          onclick={() => updater.close()}
          data-testid="update-close"
          disabled={!closable}
        >
          {tt.close}
        </Button>
      {/if}
    </Dialog.Footer>
  </Dialog.Content>
</Dialog.Root>
