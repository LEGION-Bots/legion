<script lang="ts">
  /**
   * 设置 · 账户 —— **2026-11-12 重新设计（#410 第 1 节）**。
   *
   * ## 数据源（2026-11-16 已接真数据）
   *
   * 姓名 / 邮箱 / **余额** 都来自 `account.info`（`$lib/account/store.svelte`
   * → IPC `getAccount` → Rust `DgcAccount` → dgc `GET /v1/billing/balance`）。
   *
   * ⚠️ **总额 / 四列积分构成 后端没有接口**，所以整块**不渲染**（不是显示 0，也不是留着假数字）。
   * 煊 2026-11-16：「我们把余额接了。其他的等以后有了慢慢补。余额最重要。」
   *
   * 补的时候：`AccountInfo` 加字段 → `fetch()` 填 → 这里 `{#if}` 解开就行，
   * 渲染结构不用重写（下面那套已经按"有就显示"写好了）。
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
  import { formatCredits, ageBucket, llmAuthAction } from "$lib/account/model";
  import { getAccountStore } from "$lib/account/store.svelte";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import * as Tooltip from "$lib/components/ui/tooltip/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { ArrowUpRight, Info, Pencil } from "@lucide/svelte";
  import { getAuth } from "$lib/auth/state.svelte";
  import TopupDialog from "$lib/account/TopupDialog.svelte";

  /**
   * 购买积分 dialog 的开关（#655）。
   *
   * ⚠️ `dialog` 挂在**本组件里**而不是 App 顶层：它的生命周期就是
   * 「用户在这个余额卡片上点了一下」。挂全局会多一处「谁负责关」的问题。
   */
  let topupOpen = $state(false);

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
   * 账户信息 —— **真数据**（`$lib/account/store.svelte` → IPC `getAccount`）。
   *
   * ## 每次进这一页都重新拉（#618）
   *
   * ⚠️ **这里曾经写的是 `if (!account.loaded) void account.load()`** ——
   * 只在「从没读过」时补一次，理由是「别重复打上游」。
   * 那个理由本身没错，但它被推到了「永不刷新」：
   *
   *   「不该无脑重打」 ≠ 「永远不重打」≠ 「该按什么节奏刷」
   *     ↑ 当时只想到这两个，**中间那个问题被省掉了**。
   *
   * 后果：余额是全应用**最容易过期**的数据（对话一轮轮在烧额度），
   * 而 `auth` 侧只在**启动**和**登录成功**时 refresh
   * ⇒ 页面上的余额永远等于「打开应用那一刻」，之后全是刻舟求剑。
   *
   * ## 为什么现在可以无条件 `load()`（不怕打爆上游）
   *
   * **Rust 侧有 15 秒缓存**（`legion-core/src/domain/account.rs::CACHE_TTL`）——
   * 连续开关面板 5 次只会真正打到 dgc **一次**。
   *
   * ⚠️ 所以**不要在这里再加一层前端节流窗口**：那会变成第二份缓存策略，
   * 两处窗口不一致时（比如前端 5 秒 / Rust 15 秒）行为就没人说得清了。
   * 缓存这件事的**单一事实源在 Rust**。
   *
   * `void`：不 await，余额不该挡住设置页渲染；读到后 `$state` 自己会刷新。
   */
  const account = getAccountStore();
  void account.load();

  /**
   * 余额可能是**过期值**（拉取失败时 `store` 刻意保留上一次的数）——
   * 那时必须把「这是多久以前的数」说出来，否则用户分不清旧值和新值。
   *
   * 见 `store.loadedAt` 的注释；分档逻辑在 `model.ageBucket`（有单测）。
   */
  let nowTick = $state(Date.now());
  $effect(() => {
    // 只在**读失败**时才需要它跳动（正常情况不显示时间，不必每秒重算）
    if (!account.error) return;
    const id = setInterval(() => (nowTick = Date.now()), 30_000);
    return () => clearInterval(id);
  });

  /**
   * 诊断结论的一句话（#621）。
   *
   * ⚠️ **必须按 `llmAuthAction` 分流，不能只把 Rust 的 Display 塞过来** ——
   * 因为界面要强调的是「你该做什么」，而且 `topUp` / `wait`
   * **绝不能**带出「重新登录」这个动作（那是死循环的入口）。
   *
   * 返回 `null` 表示「不显示任何结论」：
   *   · 还没诊断过
   *   · 诊断了但数据源不支持（`diagnosed && diagnosis === null`）
   *
   * 后一种由 `diagnosisNotSupported` 单独表达，不混进这里。
   */
  const diagnosisText = $derived.by(() => {
    if (!account.diagnosed || !account.diagnosis) return null;
    const a = account.diagnosis;
    switch (llmAuthAction(a)) {
      case "topUp":
        return a.kind === "quota_exhausted" ? t().account.diagQuotaExhausted(a.balance) : null;
      case "wait":
        return a.kind === "mirror_lagging" ? t().account.diagMirrorLagging(a.remain_quota) : null;
      case "relogin":
        return t().account.diagKeyInvalid;
      case "inspect":
        return a.kind === "unknown" ? t().account.diagUnknown(a.why) : null;
    }
  });

  /** 失败且有旧值 ⇒ 一句话说明这个数是旧的 */
  const staleHint = $derived.by(() => {
    if (!account.error || !account.loaded || account.loadedAt === null) return null;
    const b = ageBucket(nowTick - account.loadedAt);
    if (!b) return t().account.staleUnknown;
    switch (b.kind) {
      case "justNow":
        return t().account.staleJustNow;
      case "minutes":
        return t().account.staleMinutes(b.n);
      case "hours":
        return t().account.staleHours(b.n);
      case "days":
        return t().account.staleDays(b.n);
    }
  });

  /**
   * 套餐 —— 后端**没有**这个字段（dgc 只有 balance）。
   *
   * ⚠️ 煊 2026-11-12：「正式版可能根本没有『订阅』这回事」。
   * 所以这里恒为 `null`：badge 不渲染，第二行回退显示邮箱。
   * 将来真有了订阅，把它换成 `account.info` 里对应字段即可，渲染不用动。
   */
  const plan = null as "pro" | "personal" | null;

  /**
   * 首字母当头像（没头像图时）。
   *
   * ⚠️ `name` 可能是 `null`（未登录 / 没读到）—— 那时显示 `?`，
   * 不能说 `null.slice()` 崩掉，也不要编一个名字。
   */
  const initial = $derived((account.info.name ?? "?").slice(0, 1));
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
          <span class="truncate text-base font-medium">{account.info.name ?? "?"}</span>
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
          {#if plan}
            <Badge variant="secondary">
              {plan === "pro" ? t().account.planPro : t().account.planPersonal}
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
          {plan ? t().account.planPersonal : (account.info.email ?? "—")}
        </span>
      </div>

      <!--
        管理中心功能还没上线，先不露出来（煊 2026-12-09）。
        功能做好后删掉外面这层条件判断即可，按钮本身不用重写。
      -->
      {#if false}
        <Button variant="outline" size="sm" class="shrink-0">
          {t().account.manageCenter}
          <ArrowUpRight />
        </Button>
      {/if}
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
          <!--
            ⭐ **余额是这一页唯一一个真数字**（dgc `GET /v1/billing/balance`
            → Rust `DgcAccount::fetch` → IPC `getAccount`）。

            ⚠️ `null` ⇒ `formatCredits` 给 `—`，不是 `0`：
               「余额 0」= 钱花光了；「—」= 不知道 / 还没读到。两件事。
               见 `model.ts::AccountInfo` 的字段注释。
          -->
          <div class="flex items-baseline gap-1">
            <span class="text-4xl font-semibold tracking-tight tabular-nums">
              {formatCredits(account.info.balance)}
            </span>
            <!--
              ⚠️ 「/ 总额 9,800」这一截 **后端没有接口**，所以整块不渲染。
                 不要留着假数字（用户会以为自己有 9,800），也不要显示 0（那是"额度是 0"）。
                 接口有了在这里解开即可。
            -->
          </div>
          <!--
            ⭐ 刷新失败时**必须说话**（#618 判据 3）。

            这个数可能是**几分钟前的**（store 失败时保留旧值，刻意不闪成「未登录」）。
            「保留旧值」本身是对的，但**不标注时间**就等于把旧值冒充新值 ——
            余额是钱，显示一个过期的数比显示「读不到」更危险。

            ⚠️ 有旧值 / 没旧值分开说：
              · 有旧值 + 时间 → 「显示的是 5 分钟前的值」（能判断还信不信）
              · 从没读到过   → 只有失败原因（余额位本来就是 `—`）
          -->
          {#if account.error}
            <p class="text-destructive flex flex-wrap items-center gap-x-1.5 text-xs">
              <span>{t().account.refreshFailed}</span>
              {#if staleHint}
                <span class="text-muted-foreground">· {staleHint}</span>
              {/if}
            </p>
          {/if}
        </div>

        <!--
          ⭐ 购买积分入口（#655）。

          ## 为什么就在这里（不是在设置里另开一栏）

          「余额」和「买余额」是同一件事的两面。分开就得多找一次。
          煊 2026-11-18 定：走 dialog，不跳商品购买页。

          ## ⚠️ 余额读不到时**也要能点**

          `account.info.balance === null` 表示「不知道」，不是「没救了」。
          不能因为「不知道多少」就断了买的路 —— 那正是最需要充值的时候。
        -->
        <Button size="sm" class="shrink-0" data-testid="buy-credits" onclick={() => (topupOpen = true)}>
          {t().account.buyCredits}
        </Button>
      </div>

      <!--
        ⚠️ **四列积分构成（基础/赠送/购买/奖励）与分隔线整块不渲染** ——
        后端没有这些接口（`AccountInfo` 里对应的 `usedToday` / `usedThisMonth` /
        `monthlyQuota` / `deviceCount` 都是 `null`）。

        判据：**没有数据就不占位置**。留四列全是「—」既占屏又让人以为"在加载"。

        将来补的时候：`AccountInfo` 加字段 → `DgcAccount::fetch()` 填 →
        在这里加一个 `{#if breakdown 有值}` 把原来那段 grid 放回来。
      -->
    </Card.Content>
  </Card.Root>

  <!--
    ②' LLM 连接诊断（#621）

    ⚠️ **为什么这东西必须有**：New API 对「积分耗尽」和「令牌失效」
    返回**完全相同**的 401 `Invalid token`。用户看到那句话的自然反应是
    「重新登录」—— 而 dgc 的令牌**永不更换**，重登拿回同一把，
    还是 401 ⇒ **死循环**。这里给出真因，把用户引到正确的动作上。

    ⚠️ **不自动调**：诊断会打 1~2 个网络请求。挂在 onMount 等于给
    每个正常用户加延迟，而 99% 的人不缺积分。
  -->
  <Card.Root class="[--card-spacing:--spacing(5)]">
    <Card.Content class="flex flex-col gap-3">
      <div class="flex items-start justify-between gap-3">
        <div class="flex flex-col gap-1">
          <span class="text-sm font-medium">{t().account.diagnoseLlm}</span>
          <p class="text-muted-foreground text-xs">{t().account.diagIntro}</p>
        </div>
        <Button
          size="sm"
          variant="outline"
          class="shrink-0"
          disabled={account.diagnosing}
          onclick={() => account.diagnose()}
        >
          {account.diagnosing ? t().account.diagnosing : t().account.diagnoseLlm}
        </Button>
      </div>

      {#if diagnosisText}
        <p class="text-sm">{diagnosisText}</p>
      {/if}

      <!--
        `diagnosed && !diagnosis` = 查过了，但数据源不提供诊断（dev 的 FakeAccount）。
        ⚠️ 不能跟「查出来是 Unknown」混：那是两种完全不同的处境。
      -->
      {#if account.diagnosed && !account.diagnosis}
        <p class="text-muted-foreground text-sm">{t().account.diagNotSupported}</p>
      {/if}

      {#if account.diagnoseError}
        <p class="text-destructive text-sm">{t().account.diagFailed(account.diagnoseError)}</p>
      {/if}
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

  <!-- 购买积分 dialog（#655）—— 由余额卡片上那个按钮打开 -->
  <TopupDialog bind:open={topupOpen} />
</section>
