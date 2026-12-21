<script lang="ts">
  /**
   * 设置 · **webhook 接收端点**（#1534）。
   *
   * ## 这是什么
   *
   * Gitea / CI 把事件 POST 到我们的 `/api/webhook`，转成一封传呼落进收件人的
   * inbox。这一节只管**端点本身的开关与凭据**（绑哪张网卡、端口、token、
   * 静音名单）。「发给谁」：写了 `to` 字段 / `?to=` 就照写的（显式优先）；
   * 没写就按 payload 路由（issue/PR 的 assignee → 发帖人 → 触发者；CI 归触发者）。
   *
   * ## ⚠️ 为什么默认只绑 `127.0.0.1`
   *
   * 只有本机能调。Gitea 在**别的机器**上 ⇒ 得填那张网卡的 IP（比如
   * `192.168.0.8`），**不能填 `0.0.0.0`** —— 后端 `validate` 直接拒
   * （0.0.0.0 会把端口摊到 docker bridge / 虚拟网卡上）。
   *
   * ## ⚠️ 保存 ≠ 起得来
   *
   * 存盘成功但 listener 绑不上（端口被占 / 这张网卡现在没这个 IP）
   * ⇒ 命令 **resolve**，原因在 `status.lastError` —— 这里必须把它显示出来，
   * 否则用户看到「已保存」以为在听，实际没在听。
   *
   * ## ⭐ 「目标 URL」**一直在**（2026-12-21 煊指出来的）
   *
   * 原来只在 `running` 时显示 `status.url`（后端 `running=false` ⇒ `url: null`）
   * ⇒ **没开开关的时候，界面上根本没有那个地址** —— 用户不知道拿什么去配外部服务。
   * 现在从表单里现在写的 bind + port 拼一个一直显示的「目标 URL」，
   * 改地址 / 端口时它跟着变（不用先保存才看得见）。
   *
   * ## ⭐ 静音名单是**开关列表**，不是手打一串 id（2026-12-21 煊提的）
   *
   * 原来是个文本框（逗号隔开、要用户自己记得 agent id）。现在：
   * 从 agent manager 的名单里列出每个人，一颗 `Switch`。
   * 数据来源跟待办那边「派给谁」同一处（`getManagers().agents.list()` / `labelOf`）——
   * ⚠️ 别在这里另发一次 `listAgents`（那会长出第二个事实源）。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Field, FieldDescription, FieldGroup, FieldLabel } from "$lib/components/ui/field/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import { getManagers } from "$lib/managers/managers.svelte";
  import { copyText } from "$lib/ui/clipboard";
  import { isMuted, mutedNotInRoster, toggleMuted, webhookDirty, webhookTargetUrl } from "./webhook-logic";
  import type { WebhookStatus } from "$lib/ipc/contract";

  let status = $state<WebhookStatus | null>(null);
  let enabled = $state(false);
  let bind = $state("127.0.0.1");
  let portText = $state("18990");
  /**
   * 静音名单（原样存着 —— 可能是 `zg` 也可能是 `zg@legion.local`）。
   * 开关按 `webhook-logic` 的口径（跟后端 normalize 一致）比，不看写法。
   */
  let muted = $state<string[]>([]);
  /** agent manager 的 roster（裸 id）—— 静音名单的开关按它排。拉不到就是空（界面上会说） */
  let agentIds = $state<string[]>([]);

  let busy = $state(false);
  /** 保存/轮换的错误（校验不过 / IPC 失败） */
  let error = $state<string | null>(null);
  /** 「复制目标 URL」的反馈 —— 成功才说成功（`clipboard.ts` 坑 2） */
  let copyState = $state<"idle" | "ok" | "fail">("idle");
  let copyTimer: ReturnType<typeof setTimeout> | undefined;

  /** 「目标 URL」：按表单里现在的 bind + port 拼（没在听时也有）。 */
  const targetUrl = $derived(webhookTargetUrl(bind, portText));

  /**
   * 「有未保存的修改吗」—— 保存按钮的 enable/disable 就看它（2026-12-21 煊）。
   *
   * 保存成功 ⇒ `adopt(next)` 把表单和基线一起换成新值 ⇒ `dirty` 变 false ⇒ 按钮自己置灰；
   * 改任何一项 ⇒ 又亮。**不给「已保存」提示文本** —— 按钮态本身就是反馈。
   */
  const dirty = $derived(
    status ? webhookDirty({ enabled, bind, portText, muted }, status) : false,
  );

  /** 名单里认得出、但 roster 里没有的（删掉的人 / 手写地址）—— 也要给颗开关。 */
  const extraMuted = $derived(mutedNotInRoster(muted, agentIds));

  /** 统一显示名（`Nickname(ID)`）—— 走 manager 那一个出口，不在本地拼。 */
  const labelOf = (id: string) => getManagers().agents.labelOf(id);

  function adopt(s: WebhookStatus): void {
    status = s;
    enabled = s.enabled;
    bind = s.bind;
    portText = String(s.port);
    muted = [...s.muted];
  }

  onMount(() => {
    void (async () => {
      try {
        adopt(await ipc.call("webhookStatus", {}));
      } catch (e) {
        error = e instanceof Error ? e.message : String(e);
      }
    })();
    // ⚠️ 名单拉不到不能炸：静音名单里已有的条目仍会显示（走 extraMuted 那条），
    //    只是排不出「还没静音的人」。控制台留一句，界面不编。
    void (async () => {
      try {
        const rows = await getManagers().agents.list();
        agentIds = rows.map((r) => r.instance.id);
      } catch (e) {
        console.error("[webhook] 拉 agent 名单失败，静音名单只显示已保存的条目", e);
      }
    })();
    return () => clearTimeout(copyTimer);
  });

  async function save(): Promise<void> {
    if (busy || !status) return;
    busy = true;
    error = null;
    const port = Number(portText);
    try {
      const next = await ipc.call("webhookSave", {
        config: {
          enabled,
          bind: bind.trim(),
          port: Number.isFinite(port) ? port : 0,
          token: status.token,
          muted: [...muted],
        },
      });
      adopt(next);
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  async function rotate(): Promise<void> {
    if (busy) return;
    busy = true;
    error = null;
    try {
      adopt(await ipc.call("webhookRotateToken", {}));
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
    } finally {
      busy = false;
    }
  }

  /** 复制目标 URL —— 成功才说成功，失败明说（`clipboard.ts` 的三层兜底）。 */
  async function copyTargetUrl(): Promise<void> {
    if (!targetUrl) return;
    const r = await copyText(targetUrl);
    copyState = r.ok ? "ok" : "fail";
    clearTimeout(copyTimer);
    copyTimer = setTimeout(() => (copyState = "idle"), 1500);
  }
</script>

<section class="flex flex-col gap-5" data-testid="webhook-section">
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-4" data-testid="webhook-card">
      <div class="flex items-start justify-between gap-4">
        <div class="flex flex-col gap-0.5">
          <span class="text-sm">{t().settings.webhookSection}</span>
          <span class="text-muted-foreground text-xs">{t().settings.webhookSectionHint}</span>
        </div>
        <Switch
          id="webhook-enabled"
          checked={enabled}
          onCheckedChange={(v: boolean) => (enabled = v)}
          data-testid="webhook-enabled"
        />
      </div>

      <!-- 现在在不在听 —— 这是「它真的活着吗」的唯一一眼 -->
      <div
        class="border-t pt-3 text-[11.5px] leading-snug {status?.running
          ? 'text-muted-foreground'
          : 'text-muted-foreground'}"
        data-testid="webhook-running-state"
      >
        {#if status?.running && status.url}
          <span class="font-medium">{t().settings.webhookRunning}</span>
          {status.url}
        {:else if status?.lastError}
          <span class="text-destructive">{t().settings.webhookNotRunning}</span>
          {status.lastError}
        {:else}
          {t().settings.webhookNotRunning}
        {/if}
      </div>

      <FieldGroup class="gap-4">
        <!-- ⭐ 目标 URL —— 外部服务（Gitea / CI / 任意调用方）该请求的地址（没开开关时也看得见） -->
        <Field>
          <FieldLabel for="webhook-target-url">{t().settings.webhookTargetUrlLabel}</FieldLabel>
          <div class="flex items-center gap-2">
            <Input
              id="webhook-target-url"
              readonly
              value={targetUrl}
              placeholder={t().settings.webhookTargetUrlEmpty}
              class="font-mono text-xs"
              data-testid="webhook-target-url"
            />
            <Button
              variant="outline"
              size="sm"
              disabled={!targetUrl}
              onclick={() => void copyTargetUrl()}
              data-testid="webhook-copy-url"
            >
              {copyState === "ok"
                ? t().chat.copied
                : copyState === "fail"
                  ? t().chat.copyFailed
                  : t().chat.copy}
            </Button>
          </div>
          <FieldDescription>{t().settings.webhookTargetUrlHint}</FieldDescription>
        </Field>

        <div class="grid grid-cols-[1fr_120px] gap-3">
          <Field>
            <FieldLabel for="webhook-bind">{t().settings.webhookBindLabel}</FieldLabel>
            <Input id="webhook-bind" bind:value={bind} placeholder="192.168.0.8"
              data-testid="webhook-bind" />
            <FieldDescription>{t().settings.webhookBindHint}</FieldDescription>
          </Field>
          <Field>
            <FieldLabel for="webhook-port">{t().settings.webhookPortLabel}</FieldLabel>
            <Input id="webhook-port" bind:value={portText} inputmode="numeric"
              data-testid="webhook-port" />
          </Field>
        </div>

        {#if status?.loopbackOnly}
          <div class="text-muted-foreground text-[11.5px] leading-snug" data-testid="webhook-loopback-hint">
            {t().settings.webhookLoopbackHint}
          </div>
        {/if}

        <!-- token -->
        <Field>
          <FieldLabel for="webhook-token">{t().settings.webhookTokenLabel}</FieldLabel>
          <div class="flex items-center gap-2">
            <Input id="webhook-token" readonly value={status?.token ?? ""} class="font-mono text-xs"
              data-testid="webhook-token" />
            <Button variant="outline" size="sm" disabled={busy} onclick={() => void rotate()}
              data-testid="webhook-rotate">
              {t().settings.webhookRotate}
            </Button>
          </div>
          <FieldDescription>{t().settings.webhookTokenHint}</FieldDescription>
        </Field>

        <!-- 静音名单 —— 从 agent 名单里勾（开关），不再手打 id -->
        <Field>
          <FieldLabel>{t().settings.webhookMutedLabel}</FieldLabel>
          <div class="flex flex-col gap-1" data-testid="webhook-muted-list">
            {#each agentIds as id (id)}
              <div class="flex items-center justify-between gap-3 rounded-md border px-3 py-2">
                <label class="text-xs" for={`webhook-muted-${id}`}>{labelOf(id)}</label>
                <Switch
                  id={`webhook-muted-${id}`}
                  checked={isMuted(muted, id)}
                  onCheckedChange={(v: boolean) => (muted = toggleMuted(muted, id, v))}
                  data-testid={`webhook-muted-${id}`}
                />
              </div>
            {/each}

            {#if extraMuted.length > 0}
              <div class="text-muted-foreground pt-1 text-[11.5px] leading-snug">
                {t().settings.webhookMutedExtraLabel}
              </div>
              {#each extraMuted as m (m)}
                <div class="flex items-center justify-between gap-3 rounded-md border px-3 py-2">
                  <label class="font-mono text-xs" for={`webhook-muted-extra-${m}`}>{m}</label>
                  <Switch
                    id={`webhook-muted-extra-${m}`}
                    checked={isMuted(muted, m)}
                    onCheckedChange={(v: boolean) => (muted = toggleMuted(muted, m, v))}
                    data-testid={`webhook-muted-extra-${m}`}
                  />
                </div>
              {/each}
            {/if}

            {#if agentIds.length === 0}
              <div class="text-muted-foreground text-[11.5px] leading-snug" data-testid="webhook-muted-empty">
                {t().settings.webhookMutedRosterEmpty}
              </div>
            {/if}
          </div>
          <FieldDescription>{t().settings.webhookMutedHint}</FieldDescription>
          {#if status && status.unparsedMuted.length > 0}
            <div class="text-destructive text-[11.5px] leading-snug" data-testid="webhook-muted-junk">
              {t().settings.webhookUnparsedMuted}: {status.unparsedMuted.join(", ")}
            </div>
          {/if}
        </Field>
      </FieldGroup>

      <!-- 保存按钮在右下角；保存成功直接置灰，改了什么才亮 —— 不用「已保存」提示文本 -->
      <div class="flex justify-end">
        <Button disabled={busy || !status || !dirty} onclick={() => void save()} data-testid="webhook-save">
          {t().settings.webhookSave}
        </Button>
      </div>

      {#if error}
        <div class="text-destructive text-xs whitespace-pre-wrap" data-testid="webhook-error">{error}</div>
      {/if}
    </Card.Content>
  </Card.Root>
</section>
