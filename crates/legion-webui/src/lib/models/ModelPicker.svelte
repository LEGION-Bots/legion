<script lang="ts">
  /**
   * ⭐ **模型 + 思考强度选择器**（issue #619）—— 聊天输入框那两个控件。
   *
   * ## 判据全在 `./model.ts`，这里只负责渲染
   *
   * | 这里做的 | 判据在哪 |
   * |---|---|
   * | 「当前是哪个」 | `currentPick()` —— **不许**用 `models[0]` 兜底 |
   * | 「能不能看图」 | `visionBlocked()` —— 只有 `false` 才拦，`null` 放行 |
   * | 「上下文多大」 | `contextLabel()` —— `0` = 未知，不显示 |
   * | 「空 / 故障」 | `catalogState()` —— `empty` 不是错误 |
   * | 「改一个别抹掉另两个」 | `withModel()` / `withEffort()` |
   *
   * ## ⚠️ 三条交互纪律
   *
   * 1. **懒加载**：第一次打开菜单才拉 `listModels`（打网络，15s 超时）——
   *    启动路径上拉一次会让没登录的用户干等 15 秒。
   * 2. **向上弹**：输入框在窗口底部，向下弹会被边缘切掉。
   * 3. **错误留着**：保存失败的那句话（可能是「写进配置了但这轮不生效」）
   *    必须显示出来 —— 吞掉它用户就会一直点。
   */
  import { t } from "$lib/i18n/index.svelte";
  import type { Agent } from "$lib/workbench/model";
  import type { ModelEffortValue } from "$lib/ipc/contract";
  import Menu, { type MenuItem } from "$lib/components/Menu.svelte";
  // ⚠️ **模块级单例**（不是每个组件造一个）—— 只有这样 `domain:changed`
  //    的刷新才能刷到它（详见 store.svelte.ts 里那段注释）。
  import { modelsStore as store } from "./store.svelte";
  import {
    EFFORT_VALUES,
    buildModelList,
    catalogState,
    contextLabel,
    currentPick,
    modelLabel,
    prefsOf,
    visionBlocked,
    withEffort,
    withModel,
  } from "./model";
  import { cn } from "$lib/utils.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import { ChevronDown } from "@lucide/svelte";

  let { agent }: { agent: Agent | null } = $props();

  /** 现在实际生效的三元组（刚保存过的走 override，否则用 profile 里的值） */
  const prefs = $derived(agent ? store.prefsFor(agent.id, agent) : prefsOf(null));

  /** 「当前是哪个模型」—— 两态，`default` 时 `display` 可能是 `null`（不知道） */
  const pick = $derived(currentPick(prefs.model, store.choices));

  /** 清单三态（`ready` / `empty` / `unavailable`） */
  const catalog = $derived(catalogState(store.choices));

  /** 触发按钮上的模型名 —— **不知道就叫「默认」**，不编名字 */
  const modelText = $derived(pick.display ?? t().models.followDefault);

  /** 触发按钮上的强度名 */
  const effortText = $derived(
    prefs.effort === null ? t().models.effortDefault : effortLabel(prefs.effort),
  );

  function effortLabel(e: ModelEffortValue): string {
    switch (e) {
      case "minimal":
        return t().models.effortMinimal;
      case "low":
        return t().models.effortLow;
      case "medium":
        return t().models.effortMedium;
      case "high":
        return t().models.effortHigh;
      case "xhigh":
        return t().models.effortXhigh;
    }
  }

  /**
   * 菜单里的右侧小字：上下文 + 「不能看图」。
   *
   * ⚠️ 两个都是**可能没有**的：`context: 0` 不显示，`vision: null` 也不显示
   *    （不知道 ≠ 不能，写成「不能看图」就是编）。
   */
  function hintOf(m: { context: number; vision: boolean | null }): string | undefined {
    const parts: string[] = [];
    const ctx = contextLabel(m.context);
    if (ctx) parts.push(ctx);
    if (visionBlocked(m.vision)) parts.push(t().models.noVision);
    return parts.length > 0 ? parts.join(" · ") : undefined;
  }

  /** 模型菜单的项 */
  const modelItems = $derived.by((): MenuItem[] => {
    const items: MenuItem[] = [];

    // ① 配的模型**不在清单里**（自定义 provider / 清单没拉到）——
    //    放在最上面并标记，因为它就是当前值。**不许「纠正」它。**
    if (pick.kind === "explicit" && pick.offCatalog) {
      items.push({
        id: `cur:${pick.model}`,
        label: pick.display,
        hint: t().models.offCatalog,
        checked: true,
        // 已经是它了，点了不会有变化 —— 但仍然可点（关闭菜单）
        onSelect: () => {},
      });
    }

    // ② 「跟随平台默认」——
    //    ⚠️ 即使 `defaultModel` 是 null（不知道默认是谁）也要有这一项：
    //       那是**唯一诚实**的「我不单独指定」的表达。
    items.push({
      id: "default",
      label: t().models.useDefault,
      hint: store.choices?.defaultModel ?? undefined,
      checked: pick.kind === "default",
      onSelect: () => void chooseModel(null),
    });

    // ③ 服务端给的顺序 = 商品排序，**原样铺开**
    for (const m of buildModelList(store.choices)) {
      items.push({
        id: `m:${m.model}`,
        label: modelLabel(m),
        hint: hintOf(m),
        // ⚠️ **只在「显式选了它」时打勾**。
        //    默认态不打勾 —— 否则「跟随平台默认」和它下面那个模型会**同时有两个勾**，
        //    看起来像选了俩。当前生效的是哪个，触发按钮上已经写着。
        checked: pick.kind === "explicit" && pick.model === m.model,
        onSelect: () => void chooseModel(m.model),
      });
    }

    // ⭐ 最后一项：强制刷新（真打网络）。
    //
    // 为什么必须有个手动入口：清单走缓存，最长 24h 才自然刷新。
    // 用户刚买了新模型 / 服务端刚上架时，需要一个「我现在就要看到最新」的按钮。
    // 放在列表最后 —— 它是**兜底动作**，不该抢了模型选择的注意力。
    items.push({
      id: "refresh",
      label: t().models.refresh,
      onSelect: () => void store.load(true),
    });

    return items;
  });

  /** 强度菜单的项 —— 「默认档」+ 五档 */
  const effortItems = $derived.by((): MenuItem[] => [
    {
      id: "e:default",
      label: t().models.effortDefault,
      checked: prefs.effort === null,
      onSelect: () => void chooseEffort(null),
    },
    ...EFFORT_VALUES.map((e) => ({
      id: `e:${e}`,
      label: effortLabel(e),
      checked: prefs.effort === e,
      onSelect: () => void chooseEffort(e),
    })),
  ]);

  /**
   * 清单拉不到 / 还没拉 / 空的时候，菜单顶上先说明白**为什么**。
   *
   * ⚠️ 三种说法不能混：
   * · 加载中 → 「加载模型清单…」
   * · `empty` → 「暂无可选模型」（**不是错误**）
   * · 拉不到 → 后端给的原因原样显示（它知道是没登录还是网络）
   */
  const notice = $derived.by((): string | null => {
    if (store.loading) return t().models.loading;
    if (catalog === "empty") return t().models.empty;
    if (catalog === "unavailable") {
      return (
        store.choices?.unavailableReason ??
        store.error ??
        t().models.unavailable
      );
    }
    // ⭐ 清单**可能过时**（超过 TTL）—— 必须说出来，否则用户拿着三天前的清单当实时的用。
    //    ⚠️ 这**不是错误**（数据还能用），所以用提示色而不是 danger 色。
    if (store.stale) return t().models.staleNote;
    return null;
  });

  async function chooseModel(model: string | null) {
    if (!agent) return;
    // ⚠️ 用 `withModel` —— 它会把**当前的思考强度**一并带上。
    //    只传 model 会把用户设的 effort 抹回平台默认（而界面上看不出来）。
    const ok = await store.save(agent.id, withModel(prefs, model));
    if (ok) flashSaved();
  }

  async function chooseEffort(effort: ModelEffortValue | null) {
    if (!agent) return;
    // 镜面：只传 effort 会把模型清回平台默认
    const ok = await store.save(agent.id, withEffort(prefs, effort));
    if (ok) flashSaved();
  }

  /**
   * 保存成功后闪一句「下一轮生效」。
   *
   * ## ⚠️ 为什么是「闪一下」而不是常驻
   *
   * 常驻的话输入框底部永远多一行字（而绝大多数时候用户没在改模型）。
   * 而**改完那一刻**正是用户会怀疑「生效了吗」的时刻 —— 那就那一会儿说。
   *
   * 4 秒：够读完一句话，又不至于赖着不走。
   */
  let flash = $state(false);
  let flashTimer: ReturnType<typeof setTimeout> | null = null;
  function flashSaved() {
    flash = true;
    if (flashTimer) clearTimeout(flashTimer);
    flashTimer = setTimeout(() => (flash = false), 4000);
  }
  $effect(() => () => {
    if (flashTimer) clearTimeout(flashTimer);
  });

  /** 打开菜单：清掉上一次的错误 + 按需拉清单 */
  function openMenu(toggle: () => void) {
    store.clearError();
    void store.load();
    toggle();
  }
