<script lang="ts">
  /**
   * ⭐ **购买积分 dialog**（#655）—— 设计稿 `docs/design/feature/topup-dialog/v1-plan-cards.html`（12 屏）。
   *
   * 契约见 digitego-cloud `docs/contracts.md §2.4`。
   *
   * ## 这个文件只做界面
   *
   * | 层 | 在哪 |
   * |---|---|
   * | 业务规则（轮询节奏 / 状态判定 / 能不能重试） | `lib/account/payment.ts`（26 条单测） |
   * | 状态机（什么时候调什么 IPC） | `lib/account/topup-store.svelte.ts` |
   * | **渲染 + 文案** | 这里 |
   *
   * ## ⚠️⚠️ 三条铁律在界面上的落点
   *
   * ① **`payUrl` 用系统默认浏览器打开**（store 里做的），所以界面**必须明说**
   *    「已在你默认浏览器中打开」。开了浏览器却不告诉用户，是桌面应用最容易犯的错 ——
   *    用户的心理模型是「我点了个按钮，怎么什么都没发生」。
   *
   * ② **唯一可信的成功 = 轮询拿到 `paid`**。这一屏只在 `status.kind === "paid"`
   *    时出现，**不因为用户点了什么而出现**。浏览器回跳不算。
   *
   * ③ **前端不算钱**。所有金额/积分都是服务端给的展示串（`amountYuan` / `credits`），
   *    这里一个 `*` `/` 都不做。
   *
   * ## ⚠️ 状态判定不写 `?? "pending"`
   *
   * `status.kind` 是白名单 + `unknown`。**绝不要写兜底成 pending** ——
   * 那会让服务端将来新增的状态永远停在「等待支付」，用户付了钱看着转圈到过期。
   * `unknown` 分支必须把 `raw` 原文显示出来（报障时这是唯一线索）。
   */
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import { Button } from "$lib/components/ui/button/index.js";
  import { t } from "$lib/i18n/index.svelte";
  import { cn } from "$lib/utils.js";
  import { getTopupStore } from "$lib/account/topup-store.svelte";
  import { getAccountStore } from "$lib/account/store.svelte";
  /**
   * ✓ #683：`✕` / `✓` 两个字符图标换成 lucide。
   *
   * ## 为什么这个界面尤其该换
   *
   * 这两个字符在**花钱界面**上：
   *  · `✕` 是下单失败的错误图标 —— 在 `text-destructive` 里，字符本身着色跟着走，
   *    但读屏器念「乘号」，在「下单失败」的语境里完全听不出是错误
   *  · `✓` 是付款成功的大圆圈图标（`size-11`）—— **字号被拉到 `text-xl`**，
   *    emoji 字形在不同系统上胖矮不一，这个尺寸下尤其明显
   *
   * 判据同 `check-icons.mjs` 头部三宗罪：跳色 / 尺寸对不齐 / 读屏器念错。
   */
  import XIcon from "@lucide/svelte/icons/x";
  import CheckIcon from "@lucide/svelte/icons/check";
  import {
    formatCredits,
    payErrorAction,
    payErrorMessage,
    remainingMs,
    remainingParts,
    resultKindOf,
    samePriceUnit,
    type PaymentOrder,
    type PaymentPlan,
    type ResultKind,
  } from "$lib/account/payment";

  let { open = $bindable(false) }: { open?: boolean } = $props();

  const store = getTopupStore();
  /** 余额快照（「支付成功」那一屏要显示它变没变）。 */
  const account = getAccountStore();

  /** 关闭前的二次确认（只在 `waiting` 时出现）。 */
  let confirmingClose = $state(false);

  /** 打开时拉档位；关闭时停轮询。 */
  $effect(() => {
    if (open) {
      void store.open();
    } else {
      confirmingClose = false;
      store.close();
    }
  });

  /**
   * 倒计时用的 ticker。
   *
   * ⚠️ 只在 `waiting` 时跑，`$effect` 里 return 一个清理函数。
   *    不这么写的话，dialog 关掉之后这个 interval 还活着（泄漏 + 白烧 CPU）。
   */
  $effect(() => {
    if (!open || store.phase !== "waiting") return;
    const id = setInterval(() => store.tick(), 1000);
    return () => clearInterval(id);
  });

  /** 用户点 ✕ / 遮罩 / ESC 都走这里 —— `waiting` 时要先确认。 */
  function requestClose(): void {
    if (store.phase === "waiting") {
      confirmingClose = true;
      return;
    }
    open = false;
  }

  /** 真的关（确认之后，或非 waiting 状态）。 */
  function forceClose(): void {
    confirmingClose = false;
    open = false;
  }

  /** 下单成功 ⇒ 关不掉（要进 waiting），失败的提示留在 dialog 里。 */
  async function handlePay(): Promise<void> {
    await store.createOrder();
  }

  // ── 派生 ─────────────────────────────────────────
  /** 全档同价时的统一单价（`null` = 有差异，逐档显示）。 */
  const sameUnit = $derived(samePriceUnit(store.plans));

  /** 过期倒计时（只在 `waiting` 有意义）。 */
  const remaining = $derived(
    store.order ? remainingMs(store.order.expiresAt, store.now) : null,
  );
  const remainParts = $derived(remainingParts(remaining));

  /**
   * 底部主按钮的文案：未选时是中性「去支付」，已选时带金额。
   *
   * ⚠️ 未选时**不要说「请选择档位」** —— 左边 `foot-info` 已经说了同一句话，
   *    按钮上重复一遍只是噪音。按钮该说的是「这个动作是什么」（支付），
   *    只是暂时灰着。
   *
   * ⚠️ 也不要在这里写「用支付宝支付」（#1365）。选档那一刻 dgc 还没给 `gateway`
   *    （`/plans` 不带这个字段），海外用户拿着 `$5` 被指去支付宝就是写死的谎。
   *    通道名要显示也只能等 `POST /orders` 回来以后 —— 而那一步已经跳到收银页了。
   */
  const payLabel = $derived(
    store.selected
      ? t().topup.payWith(store.selected.amountYuan)
      : t().topup.payAction,
  );

  /**
   * 结果态该画哪一屏 —— 规则在 `payment.ts::resultKindOf`（可单测），
   * 这里只把 store 的两个事实喂进去。
   *
   * ⚠️ 为什么不能直接 `store.order.status.kind`：轮询「本地判过期」停下时
   *    `status` 仍是 `pending`，直接取 kind 会把过期显示成「未知状态」。
   *    详见 `resultKindOf` 的注释（我在实机上踩过这条）。
   */
  const resultKind = $derived<ResultKind>(
    resultKindOf(store.order?.status ?? null, store.phase === "result"),
  );

  /**
   * ⭐ **余额是不是已经刷新过了** —— 判据是 `loadedAt` 时间戳变大了。
   *
   * ## 为什么不用 `account.loading`
   *
   * `load()` 里有 `if (loading) return` —— store 自己已经触发过 load 时，
   * 我再调会**立即返回**（不等它完成），据此判断「刷新完了」是错的。
   *
   * ## 为什么不用「余额值变了」
   *
   * 新旧余额恰好相同时（两次付一样多、或本来就是这个数）比不出来。
   *
   * ⇒ 唯一结构上可靠的信号是 `loadedAt`：每次**成功** load 都更新它。
   *    paid 那一刻快照一次，之后观察到它变大 ⇒ 新数据到了。
   *
   * ⚠️ 拿不准就显示「正在更新…」—— 显示旧余额比不显示更糟
   *    （用户看到「支付成功」+「余额没变」会以为钱丢了）。
   *
   * ⚠️ `-1` = 还没快照过（`loadedAt` 本身可能是 `null`，不能拿 0 当哨兵）。
   */
  let paidLoadedAtSnapshot = $state(-1);
  $effect(() => {
    if (resultKind === "paid") {
      if (paidLoadedAtSnapshot < 0) paidLoadedAtSnapshot = account.loadedAt ?? 0;
    } else if (paidLoadedAtSnapshot >= 0) {
      paidLoadedAtSnapshot = -1;
    }
  });
  const balanceReady = $derived(
    resultKind === "paid" &&
      paidLoadedAtSnapshot >= 0 &&
      (account.loadedAt ?? 0) > paidLoadedAtSnapshot,
  );

  /** 错误条：下单失败 / 查询失败都是它。 */
  const activeError = $derived(store.orderError);

  /**
   * 下单失败后，**用户能不能再点那颗按钮**。
   *
   * ## 为什么必须真的用上 `payErrorAction`
   *
   * 这个函数在 `payment.ts` 里写过、测过，但**从来没被界面调用**（#1365）——
   * 于是「4xx 不给重试」这条判据只存在于单测里，按钮永远可点。
   * 一个没人调用的判据函数等于不存在。
   *
   * ## 只在 `createError` 阶段算
   *
   * `store.orderError` 在轮询失败（`pollError`）时也会被写 —— 那种错误属于另一屏、
   * 且有「继续轮询」的语义，不能拿它锁下单按钮。
   */
  const errAction = $derived(
    store.phase === "createError" && activeError
      ? payErrorAction(activeError)
      : null,
  );

  /** 服务端原话（能剥出 `detail` 就剥）—— 空串 = 没什么可说的。 */
  const errorDetail = $derived(activeError ? payErrorMessage(activeError) : "");

  /**
   * `unknown` 状态的**原始字符串** —— 必须显示出来。
   *
   * ⚠️ 报障时「服务端到底返回了什么」是唯一能查下去的线索。
   *    藏起来 = 用户只能说「它说状态不对」，我们只能猜。
   *
   * 非 unknown 分支给个占位（理论上走不到，类型上穷尽了）。
   */
  function statusRaw(o: PaymentOrder | null): string {
    if (o && o.status.kind === "unknown") return o.status.raw;
    return "—";
  }
