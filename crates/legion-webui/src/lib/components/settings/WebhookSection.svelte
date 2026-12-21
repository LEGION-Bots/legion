<script lang="ts">
  /**
   * 设置 · **webhook 接收端点**（#1534）。
   *
   * ## 这是什么
   *
   * Gitea / CI 把事件 POST 到我们的 `/api/webhook`，转成一封传呼落进收件人的
   * inbox。这一节只管**端点本身的开关与凭据**（绑哪张网卡、端口、token、
   * 静音名单）。「发给谁」由发来的请求自己写（`to` 字段 / `?to=`）。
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
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import * as Card from "$lib/components/ui/card/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Field, FieldDescription, FieldGroup, FieldLabel } from "$lib/components/ui/field/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";
  import type { WebhookStatus } from "$lib/ipc/contract";

  let status = $state<WebhookStatus | null>(null);
  let enabled = $state(false);
  let bind = $state("127.0.0.1");
  let portText = $state("18990");
  /** 逗号 / 空白分隔的静音名单（保存时拆） */
  let mutedText = $state("");

  let busy = $state(false);
  /** 保存/轮换的错误（校验不过 / IPC 失败） */
  let error = $state<string | null>(null);
  let savedAt = $state(0);

  function adopt(s: WebhookStatus): void {
    status = s;
    enabled = s.enabled;
    bind = s.bind;
    portText = String(s.port);
    mutedText = s.muted.join(", ");
  }

  onMount(() => {
    void (async () => {
      try {
        adopt(await ipc.call("webhookStatus", {}));
      } catch (e) {
        error = e instanceof Error ? e.message : String(e);
      }
    })();
  });

  /** 「zg, ade@legion.local」→ `["zg", "ade@legion.local"]`（去空、去重）。 */
  function parseMuted(s: string): string[] {
    const out: string[] = [];
    for (const part of s.split(/[,\s\u3001]+/)) {
      const v = part.trim();
      if (v && !out.includes(v)) out.push(v);
    }
    return out;
  }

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
          muted: parseMuted(mutedText),
        },
      });
      adopt(next);
      savedAt = Date.now();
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

        <!-- 静音名单 -->
        <Field>
          <FieldLabel for="webhook-muted">{t().settings.webhookMutedLabel}</FieldLabel>
          <Input id="webhook-muted" bind:value={mutedText}
            placeholder={t().settings.webhookMutedPlaceholder} data-testid="webhook-muted" />
          <FieldDescription>{t().settings.webhookMutedHint}</FieldDescription>
          {#if status && status.unparsedMuted.length > 0}
            <div class="text-destructive text-[11.5px] leading-snug" data-testid="webhook-muted-junk">
              {t().settings.webhookUnparsedMuted}: {status.unparsedMuted.join(", ")}
            </div>
          {/if}
        </Field>
      </FieldGroup>

      <div class="flex items-center gap-3">
        <Button disabled={busy || !status} onclick={() => void save()} data-testid="webhook-save">
          {t().settings.webhookSave}
        </Button>
        {#if savedAt > 0 && !error}
          <span class="text-muted-foreground text-xs" data-testid="webhook-saved">
            {t().settings.webhookSaved}
          </span>
        {/if}
      </div>

      {#if error}
        <div class="text-destructive text-xs whitespace-pre-wrap" data-testid="webhook-error">{error}</div>
      {/if}
    </Card.Content>
  </Card.Root>
</section>
