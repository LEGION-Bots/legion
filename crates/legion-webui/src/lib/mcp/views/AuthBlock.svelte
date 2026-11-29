<!--
  ⭐⭐ **授权那一块**（#1058 阶段 3a-2）—— 展开体里唯一的授权入口。

  # 为什么入口在这里，不在安装弹窗里

  | 理由 | 具体 |
  |---|---|
  | 票是 **(server, owner) 的** | `t1.linear` 和公共的 `linear` 是两条记录、两份凭证；弹窗只选一次归属 |
  | 装的人不一定是点「同意」的人 | agent 通过 `legion-mcp install` 装的（owner=t1），而点同意必须是人 |
  | 授权是**持续状态** | pending 要等人两分钟、failed 要能重试、connected 要能断开 —— 弹窗提交完就没了 |

  # ⚠️ 这里**只有渲染**，判据全在 `model.ts`

  `canConnect` / `canRetryAuth` / `canDisconnectAuth` / `authExpiryKind` /
  `authVsCapabilityNote` 都有单测。组件里写 `{#if auth.state === "failed" && auth.retryable}`
  这种判断就再也验不了了 —— 而它恰好是最容易写错的那类（见 #1058 起点的教训）。
-->
<script lang="ts">
  import { Button } from "$lib/components/ui/button/index.js";
  import { t } from "$lib/i18n/index.svelte";
  import type { McpAuthStage, McpServerView } from "$lib/ipc/contract";

  import {
    authExpiryKind,
    authVsCapabilityNote,
    canCancelAuth,
    canConnect,
    canDisconnectAuth,
    canRetryAuth,
    shouldShowAuthBlock,
  } from "../model";
  import { mcpStore } from "../store.svelte";

  let { server }: { server: McpServerView } = $props();

  const auth = $derived(mcpStore.authOf(server.id));
  const busy = $derived(mcpStore.authingId === server.id);
  const beginError = $derived(mcpStore.authError);
  /**
   * 上一次断开的撤销结果。
   *
   * ⚠️ 它是**独立于 `auth` 的一条信息**：断开之后 `auth` 已经是 `idle`，
   * 而「对方那边撤没撤」只有这里知道。不显示的话，用户以为断干净了。
   */
  const revoked = $derived(mcpStore.revocationOf(server.id));

  /**
   * 这块要不要出现。
   *
   * `canConnect()` 回答「它要不要登录」，`auth` 回答「票在不在」——
   * 两者任一成立都该显示：只靠前者的话，一个**刚连上**（capability 已刷新成
   * fetched）的 server 会突然把「已连接 / 断开」整块藏掉，用户想断开都找不到入口。
   *
   * ⚠️⭐ **第三条：有撤销消息要报。**
   *
   * 这一条是快通道真点出来的：点完「断开」之后，重连把 `capability` 刷成
   * `fetched: true, needsAuth: false`，而 `auth` 已经是 `idle` ⇒ 前两条都不成立
   * ⇒ **整块消失**。于是「对方那边可能还挂着这个应用」那句——这一单加的唯一
   * 一条用户自己看不到的信息——**一次都显示不出来**。
   */
  const show = $derived(shouldShowAuthBlock(server, auth, revoked));

  /** 票在、对方还认不认（两个轴的交叉点） */
  const crossNote = $derived(authVsCapabilityNote(auth, server.capability));

  function stageLabel(s: McpAuthStage): string {
    const m = t().mcp;
    switch (s) {
      case "discovery":
        return m.authStageDiscovery;
      case "bind":
        return m.authStageBind;
      case "waiting":
        return m.authStageWaiting;
      case "exchange":
        return m.authStageExchange;
      case "store":
        return m.authStageStore;
      case "internal":
        return m.authStageInternal;
    }
  }

  /**
   * 有效期那一句。
   *
   * ⚠️ 四档都是**不同的字**，尤其：
   * - `unknown` 是「对方没给」，不是「永不过期」
   * - `expired` 必须说出来 —— 否则用户对着一排空工具找不到线索
   */
  function expiryText(expiresAt: number | null): string {
    const m = t().mcp;
    switch (authExpiryKind(expiresAt, Math.floor(Date.now() / 1000))) {
      case "unknown":
        return m.authExpiresUnknown;
      case "expired":
        return m.authExpired;
      case "soon":
        return m.authExpiresSoon(hhmm(expiresAt as number));
      case "ok":
        return m.authExpiresAt(hhmm(expiresAt as number));
    }
  }

  function hhmm(secs: number): string {
    return new Date(secs * 1000).toLocaleTimeString(undefined, {
      hour: "2-digit",
      minute: "2-digit",
    });
  }
</script>

