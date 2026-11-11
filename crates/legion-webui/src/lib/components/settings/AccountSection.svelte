<script lang="ts">
  /**
   * 设置 · 账户 —— **2026-11-12 重新设计（#410 第 1 节）**。
   *
   * ## 这一版是「设计稿」，不是最终实现
   *
   * ⚠️ **全是假数据**（`PREVIEW`）—— 账号登录还没接，先做出来看形状。
   *    接真数据时：把 `PREVIEW` 换成 `account.info`（`$lib/account/store.svelte`），
   *    其余渲染不用动（下面所有数字都从同一个对象取）。
   *
   * ## 为什么推倒重来（煊 2026-11-12）
   *
   * 上一版是「六组小节」：账户卡 + 额度 + 设备 + 安全 + 数据 + 危险操作，
   * 一屏塞满、每条都是一个「设置项」的样子。
   *
   * 煊定了账户页真正的形态 —— **三块，就三块**：
   *   ① 账户卡（我是谁 · 去哪管理）
   *   ② 积分详情（还剩多少 · 从哪来）
   *   ③ 退出登录（一条整宽）
   *
   * 设备 / 安全 / 导出 / 删号**先不做** —— 不属于这一版的范围（将来另说）。
   *
   * ## 为什么只有「已登录」态
   *
   * legion 是**必须登录才能进**的（煊：「legion 是必须登录才能进的」），
   * 所以账户页不存在「未登录」这个状态；未登录的人根本到不了这里。
   * 登录页本身还没做 —— 那是另一个界面的事。
   *
   * ## 组件纪律
   *
   * 零 scoped CSS · 全 shadcn + Tailwind · 文案全走 `t()`。
   * 裸 `<button>` 会被 `check:tokens` 拦（基线制），所以连铅笔那种小图标钮
   * 也用 `Button variant="ghost" size="icon-xs"`。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { formatCredits } from "$lib/account/model";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import * as Tooltip from "$lib/components/ui/tooltip/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import { ArrowUpRight, Info, Pencil } from "@lucide/svelte";

  /**
   * ⚠️ 假数据 —— 只为看清形状。接真实账号时整块换成 `account.info`。
   *
   * 数字照参考稿取，好对照：余额 8,659.23 / 总额 9,800，
   * 拆成 基础 3,559.23 + 赠送 5,000 + 购买 0 + 奖励 100。
   */
  const PREVIEW = {
    // i18n-exempt: 设计稿假数据（演示名字），不是 UI 文案；接真实账号时整块换成 account.info
    name: "煊",
    email: "xuan@legion.dev",
    plan: "pro" as "pro" | "personal",
    balance: 8659.23,
    total: 9800,
    /** 积分从哪来 —— 四列（顺序即展示顺序） */
    breakdown: [
      { key: "creditsBase", value: 3559.23 },
      { key: "creditsBonus", value: 5000 },
      { key: "creditsPurchased", value: 0 },
      { key: "creditsReward", value: 100 },
    ] as const,
  };

  /** 首字母当头像（没头像图时） */
  const initial = $derived(PREVIEW.name.slice(0, 1));
</script>

<!--
  ⚠️ 页面本身就是三段竖排，`gap-4` 跟 SettingsPanel 内容容器的节奏一致。
-->
<section class="flex flex-col gap-5" data-testid="account-section">
  <!-- ① 账户卡：我是谁 + 去哪管理 -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex items-center gap-3">
      <Avatar.Root class="size-12 shrink-0">
        <Avatar.Fallback class="text-base font-medium">{initial}</Avatar.Fallback>
      </Avatar.Root>

      <div class="flex min-w-0 flex-1 flex-col gap-1">
        <div class="flex min-w-0 items-center gap-1.5">
          <span class="truncate text-base font-medium">{PREVIEW.name}</span>
          <!--
            ⚠️ 铅笔用 Button（不是裸 button）：裸 `<button>` 会被 check:tokens 拦。
               视觉上就是一个图标钮，不占位。
          -->
          <Button
            variant="ghost"
            size="icon-xs"
            aria-label={t().account.editProfile}
            class="text-muted-foreground"
          >
            <Pencil />
          </Button>
          <Badge variant="secondary">
            {PREVIEW.plan === "pro" ? t().account.planPro : t().account.planPersonal}
          </Badge>
        </div>
        <span class="text-muted-foreground truncate text-sm">{t().account.planPersonal}</span>
      </div>

      <Button variant="outline" size="sm" class="shrink-0">
        {t().account.manageCenter}
        <ArrowUpRight />
      </Button>
    </Card.Content>
  </Card.Root>

  <!-- ② 积分详情：还剩多少 + 从哪来 -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-5">
      <div class="flex items-start justify-between gap-4">
        <div class="flex flex-col gap-1.5">
          <div class="text-muted-foreground flex items-center gap-1.5 text-sm">
            {t().account.remainingCredits}
            <Tooltip.Provider>
              <Tooltip.Root>
                <Tooltip.Trigger>
                  {#snippet child({ props })}
                    <span {...props} class="inline-flex cursor-help items-center">
                      <Info class="size-3.5" />
                    </span>
                  {/snippet}
                </Tooltip.Trigger>
                <Tooltip.Content class="max-w-60 text-xs">
                  {t().account.creditsHint}
                </Tooltip.Content>
              </Tooltip.Root>
            </Tooltip.Provider>
          </div>
          <div class="flex items-baseline gap-1">
            <span class="text-4xl font-semibold tracking-tight tabular-nums">
              {formatCredits(PREVIEW.balance)}
            </span>
            <span class="text-muted-foreground text-sm">
              {t().account.creditsOf(formatCredits(PREVIEW.total))}
            </span>
          </div>
        </div>

        <Button size="sm" class="shrink-0">{t().account.buyCredits}</Button>
      </div>

      <Separator />

      <!--
        四列平铺（窄了自动折成两列）——
        参考稿是「一行四个标签 + 下面一行四个数字」，这里用 grid 的 label/value 成对。
      -->
      <div class="grid grid-cols-2 gap-x-6 gap-y-4 sm:grid-cols-4">
        {#each PREVIEW.breakdown as item (item.key)}
          <div class="flex flex-col gap-1">
            <span class="text-muted-foreground text-xs">{t().account[item.key]}</span>
            <span class="text-lg font-medium tabular-nums">{formatCredits(item.value)}</span>
          </div>
        {/each}
      </div>
    </Card.Content>
  </Card.Root>

  <!--
    ③ 退出登录 —— **整宽一条**，居中。

    ⚠️ shadcn 里这个变体叫 `destructive`（不叫 `danger`）——
        button / badge 两处都是这个名字，官方没有 `danger` 这个名。

    它的**默认形态是软红**（`bg-destructive/10` 浅红底 + 红字），
    不是实心红块 —— 正好匹配「整宽一条、不嘶吼」的诉求，
    而红颜色已经把「这是离开/危险动作」说清楚了。
  -->
  <Button variant="destructive" class="mt-1 h-10 w-full">
    {t().account.signOut}
  </Button>
</section>