</script>

<!--
  ⚠️ `preventDefault` on `interactOutside`/`escapeKeydown` 是**有意的**：
     `waiting` 时不能一碰遮罩就关（用户可能手滑），要走 `requestClose()` 确认。

  但**不能拦死** —— 确认框的主按钮是「仍然关闭」，不是「继续等待」。
  让人有一万种方法离不开一个对话框，比让他误关更糟。
-->
<Dialog.Root bind:open onOpenChange={(v) => !v && requestClose()}>
  <Dialog.Content
    class="sm:max-w-[680px]"
    data-testid="topup-dialog"
    onInteractOutside={(e) => e.preventDefault()}
    onEscapeKeydown={(e) => e.preventDefault()}
  >
    <Dialog.Header>
      <Dialog.Title>{t().topup.title}</Dialog.Title>
      <Dialog.Description>
        {#if store.phase === "waiting"}
          {t().topup.waitingSub}
        {:else if store.phase === "result" && resultKind === "paid"}
          {t().topup.paidTitle}
        {:else if store.phase === "result" && resultKind === "expired"}
          {t().topup.expiredTitle}
        {:else if store.phase === "result" && resultKind === "refunded"}
          {t().topup.refundedTitle}
        {:else if store.phase === "result"}
          {t().topup.unknownTitle}
        {:else}
          {t().topup.subtitle}
        {/if}
      </Dialog.Description>
    </Dialog.Header>

    <!-- ══════════ 关闭确认（waiting 时点 ✕）══════════ -->
    {#if confirmingClose}
      <div class="flex flex-col gap-3 py-2" data-testid="topup-close-confirm">
        <p class="text-sm font-medium">{t().topup.closeConfirmTitle}</p>
        <p class="text-muted-foreground text-sm leading-relaxed">
          {t().topup.closeConfirmDesc}
          <br /><br />
          {t().topup.closeConfirmDesc2}
        </p>
      </div>
      <Dialog.Footer>
        <Button variant="outline" onclick={() => (confirmingClose = false)}>
          {t().topup.keepWaiting}
        </Button>
        <Button onclick={forceClose}>{t().topup.closeAnyway}</Button>
      </Dialog.Footer>

      <!-- ══════════ ① 加载中 ══════════ -->
    {:else if store.phase === "loading" || store.phase === "idle"}
      <div class="grid grid-cols-3 gap-3 py-2" data-testid="topup-loading">
        {#each [0, 1, 2] as i (i)}
          <!-- 骨架高度对齐真实档位卡，加载完不跳动 -->
          <div class="bg-muted h-[140px] animate-pulse rounded-lg"></div>
        {/each}
      </div>
      <Dialog.Footer>
        <Button variant="ghost" onclick={forceClose}>{t().topup.cancel}</Button>
        <Button disabled>{t().topup.payAction}</Button>
      </Dialog.Footer>

      <!-- ══════════ ② 档位拉不到 ══════════ -->
    {:else if store.phase === "plansError"}
      <div
        class="border-border flex flex-col items-center gap-1.5 rounded-lg border border-dashed px-5 py-6 text-center"
        data-testid="topup-plans-error"
      >
        <span class="text-muted-foreground text-lg">!</span>
        <p class="text-sm font-medium">{t().topup.plansFailed}</p>
        <p class="text-muted-foreground max-w-[400px] text-xs leading-relaxed">
          {t().topup.plansFailedHint}
        </p>
        {#if store.plansError}
          <p class="text-muted-foreground/70 mt-1 max-w-[420px] font-mono text-[11px] break-all">
            {store.plansError.kind === "rejected"
              ? `HTTP ${store.plansError.status}`
              : store.plansError.kind}
          </p>
        {/if}
      </div>
      <Dialog.Footer>
        <Button variant="ghost" onclick={forceClose}>{t().topup.cancel}</Button>
        <Button onclick={() => store.retryPlans()}>{t().topup.retry}</Button>
      </Dialog.Footer>

      <!-- ══════════ ③ 选档（含下单失败的内联错误）══════════ -->
    {:else if store.phase === "choosing" || store.phase === "creating" || store.phase === "createError"}
      {@const busy = store.phase === "creating"}
      <div class="flex flex-col gap-3 py-1">
        {#if store.phase === "createError" && activeError}
          <div
            class="border-destructive/30 bg-destructive/8 flex items-start gap-2 rounded-lg border px-3 py-2.5"
            data-testid="topup-create-error"
          >
            <XIcon class="text-destructive mt-0.5 size-3.5 shrink-0" aria-hidden="true" />
            <div class="min-w-0 flex-1">
              <p class="text-sm">{t().topup.createFailed}</p>
              <!--
                ⭐ 服务端原话**升成人话一行**（#1365）。

                以前它跟状态码挤在下面那条 6px mono 里 —— 看得见但读不出，
                而这句话往往就是「该支付方式暂不可用」这种、直接决定用户下一步的事实。
                剥 `detail` 的规则在 `payment.ts::payErrorMessage`（可单测）。
              -->
              {#if errorDetail}
                <p
                  class="text-foreground/90 mt-1 text-xs break-words"
                  data-testid="topup-create-error-msg"
                >
                  {errorDetail}
                </p>
              {/if}
              <!-- ⚠️ 「钱没有被扣」必须有 —— 花钱的界面报错，用户第一反应是「是不是已经扣了」 -->
              <p
                class="text-muted-foreground mt-0.5 text-xs"
                data-testid="topup-not-charged"
              >
                {t().topup.notCharged}
              </p>
              <!--
                ⚠️ **下单超时 ≠ 下单失败**（阿呆 #668 review 第三节）。

                请求可能已经到了服务端并建了单，只是响应没回来 —— 而客户端
                看到的跟「完全没发出去」是同一个 `net` 错误。

                只在这种错误下提示：`rejected`（服务端明确拒绝）说明它收到了
                并拒绝了，不会留下订单，多说反而制造疑虑。
              -->
              {#if activeError.kind === "net"}
                <p class="text-muted-foreground mt-1 text-xs">
                  {t().topup.createTimeoutMaybeCreated}
                </p>
              {/if}
              <!--
                ⭐ 判据在 `payment.ts::payErrorAction`（可单测）；这里只渲染它的结论。

                为什么必须有一句而不是默默把按钮变灰：灰按钮不给原因，
                用户的第一反应是「界面坏了」，而不是「这一步现在做不了」。
              -->
              {#if errAction === "retry"}
                <!--
                  ⭐ 「接下来怎么做」**只说一遍，且跟着 `payErrorAction` 走**（#1365）。

                  这一屏以前是三张嘴同时说话：服务端原话（如「请刷新价目表后重试」）、
                  `notCharged`（尾巴上的「可以稍后重试」）、`cannotRetry`（「重试也没用」）
                  —— giveUp 时同一屏能看到「可以稍后重试」和「重试也没用」两句相反的话。
                  现在 `notCharged` 只陈述事实，建议只在这里出一句。
                -->
                <p class="text-muted-foreground mt-1 text-xs" data-testid="topup-can-retry">
                  {t().topup.canRetry}
                </p>
              {:else if errAction === "giveUp"}
                <p class="text-muted-foreground mt-1 text-xs" data-testid="topup-no-retry">
                  {t().topup.cannotRetry}
                </p>
              {:else if errAction === "refreshPlans"}
                <!--
                  ⚠️ 400 单独一条，**不能跟 giveUp 合并**（#1365）。

                  它俩以前共用一个 `giveUp`，于是那一屏只能写一句话：写「晚点再来」
                  对 400 是假的（重拉价目表才是一切，时间不是）；写「关掉重开会重拉价目表」
                  对 409 是假的（`/plans` 不看运营开关，重开还是那四档）。两句各错一边。

                  ⚠️ 这里绑的是**整个 400 类**，不是「跨区域那一种」：dgc 下单路径今天有
                  `UnknownPlanError`（档位不存在）+ `PlanNotAvailableError`（不在本区域）
                  两个 400，将来还可能新增。
                -->
                <p class="text-muted-foreground mt-1 text-xs" data-testid="topup-refresh-plans">
                  {t().topup.refreshPlans}
                </p>
              {:else if errAction === "relogin"}
                <p class="text-muted-foreground mt-1 text-xs" data-testid="topup-need-relogin">
                  {t().topup.needRelogin}
                </p>
              {/if}
              {#if activeError.kind === "rejected"}
                <!-- 状态码留作报障线索（正文已经单独显示了，不重复） -->
                <p class="text-muted-foreground/70 mt-1 font-mono text-[11px] break-all">
                  HTTP {activeError.status}
                </p>
              {/if}
            </div>
          </div>
        {/if}

        {#if store.plans.length === 0}
          <p class="text-muted-foreground py-6 text-center text-sm">{t().topup.noPlans}</p>
        {:else}
          <div class="grid grid-cols-3 gap-3" role="radiogroup">
            {#each store.plans as p (p.code)}
              {@const picked = store.selected?.code === p.code}
              <Button
                variant="ghost"
                role="radio"
                aria-checked={picked}
                disabled={busy}
                data-testid="topup-plan-{p.code}"
                class={cn(
                  "border-border flex h-auto flex-col items-stretch gap-0 rounded-lg border p-4 text-left",
                  "transition-colors hover:bg-muted",
                  picked && "border-primary ring-primary ring-1",
                  busy && !picked && "opacity-45",
                )}
                onclick={() => store.select(p)}
              >
                <span class="text-muted-foreground text-xs">{p.name}</span>
                <span class="mt-2 flex items-baseline gap-1">
                  <span class="text-[27px] leading-tight font-semibold tabular-nums">
                    {formatCredits(p.credits)}
                  </span>
                  <span class="text-muted-foreground text-xs">{t().topup.unitCredits}</span>
                </span>
                <!--
                  ⚠️ 分隔线用**独立元素**，不在金额 span 上写 `border-t`。
                     `border-t` + `border-dashed` 在实机里渲染成了四周虚线框
                     （`border-style: dashed` 作用于所有边，其余三边的宽度来自
                     别处 —— 与其推断源头，不如让「分隔线」和「文字」各管各的）。
                  判据：**能用结构表达的，不要靠样式推断。**
                -->
                <span class="bg-border mt-3 block h-px w-full"></span>
                <span class="mt-2.5 block text-[17px] font-medium tabular-nums">
                  {p.amountYuan}
                </span>
              </Button>
            {/each}
          </div>

          <!--
            ⭐ 单价说明 + 「退款口径」**同一行**（煊 2026-11-18：「能不能合并一行」）。

            ## 为什么能合并

            两条都是「付钱之前该知道的补充事实」，同一性质、同一层级。
            分两行会让第二行像踩着上一行落下来，白占一行高度。

            ## ⚠️ 单价那句为什么删掉了「买得多不再额外优惠」

            煊 2026-11-18：「那个买的多不再额外优惠 不用写了吧」。
            对 —— 「单价相同」四个字已经把这层意思说完了，再补一句是同一件事说两遍。
            **说清事实即可，不要替用户做推销式解释。**

            ## ⚠️ 退款这一句：从「绝对不可退」改成「邮件协商」（煊 2026-12-04）

            原来写的是「购买积分不可退款」—— **绝对句、没有例外**，而站点
            `portal/terms.html` 4.3 是两行：不支持退款 ＋ 「如因我们的原因按比例
            退未消耗部分」。客户端把例外也一起否了，而且是正对着 Paddle
            要审的那批海外 USD 用户（Paddle 是 MoR，欧盟 14 天搴回权）。

            煊的口径：「统一用邮件协商退款，**不要**用户自助退款的条约」。
            所以这句话只说「走哪条路」，**不承诺结果**（dgc 没有取消/退款接口）。

            ## ⚠️ 必须出现在付款之前

            这一屏是「看完价格、正要选档」的时刻，用户在这里做的是**花钱的决定**。
            放到付款成功之后是事后通告；放到 subtitle 又太早（那时他还没打算买）。

            ## ⚠️ 它跟 `refunded` 状态不矛盾（别以为是两套说法）

            | 文案 | 说的是 |
            |---|---|
            | 「退款请邮件协商」（这里） | **用户主动申请** —— 要发邮件谈 |
            | 「这笔订单已退款」（结果态） | **服务端主动退**（风控拦截 / 客服处理）—— 会发生 |

            两件事同时成立。以前这一行还是绝对句时，两层确实会打架；
            改成「邮件协商」之后字面上就不冲突了。
          -->
          {#if sameUnit}
            <p
              class="text-muted-foreground flex flex-wrap items-center gap-x-1.5 gap-y-1 text-xs"
              data-testid="topup-price-note"
            >
              <span
                class="border-muted-foreground/50 grid size-3.5 shrink-0 place-items-center rounded-full border text-[9px]"
                >i</span
              >
              <span>{t().topup.samePrice(sameUnit.unit)}</span>
              <span class="opacity-40">·</span>
              <span class="text-foreground/80" data-testid="topup-no-refund">
                {t().topup.refundNote}
              </span>
            </p>
          {:else}
            <!--
              ⚠️ 有差异时逐档显示单价，**不可退款单独一行** ——
                 这时已经是一列信息了，再往同一行挤会读不清。
            -->
            {#each store.plans as p (p.code)}
              <p class="text-muted-foreground text-xs">
                {p.name} · {p.unitPriceYuan} / {t().topup.unitCredits}
              </p>
            {/each}
            <p class="text-foreground/80 text-xs" data-testid="topup-no-refund">
              {t().topup.refundNote}
            </p>
          {/if}
        {/if}
      </div>

      <Dialog.Footer>
        <span class="text-muted-foreground mr-auto text-xs">
          {#if busy}
            {t().topup.creating}
          {:else if store.selected}
            {store.selected.name} · {formatCredits(store.selected.credits)}
            {t().topup.unitCredits}
          {:else}
            {t().topup.chooseHint}
          {/if}
        </span>
        <Button variant="ghost" disabled={busy} onclick={forceClose}>
          {t().topup.cancel}
        </Button>
        <Button
          disabled={busy || !store.selected || (errAction !== null && errAction !== "retry")}
          data-testid="topup-pay"
          onclick={() => void handlePay()}
        >
          {#if busy}
            <span
              class="border-primary-foreground/40 border-t-primary-foreground size-3 animate-spin rounded-full border-2"
            ></span>
            {t().topup.pleaseWait}
          {:else}
            {payLabel}
          {/if}
        </Button>
      </Dialog.Footer>

      <!-- ══════════ ④ 等待支付（本 dialog 最重的一屏）══════════ -->
    {:else if store.phase === "waiting"}
      {@const o = store.order}
      <div class="flex flex-col items-center gap-3 py-2 text-center">
        <div
          class="border-border border-t-primary size-11 shrink-0 animate-spin rounded-full border-[3px]"
        ></div>
        <p class="text-[15px] font-semibold">{t().topup.waitingTitle}</p>
        <!-- ⭐ 「已在你系统默认浏览器中打开」是这一屏的核心 -->
        <p class="text-muted-foreground max-w-[420px] text-xs leading-relaxed">
          {t().topup.openedInBrowser}
          <br />
          {t().topup.autoUpdate}
        </p>

        {#if o}
          <div
            class="border-border bg-muted grid w-full grid-cols-[1fr_auto] gap-x-4 gap-y-1.5 rounded-lg border px-3.5 py-3 text-left text-xs"
          >
            <!--
              ⚠️ 订单号独占一行 + `break-all`，**不用 `truncate`**。
                 `truncate` 会加省略号 —— 用户报障时念不出完整单号，
                 而我们查单偏偏需要它。宁可多占一行。
            -->
            <span class="text-muted-foreground col-span-2 mt-0.5">{t().topup.orderNo}</span>
            <span class="col-span-2 font-mono text-[11px] break-all">{o.orderNo}</span>
            <span class="text-muted-foreground">{t().topup.amountLabel}</span>
            <span class="text-right font-semibold tabular-nums">{o.amountYuan}</span>
            <span class="text-muted-foreground">{t().topup.creditsLabel}</span>
            <span class="text-right tabular-nums">{formatCredits(o.credits)}</span>
            {#if remainParts}
              <span class="text-muted-foreground">{t().topup.expiresLabel}</span>
              <span class="text-right tabular-nums">
                {t().topup.remaining(remainParts.minutes, remainParts.seconds)}
                {t().topup.expiresSuffix}
              </span>
            {/if}
          </div>
        {/if}

        <div class="text-muted-foreground flex items-center gap-2 text-xs">
          <span class="bg-primary size-1.5 shrink-0 animate-pulse rounded-full"></span>
          {t().topup.polling}
          <span class="opacity-40">·</span>
          <Button variant="link" size="xs" onclick={() => void store.checkNow()}>
            {t().topup.checkNow}
          </Button>
        </div>

        {#if store.openFailed}
          <p class="text-destructive text-xs" data-testid="topup-open-failed">
            {t().topup.openFailed}：{store.openFailed}
          </p>
        {/if}
      </div>

      <Dialog.Footer>
        <span class="text-muted-foreground mr-auto text-xs">{t().topup.noActionNeeded}</span>
        <!-- ⭐ 只是再开同一个 payUrl，**绝不重新下单** -->
        <Button variant="outline" onclick={() => void store.reopenPayUrl()}>
          {t().topup.reopen}
        </Button>
        <Button variant="ghost" onclick={requestClose}>{t().topup.close}</Button>
      </Dialog.Footer>

      <!-- ══════════ ⑤ 轮询连续失败 ══════════ -->
    {:else if store.phase === "pollError"}
      <div
        class="flex flex-col items-center gap-1.5 py-4 text-center"
        data-testid="topup-poll-error"
      >
        <p class="text-sm font-semibold">{t().topup.pollFailedTitle}</p>
        <p class="text-muted-foreground max-w-[420px] text-xs leading-relaxed">
          {t().topup.pollFailedDesc}
          <br />
          <!-- ⭐ 这句最重要：客户端没看到成功 ≠ 没到账 -->
          <strong class="text-foreground">{t().topup.pollFailedSafe}</strong>
        </p>
        {#if store.order}
          <p class="text-muted-foreground/70 mt-1 font-mono text-[11px]">
            {store.order.orderNo}
          </p>
        {/if}
      </div>
      <Dialog.Footer>
        <Button variant="ghost" onclick={forceClose}>{t().topup.later}</Button>
        <Button onclick={() => void store.checkNow()}>{t().topup.recheck}</Button>
      </Dialog.Footer>

      <!-- ══════════ ⑥ 结果态 ══════════ -->
    {:else if store.phase === "result"}
      {#if resultKind === "paid"}
        <!-- ⭐ 只有轮询拿到 paid 才进这里 -->
        <div
          class="flex flex-col items-center gap-2 py-4 text-center"
          data-testid="topup-result-paid"
        >
          <div class="bg-primary/12 text-primary grid size-11 place-items-center rounded-full">
            <CheckIcon class="size-5" aria-hidden="true" />
          </div>
          <p class="text-base font-semibold">{t().topup.paidTitle}</p>
          <p class="text-muted-foreground max-w-[420px] text-xs leading-relaxed">
            {t().topup.paidDesc(formatCredits(store.order?.credits ?? 0))}
          </p>

          <!--
            ⭐ 显示「当前余额」—— 用户看完「到账了」最想确认的就是这个数变了。

            ⚠️ 但**不能显示旧数字**：Rust 侧拿到 paid 时作废了余额缓存，
               账户 store 会重新拉。这期间 `balance` 可能还是旧值 ——
               那就会出现「付了钱余额没变」的假象，比不显示更糟。

            ⇒ 判据：**拿不准是不是新值，就明说在更新**（`balanceUpdating`）。
               这里用一个本地 `stale` 标记：轮询到 paid 的那一刻记下当时的余额快照，
               只有在 `account.load()` 之后（`account.info` 对象身份变了）才认为可信。
          -->
          <div
            class="border-border mt-1 grid w-full grid-cols-[1fr_auto] gap-x-4 gap-y-1.5 rounded-lg border px-3.5 py-2.5 text-left text-xs"
          >
            <span class="text-muted-foreground">{t().topup.currentBalance}</span>
            <span class="text-right font-medium tabular-nums">
              {#if balanceReady}
                {#if account.info.balance === null}
                  —
                {:else}
                  {formatCredits(account.info.balance)}
                {/if}
              {:else}
                <span class="text-muted-foreground">{t().topup.balanceUpdating}</span>
              {/if}
            </span>
            {#if store.order}
              <!--
                ⚠️ 订单号**独占一行**（`col-span-2`），不跟 label 挤在同一行的两列里。
                   放 `[1fr_auto]` 的右列会被 `auto` 撑到极限，把左列（和整个块）
                   压变形 —— 实测截图里字符都挤在一起了。
                判据：**长度不可控的内容，别放进 `auto` 列。**
              -->
              <span class="text-muted-foreground col-span-2 mt-1">{t().topup.orderNo}</span>
              <span class="col-span-2 font-mono text-[11px] break-all">{store.order.orderNo}</span>
            {/if}
          </div>
        </div>
        <Dialog.Footer>
          <Button data-testid="topup-done" onclick={forceClose}>{t().topup.done}</Button>
        </Dialog.Footer>

      {:else if resultKind === "expired"}
        {@render ResultBlock({
          icon: "!",
          title: t().topup.expiredTitle,
          desc: t().topup.expiredDesc,
          note: t().topup.expiredNoCharge,
          orderNo: store.order?.orderNo,
          testid: "topup-result-expired",
        })}
        <Dialog.Footer>
          <Button variant="ghost" onclick={forceClose}>{t().topup.cancel}</Button>
          <Button onclick={() => store.retryPlans()}>{t().topup.reorder}</Button>
        </Dialog.Footer>

      {:else if resultKind === "refunded"}
        {@render ResultBlock({
          icon: "↩",
          title: t().topup.refundedTitle,
          desc: t().topup.refundedDesc(store.order?.amountYuan ?? ""),
          note: t().topup.refundedContact,
          orderNo: store.order?.orderNo,
          testid: "topup-result-refunded",
        })}
        <Dialog.Footer>
          <Button onclick={forceClose}>{t().topup.gotIt}</Button>
        </Dialog.Footer>

      {:else if resultKind === "unknown"}
        <!--
          ⚠️ `unknown`（含任何将来新增的状态）。
          **必须把 raw 原文显示出来** —— 报障时「服务端到底返回了什么」是唯一线索。
        -->
        {@render ResultBlock({
          icon: "?",
          title: t().topup.unknownTitle,
          desc: t().topup.unknownDesc(statusRaw(store.order)),
          note: t().topup.unknownDontPay,
          orderNo: store.order?.orderNo,
          testid: "topup-result-unknown",
        })}
        <Dialog.Footer>
          <Button variant="outline" onclick={() => void store.checkNow()}>
            {t().topup.checkAgain}
          </Button>
          <Button onclick={forceClose}>{t().topup.gotIt}</Button>
        </Dialog.Footer>

      {:else}
        <!--
          ⚠️ 防御性兜底：理论上走不到（`resultKind` 的四种终态都有分支，
             `pending` 已被派生成 `expired`）。

          **但绝不把「我们没想到的情况」显示成「服务器返回了认不出的状态」** ——
          那句话是在指控服务端，而如果是我们的分支漏了，就是在甩锅。
          宁可显示一句中性的「正在确认」，也别指错方向。
        -->
        <div class="flex flex-col items-center gap-2 py-4 text-center">
          <p class="text-muted-foreground max-w-[420px] text-xs">{t().topup.polling}</p>
          <Button variant="outline" onclick={() => void store.checkNow()}>
            {t().topup.checkAgain}
          </Button>
        </div>
      {/if}
    {/if}
  </Dialog.Content>
</Dialog.Root>

<!--
  ⭐ 三个结果态（过期 / 退款 / 未知）长得一样，只有图标和文案不同 ——
     抽成 snippet 而不是复制三遍（复制必然漂移）。

  ⚠️ 用 `{#snippet}` 而不是 `<svelte:component>` —— runes 模式的写法。
-->
{#snippet ResultBlock(args: {
  icon: string;
  title: string;
  desc: string;
  note?: string;
  orderNo?: string;
  testid?: string;
})}
  <div
    class="flex flex-col items-center gap-2 py-4 text-center"
    data-testid={args.testid}
  >
    <div
      class="bg-muted text-muted-foreground grid size-11 place-items-center rounded-full text-lg"
    >
      {args.icon}
    </div>
    <p class="text-base font-semibold">{args.title}</p>
    <p class="text-muted-foreground max-w-[420px] text-xs leading-relaxed">{args.desc}</p>
    {#if args.note}
      <p class="text-muted-foreground max-w-[420px] text-xs leading-relaxed">
        <strong class="text-foreground">{args.note}</strong>
      </p>
    {/if}
    {#if args.orderNo}
      <p class="text-muted-foreground/70 mt-1 font-mono text-[11px]">{args.orderNo}</p>
    {/if}
  </div>
{/snippet}
