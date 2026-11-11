<script lang="ts">
  /**
   * 设置 · 账户 —— 从 `SettingsPanel.svelte` 抽出来的（2026-11-11，#386）。
   *
   * ## 为什么抽
   *
   * 煊：「settings 这个分支我们只解决骨架。本来 settings 的骨架可以直接抄，
   * 然后把里面的 panel 内容全抽出去，这样就不会被碍着。」
   *
   * 抽出前 SettingsPanel 里这一段有 180 行，改骨架时总被它挡着。
   * 现在 SettingsPanel 只剩「Dialog 壳 + 导航 + 分发」。
   *
   * ## 数据从哪来
   *
   * 账户 store（`$lib/account/store.svelte`）+ 纯函数（`$lib/account/model.ts`）。
   * 本组件**只管渲染**；额度等级判断在 `quotaLevel()`（纯函数，有单测）。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { getAccountStore } from "$lib/account/store.svelte";
  import { formatCredits, quotaLevel, quotaRatio } from "$lib/account/model";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Progress } from "$lib/components/ui/progress/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import { Switch } from "$lib/components/ui/switch/index.js";

  const account = getAccountStore();
  const acct = $derived(account.info);
  const level = $derived(quotaLevel(acct));
  const ratio = $derived(quotaRatio(acct));
</script>

<!--
  ⭐ 2026-11-11 重写：**零 scoped CSS**，全部 shadcn + Tailwind（#386）

  原来的 `.row` / `.lab` / `.btn` / `.grp-title` / `.id-block` / `.quota`
  全部换成 shadcn 组件 + 语义类。判据：这些类在暗色下用的是**老 token**
  （`--sunken` / `--pane` / `--text-*`），跟 shadcn 的 oklch 体系是两种黑，
  挨在一起一眼就看出不是一家人。

  ⚠️ 布局仍用 Tailwind 工具类（`flex` / `gap-*` / `text-sm`）——
     「不用老 CSS」不等于「不写样式」，而是**样式只从语义 token 来**。
-->
<section class="flex flex-col gap-6">
  <header class="flex flex-col gap-1">
    <h2 class="text-base font-semibold">{t().account.title}</h2>
    <p class="text-muted-foreground text-sm">{t().account.subtitle}</p>
  </header>

  {#if account.error}
    <!-- ⚠️ 读失败要**如实说**，不能假装未登录（那是编造） -->
    <p class="text-destructive text-sm">{t().account.loadFailed(account.error)}</p>
  {:else if !acct.signedIn}
    <!-- ① 未登录：引导登录，其余灰掉（可先本地使用） -->
    <div
      class="bg-muted/40 flex flex-col items-center gap-3 rounded-xl px-6 py-10 text-center"
      data-testid="acct-gate"
    >
      <div class="bg-background flex size-12 items-center justify-center rounded-xl border text-lg">
        ?
      </div>
      <h3 class="text-sm font-medium">{t().account.gateTitle}</h3>
      <p class="text-muted-foreground max-w-sm text-xs leading-relaxed">
        {t().account.gateBody}
      </p>
      <div class="mt-1 flex gap-2">
        <Button size="sm">{t().account.signInOrRegister}</Button>
        <Button size="sm" variant="outline">{t().account.useLocally}</Button>
      </div>
      <p class="text-muted-foreground text-xs">{t().account.gateNote}</p>
    </div>

    <div class="flex flex-col gap-6 opacity-45">
      <div class="flex flex-col gap-2">
        <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupDevices}</h3>
        <div class="flex items-center justify-between gap-4">
          <div class="flex flex-col gap-0.5">
            <span class="text-sm">—</span>
            <span class="text-muted-foreground text-xs">{t().account.signedInPlaceholder}</span>
          </div>
        </div>
      </div>
      <div class="flex flex-col gap-2">
        <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupSecurity}</h3>
        <div class="flex items-center justify-between gap-4">
          <div class="flex flex-col gap-0.5">
            <span class="text-sm">{t().account.password} / {t().account.twoFactor}</span>
            <span class="text-muted-foreground text-xs">{t().account.signedInPlaceholder}</span>
          </div>
        </div>
      </div>
    </div>
  {:else}
    <!-- ② 已登录 -->
    <div class="bg-muted/40 flex items-center gap-3 rounded-xl p-3">
      <Avatar.Root class="size-10 rounded-lg">
        <Avatar.Fallback class="rounded-lg text-sm">
          {(acct.name ?? "?").slice(0, 1)}
        </Avatar.Fallback>
      </Avatar.Root>
      <div class="flex min-w-0 flex-1 flex-col gap-0.5">
        <span class="truncate text-sm font-medium">{acct.name ?? t().account.signedOut}</span>
        <div class="text-muted-foreground flex items-center gap-2 text-xs">
          {#if acct.email}<span class="truncate">{acct.email}</span>{/if}
          {#if acct.provider}
            <Badge variant="secondary" class="text-[10px]">{acct.provider}</Badge>
          {/if}
        </div>
      </div>
      <Button size="sm" variant="outline" class="text-destructive">
        {t().account.signOut}
      </Button>
    </div>

    <!-- 额度 -->
    <div class="flex flex-col gap-2">
      <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupQuota}</h3>
      <div class="flex items-start justify-between gap-4">
        <div class="flex min-w-0 flex-1 flex-col gap-2">
          <span class="text-sm">
            {t().account.creditsBalance}
            <b class={level === "low" || level === "out" ? "text-destructive" : ""}>
              {formatCredits(acct.balance, t().account.noData)}
            </b>
          </span>
          {#if ratio !== null}
            <Progress
              value={ratio * 100}
              class={level === "low" || level === "out" ? "[&_[data-slot=progress-indicator]]:bg-destructive" : ""}
            />
            <div class="text-muted-foreground flex items-center justify-between text-xs">
              <span>
                {t().account.monthProgress(
                  formatCredits(acct.usedThisMonth, t().account.noData),
                  formatCredits(acct.monthlyQuota, t().account.noData)
                )}
              </span>
              <span>{t().account.resetMonthly} · <a class="underline">{t().account.details}</a></span>
            </div>
          {/if}
        </div>
        <Button size="sm">{t().account.recharge}</Button>
      </div>
    </div>

    {#if level === "low" || level === "out"}
      <div
        class="border-destructive/40 bg-destructive/10 flex items-center gap-2 rounded-lg border px-3 py-2"
      >
        <span class="text-destructive text-xs">▲</span>
        <span class="flex-1 text-xs">
          {#if level === "out"}{t().account.outHint}{:else}{t().account.alertLow}{/if}
        </span>
        <Button size="xs" variant="outline">{t().account.gotIt}</Button>
      </div>
    {/if}

    <Separator />

    <!-- 设备 -->
    <div class="flex flex-col gap-3">
      <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupDevices}</h3>
      <div class="flex items-center justify-between gap-4">
        <div class="flex flex-col gap-0.5">
          <span class="text-sm">{t().account.thisDevice}</span>
          {#if acct.deviceCount !== null && acct.deviceCount > 1}
            <span class="text-muted-foreground text-xs">
              {t().account.otherDevices(acct.deviceCount - 1)}
            </span>
          {/if}
        </div>
        <Button size="sm" variant="outline">{t().account.manage}</Button>
      </div>
    </div>

    <Separator />

    <!-- 安全 -->
    <div class="flex flex-col gap-3">
      <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupSecurity}</h3>
      <div class="flex items-center justify-between gap-4">
        <div class="flex flex-col gap-0.5">
          <span class="text-sm">{t().account.password}</span>
          <span class="text-muted-foreground text-xs">{t().account.signedInPlaceholder}</span>
        </div>
        <Button size="sm" variant="outline">{t().account.change}</Button>
      </div>
      <div class="flex items-center justify-between gap-4">
        <div class="flex flex-col gap-0.5">
          <span class="text-sm">{t().account.twoFactor}</span>
          <span class="text-muted-foreground text-xs">{t().account.twoFactorHint}</span>
        </div>
        <Switch />
      </div>
    </div>

    <Separator />

    <!-- 数据 -->
    <div class="flex flex-col gap-3">
      <h3 class="text-muted-foreground text-xs font-medium">{t().account.groupData}</h3>
      <div class="flex items-center justify-between gap-4">
        <div class="flex flex-col gap-0.5">
          <span class="text-sm">{t().account.exportData}</span>
          <span class="text-muted-foreground text-xs">{t().account.exportDataHint}</span>
        </div>
        <Button size="sm" variant="outline">{t().account.exportAction}</Button>
      </div>
      <p class="text-muted-foreground text-xs">
        {t().account.deleteAccount}<a class="text-destructive underline">{t().account.deleteContinue}</a>
      </p>
    </div>
  {/if}
</section>
