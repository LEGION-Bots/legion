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
  import { getAuth } from "$lib/auth/state.svelte";

  /**
   * 退出登录（issue #552）—— 点击 ⇒ 清登录态 ⇒ `Root` 自动切回登录页。
   *
   * ⚠️ 不需要在这里做任何导航：`Root.svelte` 的 `{#if auth.signedIn}`
   * 会把整个 `App`（含本设置面板）卸掉。**不要**再手写「关闭设置面板」之类 ——
   * 那层组件跟着一起没了。
   */
  const auth = getAuth();

  /**
   * 退出登录 —— **失败时界面什么都不变**（`Root` 不会切走，因为 `signedIn` 还是 true）。
   *
   * ⚠️ 失败必须**说出来**：点了「退出」什么都没发生，不解释的话
   * 用户只会再点一次，然后怀疑是不是卡了。
   *
   * ⚠️ 用**内联**提示而不是 toast：这个项目里没有 toast 机制（全仓没有 sonner / toast 组件），
   * 引一个是新依赖 + 新范式，为一条失败提示不值当。
   * 判据见 `auth/state.svelte.ts::signOut` —— 网络失败时 Rust 故意保留本地 session。
   */
  let signOutFailed = $state(false);

  async function handleSignOut() {
    signOutFailed = false;
    if (!(await auth.signOut())) signOutFailed = true;
  }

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
    /**
     * 套餐 —— ⚠️ **正式版可能根本没有「订阅」这回事**（煊 2026-11-12）。
     *
     * 所以这里故意写成 `| null`：将来接真实数据，没订阅就是 null，
     * 下面那个 badge 自动不渲染（`{#if}` 拦着）。
     * 别把它写成必填 —— 那会逼着调用方编一个假套餐名出来。
     */
    plan: "pro" as "pro" | "personal" | null,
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
  <!--
    ① 账户卡：我是谁 + 去哪管理

    ⭐ 带渐变（照官方 dashboard-01 的 `section-cards`，煊 2026-11-12 定的）：
       浅色下卡片跟内容区底色**一模一样**（都是 oklch(1)），只靠 1px ring 撑，
       账户卡是这一页的「头」，该比积分卡多一口气 —— 用一道从下往上的淡色渐变把它托起来。

    ⚠️ **渐变类必须写在包装 div 上，不能直接写 Card.Root 的 class**

      写在 Card.Root 上会被 `cn()` 里的 tailwind-merge 吃掉：
      它认为 `to-card` 和基类的 `bg-card` 同属一组 ⇒ 把 `bg-card` 删了 ⇒
      卡片变成**透明底**（渐变底部是 5% 透明度，会透出下层）。
      实测：浅色下 `background-color` 算成 `rgba(0,0,0,0)`，只有 `dark:bg-card`
      因为带 `dark:` 前缀没被合并而幸存 —— **所以只有深色对，浅色错**。

      官方也是这么写的（`*:data-[slot=card]:bg-gradient-to-t` 在父容器上），
      不是为了省事 —— 在同一个元素上叠会和 cn/base 打架。

    ⚠️ `dark:bg-card`：官方在深色下**取消渐变**（深色靠亮度差已经能分层）。
      这里保留它 —— 渐变本身在深色下会变成「底部略亮」，有光从下面打上来的感觉，不难看；
      想要官方那样纯色，把它换成 `dark:bg-none` 即可。
  -->
  <div class="[&>[data-slot=card]]:bg-gradient-to-t [&>[data-slot=card]]:from-primary/5 [&>[data-slot=card]]:to-card [&>[data-slot=card]]:shadow-xs">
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
          {#if PREVIEW.plan}
            <Badge variant="secondary">
              {PREVIEW.plan === "pro" ? t().account.planPro : t().account.planPersonal}
            </Badge>
          {/if}
        </div>
        <!--
          第二行 —— 参考稿这里写的是「个人版」（**账号类型**，不是套餐名）。

          ⚠️ 所以它跟上面 badge 的套餐名（「高级版」）不是同一件事，
            两行写两个词不矛盾（煊 2026-11-12：「不矛盾，反正是假的」）。

          ⚠️ 煊：「正式版可能根本没有这个订阅」
          ⇒ 没订阅时（plan === null）整个订阅概念都不该出现：
            badge 不渲染，这行也不写「个人版」——
            但**不能空着**（留一个没意义的高度），也不能编个字（造假），
            回退显示邮箱 —— 邮箱是账户卡本来就想告诉人的东西。
        -->
        <span class="text-muted-foreground truncate text-sm">
          {PREVIEW.plan ? t().account.planPersonal : PREVIEW.email}
        </span>
      </div>

      <Button variant="outline" size="sm" class="shrink-0">
        {t().account.manageCenter}
        <ArrowUpRight />
      </Button>
      </Card.Content>
    </Card.Root>
  </div>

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
  <Button variant="destructive" class="mt-1 h-10 w-full" disabled={auth.busy} onclick={handleSignOut}>
    {auth.busy ? t().auth.signingOut : t().account.signOut}
  </Button>
  {#if signOutFailed}
    <!-- ⚠️ 下面那句「退出失败」不是猜的：Rust 侧网络失败会**保留**本地 session -->
    <p class="text-destructive mt-1 text-xs">{t().auth.signOutFailed}</p>
  {/if}
</section>