{#if show}
  <div class="auth" data-testid="mcp-auth-block">
    {#if auth === null || auth.state === "idle"}
      <!-- 从来没授权过 / 授权过但没票：给唯一的入口 -->
      <Button
        variant="outline"
        size="default"
        data-testid="mcp-auth-connect"
        disabled={busy}
        onclick={() => mcpStore.beginAuth(server.id)}
      >
        {busy ? t().mcp.authStarting : t().mcp.authConnect}
      </Button>
      {#if revoked}
        <!--
          ⭐ 断开之后的那句话 —— **一定要说**。
          「本地断开了」不等于「对方那边的授权没了」，而后者用户自己看不到。
        -->
        {#if revoked.kind === "revoked"}
          <p class="note ok" data-testid="mcp-auth-revoked">{t().mcp.authRevoked}</p>
        {:else if revoked.kind === "notAttempted"}
          <p class="note attn" data-testid="mcp-auth-revoke-not-attempted">
            {t().mcp.authRevokeNotAttempted(revoked.detail)}
          </p>
        {:else}
          <p class="note attn" data-testid="mcp-auth-revoke-failed">
            {t().mcp.authRevokeFailed(revoked.detail)}
          </p>
        {/if}
      {/if}
    {:else if auth.state === "starting"}
      <p class="note" data-testid="mcp-auth-starting">{t().mcp.authStarting}</p>
      {#if canCancelAuth(auth)}
        <div class="acts">
          <Button
            variant="ghost"
            size="default"
            data-testid="mcp-auth-cancel"
            disabled={busy}
            onclick={() => mcpStore.cancelAuth(server.id)}
          >
            {t().mcp.authCancel}
          </Button>
        </div>
      {/if}
    {:else if auth.state === "pending"}
      <p class="note" data-testid="mcp-auth-pending">
        {t().mcp.authPending(auth.expiresInSecs)}
      </p>
      <div class="acts">
        <Button
          variant="outline"
          size="default"
          data-testid="mcp-auth-continue"
          onclick={() => mcpStore.reopenAuth(auth.authUrl)}
        >
          {t().mcp.authContinue}
        </Button>
        <!--
          ⚠️ 没有它，用户关掉浏览器标签页就只能干等 5 分钟超时 ——
          界面上一个能点的东西都没有。后端会真的停掉后台线程并释放端口。
        -->
        <Button
          variant="ghost"
          size="default"
          data-testid="mcp-auth-cancel"
          disabled={busy}
          onclick={() => mcpStore.cancelAuth(server.id)}
        >
          {t().mcp.authCancel}
        </Button>
      </div>
      <!--
        ⚠️ 地址**常驻**，不是只在 pending 时闪一下：
        浏览器被误关、想用别的浏览器、想贴到手机 —— 都要有退路。
      -->
      <code class="url" data-testid="mcp-auth-url">{auth.authUrl}</code>
    {:else if auth.state === "connected"}
      <p class="note ok" data-testid="mcp-auth-connected">
        {t().mcp.authConnected}{expiryText(auth.expiresAt)}
      </p>
      <!--
        ⚠️⚠️ 两个轴：票在 ≠ 工具能用。
        这句只在「票在、对方仍然 401」时出现 —— 那正是「已连接 + 空工具列表」
        这个最让人一头雾水的组合。
      -->
      {#if crossNote === "expired"}
        <p class="note attn" data-testid="mcp-auth-stale">{t().mcp.authStaleNote}</p>
      {/if}
      <div class="acts">
        <Button
          variant="ghost"
          size="default"
          data-testid="mcp-auth-disconnect"
          disabled={busy}
          onclick={() => mcpStore.disconnectAuth(server.id)}
        >
          {t().mcp.authDisconnect}
        </Button>
      </div>
    {:else if auth.state === "failed"}
      <p class="note attn" data-testid="mcp-auth-failed">
        {t().mcp.authFailedAt(stageLabel(auth.stage), auth.message)}
      </p>
      <!--
        ⚠️ **不可重试时没有按钮**。`retryable` 是后端按阶段算好的
        （发现链断了 / 我们内部坏了 ⇒ false）—— 给一个注定失败的按钮，
        人会以为「是我点得不对」。
      -->
      {#if canRetryAuth(auth)}
        <div class="acts">
          <Button
            variant="outline"
            size="default"
            data-testid="mcp-auth-retry"
            disabled={busy}
            onclick={() => mcpStore.beginAuth(server.id)}
          >
            {t().mcp.authRetry}
          </Button>
        </div>
      {/if}
    {/if}

    <!--
      ⚠️ 点「连接 / 重新授权」本身失败（后端调不动），跟「授权断在哪一步」是两件事：
      前者没有「在哪里断」可言。混了的话界面上会出现一个点了永远一样的重试按钮。
    -->
    {#if beginError}
      <p class="note attn" data-testid="mcp-auth-begin-error">
        {t().mcp.authBeginError(beginError)}
      </p>
    {/if}
  </div>
{/if}

<style>
  .auth {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    margin-bottom: var(--sp-3);
  }

  .note {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-3);
    line-height: 1.7;
  }

  .note.attn {
    color: var(--primary);
  }

  .note.ok {
    color: var(--text-1);
  }

  .acts {
    display: flex;
    gap: var(--sp-2);
  }

  /*
   * 地址**允许换行**，不截断。
   *
   * 授权地址很长（client_id / redirect_uri / code_challenge / resource 都在里面），
   * 截断的话用户复制到的是一个**不完整**的地址 —— 贴进浏览器会得到
   * 「invalid_request」，而他会以为是授权服务器坏了。
   */
  .url {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-2);
    word-break: break-all;
    user-select: all;
  }
</style>