</script>

<!--
  ⭐ 两个胶囊 + 发送按钮挤在同一排（跟 shadcn 官方 prompt-input 示例同一布局）：

      `[+]  …  [模型 ▾]  [思考强度 默认档 ▾]  [↑]`

  ⚠️ 用 `InputGroup.Button`（`variant="outline"` + `rounded-full`）——
     裸 `<button>` 会撞 `check:tokens` 的裸元素闸门，而且跟同排按钮长相不一致。

  ⚠️ 菜单向上弹（`placement="above"`）：输入框在窗口底部，向下弹会被边缘切掉。
-->
<div class="mp" data-testid="model-picker">
  <Menu items={modelItems} align="left" placement="above" minWidth="16rem">
    {#snippet trigger(open, toggle)}
      <InputGroup.Button
        variant="outline"
        size="sm"
        class={cn("mp-btn", open && "mp-btn-open")}
        title={t().models.model}
        aria-label={t().models.model}
        aria-haspopup="menu"
        aria-expanded={open}
        data-testid="model-trigger"
        disabled={!agent}
        onclick={() => openMenu(toggle)}
      >
        <span class="mp-name">{modelText}</span>
        <ChevronDown class="mp-caret" size={13} aria-hidden="true" />
      </InputGroup.Button>
    {/snippet}
  </Menu>

  <Menu items={effortItems} align="left" placement="above" minWidth="11rem">
    {#snippet trigger(open, toggle)}
      <InputGroup.Button
        variant="outline"
        size="sm"
        class={cn("mp-btn", open && "mp-btn-open")}
        title={t().models.effort}
        aria-label={t().models.effort}
        aria-haspopup="menu"
        aria-expanded={open}
        data-testid="effort-trigger"
        disabled={!agent}
        onclick={() => openMenu(toggle)}
      >
        <!--
          ⚠️ 前缀「思考强度」常驻显示 —— 光写「默认档」/「高」用户不知道这是哪个维度
             （官方示例也是 `Effort  Medium` 这个形状）。
        -->
        <span class="mp-kicker">{t().models.effort}</span>
        <span class="mp-name">{effortText}</span>
        <ChevronDown class="mp-caret" size={13} aria-hidden="true" />
      </InputGroup.Button>
    {/snippet}
  </Menu>

  <!--
    ⚠️ 提示条是**绝对定位的浮层**，挂在 `.mp` 上面 —— 不占布局。

    为什么不挤在这一排里：保存失败那句错误很长（「已经写进配置了，但路由表重载失败 ⇒
    这一轮不会生效（重启后才行）」），挤在按钮中间只会被截断或把胶囊压变形；
    而截断了用户就只知道「出错了」，不知道**错在哪、下一步做什么**。

    `aria-live="polite"`：加载完 / 保存失败要能被读屏器念出来。
  -->
  {#if store.loading}
    <p class="mp-msg" data-testid="model-loading" aria-live="polite">
      {t().models.loading}
    </p>
  {:else if notice}
    <p class="mp-msg" data-testid="model-notice" aria-live="polite">{notice}</p>
  {:else if flash && !store.saveFailed}
    <p class="mp-msg" data-testid="model-applied" aria-live="polite">
      {t().models.applyNextTurn}
    </p>
  {/if}

  {#if store.saveFailed && !store.loading && !notice}
    <p class="mp-msg mp-msg-bad" role="alert" data-testid="model-error">
      {t().models.saveFailed}{store.error ? `：${store.error}` : ""}
    </p>
  {/if}
</div>

<style>
  /* 这一层只负责「把两个胶囊排成一行、并当提示气泡的定位上下文」 */
  .mp {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
    min-width: 0;
  }

  /*
    ⚠️ `max-width` + `min-width: 0` 都必须给：
       模型名可能很长（`opencode-go/qwen3.8-flash`），
       不给的话它会把发送按钮挤出输入框（`text-overflow` 也失效）。
  */
  .mp-btn {
    max-width: 14rem;
    min-width: 0;
    border-radius: 9999px;
    color: var(--text-2);
    font-size: 12px;
  }
  .mp-btn-open {
    color: var(--text-1);
  }

  /* 「思考强度」那个前缀 —— 比取值弱一档，官方示例也是这个层级关系 */
  .mp-kicker {
    flex: 0 0 auto;
    color: var(--text-4);
  }

  .mp-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .mp-caret {
    flex: 0 0 auto;
    opacity: 0.6;
  }

  /*
    ⭐ 提示气泡：浮在这一排**上方**，右对齐（贴着发送按钮那一侧）。

    ⚠️ `width: max-content` + `max-width` —— 短消息（「默认档」）不该被拉成一整行，
       长消息（那句「路由表重载失败」）又要能换行读完。
    ⚠️ `pointer-events: none` —— 它只是说明文字，不该挡住下面输入框的点击。
  */
  .mp-msg {
    position: absolute;
    right: 0;
    bottom: calc(100% + var(--sp-2));
    z-index: 20;
    width: max-content;
    max-width: 24rem;
    margin: 0;
    padding: var(--sp-1) var(--sp-2);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--pane-2);
    box-shadow: var(--shadow-pop);
    color: var(--text-3);
    font-size: 11.5px;
    line-height: 1.45;
    white-space: normal;
    pointer-events: none;
  }

  /* ⚠️ 保存失败是**真错误**（可能是「写进去了但这轮不生效」）—— 用 danger 色，别跟提示混 */
  .mp-msg-bad {
    color: var(--danger);
    border-color: var(--danger);
  }
</style>
