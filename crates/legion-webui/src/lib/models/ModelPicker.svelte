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
  // ⭐ 用**官方的 `DropdownMenu`**，不是自己搓的 `Menu`
  //
  // ## ⚠️ 这一条是我该反省的（2026-11-17 煊指出）
  //
  // 第一版我写了个 `Menu.svelte`，理由是「项目里没有 menu / popover」。
  // **那个前提是错的** —— `lib/components/ui/dropdown-menu/` 一直存在，
  // 22 个文件，bits-ui 全套（含 `RadioGroup` / `Group` / `Label` / `Separator`）。
  //
  // 自己搓的代价这次真的显现了：它**没有 `max-height`**，
  // 也没有 portal —— 清单长到 93 条时（byok 的 magpie 网关）
  // 菜单一路长到窗口顶端，的的确确「突破天际」。
  //
  // 而官方 `DropdownMenu.Content` 自带：
  //   · `max-h-(--bits-dropdown-menu-content-available-height)` —— 按可用空间自动封顶
  //   · `overflow-y-auto` —— 超了内部滚动
  //   · `DropdownMenuPortal` —— 挂 body，不会被任何祖先的 `overflow: hidden` 截掉
  //   · 键盘（↑↓ / Home / End / Esc / 焦点陷阱）—— bits-ui 全带
  //
  // ⇒ 自己搓一个「通用下拉」在这里没有正当理由。
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  // ⚠️ **模块级单例**（不是每个组件造一个）—— 只有这样 `domain:changed`
  //    的刷新才能刷到它（详见 store.svelte.ts 里那段注释）。
  import { modelsStore as store } from "./store.svelte";
  import {
    EFFORT_VALUES,
    buildModelList,
    catalogState,
    contextLabel,
    currentPick,
    groupByProvider,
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
  /**
   * 模型菜单的**分组**（照官方示例的 `providers` 形状）。
   *
   * ⚠️ 分组顺序 / 组内顺序都**原样**（服务端 = 商品排序，不许重排）。
   * ⚠️ 现在 provider 信息还没有（#625 的 P1），所以恒为一个无名组。
   */
  const modelGroups = $derived(
    groupByProvider(buildModelList(store.choices)),
  );

  /**
   * `RadioGroup` 绑定的值 —— **必须能表达「不指定」**。
   *
   * 传 `null` 给 RadioGroup 表示「没有一项被选中」，那正是「跟随平台默认」。
   * ⚠️ 别为了「总得有个选中项」而填 `models[0]` —— 那是 #619 明令禁止的兜底。
   */
  const modelValue = $derived(
    pick.kind === "explicit" ? pick.model : "\u0000default",
  );

  function onPickModel(v: string) {
    void chooseModel(v === "\u0000default" ? null : v);
  }

  const effortValue = $derived(prefs.effort ?? "\u0000default");

  function onPickEffort(v: string) {
    // ⚠️ RadioGroup 给的是 `string`，而域里是 `ModelEffortValue` 联合 ——
    //    收窄靠 `EFFORT_VALUES`（**唯一真源**，不是新写一份 switch）。
    const hit = EFFORT_VALUES.find((e) => e === v);
    void chooseEffort(hit ?? null);
  }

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

  ⚠️ 用 `InputGroup.Button`（`variant="outline"`）—— 裸 `<button>` 会撞
     `check:tokens` 的裸元素闸门，而且跟同排按钮长相不一致。

  ⚠️ 菜单用官方 `DropdownMenu`：它自带 `max-h` + 滚动 + portal
     （自己搓的那个没有，清单长的时候会突破天际 —— 2026-11-17 的教训）。
-->
<div class="mp" data-testid="model-picker">
  <DropdownMenu.Root>
    <DropdownMenu.Trigger>
      {#snippet child({ props })}
        <InputGroup.Button
          {...props}
          variant="outline"
          size="sm"
          class="mp-btn"
          aria-label={t().models.model}
          data-testid="model-trigger"
          disabled={!agent}
        >
          <span class="mp-name">{modelText}</span>
          <ChevronDown class="mp-caret" size={13} aria-hidden="true" />
        </InputGroup.Button>
      {/snippet}
    </DropdownMenu.Trigger>

    <DropdownMenu.Content align="start" class="w-auto! min-w-72 max-w-[26rem]">
      <DropdownMenu.RadioGroup value={modelValue} onValueChange={onPickModel}>
        <!-- ① 「跟随平台默认」—— ⚠️ 即使不知道默认是哪个也要有这一项，
                 那是**唯一诚实**的「我不单独指定」的表达 -->
        <DropdownMenu.RadioItem value="\u0000default" closeOnSelect>
          {t().models.useDefault}
          {#if store.choices?.defaultModel}
            <span class="mp-hint">{store.choices.defaultModel}</span>
          {/if}
        </DropdownMenu.RadioItem>

        <!-- ② 配的模型**不在清单里**（自定义 provider / 清单没拉到）——
                 它**就是当前值**，必须让用户看得见。**不许「纠正」它。** -->
        {#if pick.kind === "explicit" && pick.offCatalog}
          <DropdownMenu.Separator />
          <DropdownMenu.Group>
            <DropdownMenu.Label>{t().models.offCatalog}</DropdownMenu.Label>
            <DropdownMenu.RadioItem value={pick.model} closeOnSelect>
              {pick.display}
            </DropdownMenu.RadioItem>
          </DropdownMenu.Group>
        {/if}

        <!-- ③ 服务端清单 —— 按 provider 分组（现在恒为一组无名） -->
        {#each modelGroups as group, gi (group.title ?? `g${gi}`)}
          <DropdownMenu.Separator />
          <DropdownMenu.Group>
            {#if group.title}
              <DropdownMenu.Label>{group.title}</DropdownMenu.Label>
            {/if}
            {#each group.models as m (m.model)}
              <DropdownMenu.RadioItem value={m.model} closeOnSelect>
                {modelLabel(m)}
                {#if hintOf(m)}
                  <span class="mp-hint">{hintOf(m)}</span>
                {/if}
              </DropdownMenu.RadioItem>
            {/each}
          </DropdownMenu.Group>
        {/each}

        <!-- ④ 状态说明（加载中 / 空 / 拉不到 / 过期）—— 放在清单**下面**，
                 因为它是「关于这份清单的一句话」，不是选项 -->
        {#if notice}
          <DropdownMenu.Separator />
          <div class="mp-note" data-testid="model-notice">{notice}</div>
        {/if}

        <!-- ⑤ 强制刷新（真打网络）—— 兜底动作，放最后 -->
        <DropdownMenu.Separator />
        <DropdownMenu.Item onSelect={() => void store.load(true)}>
          {t().models.refresh}
        </DropdownMenu.Item>
      </DropdownMenu.RadioGroup>
    </DropdownMenu.Content>
  </DropdownMenu.Root>

  <DropdownMenu.Root>
    <DropdownMenu.Trigger>
      {#snippet child({ props })}
        <InputGroup.Button
          {...props}
          variant="outline"
          size="sm"
          class="mp-btn"
          aria-label={t().models.effort}
          data-testid="effort-trigger"
          disabled={!agent}
        >
          <!--
            ⚠️ 前缀「思考强度」常驻 —— 只写「默认档」/「高」用户不知道这是哪个维度
               （官方示例是 `Effort  Medium` 这个形状）。
          -->
          <span class="mp-kicker">{t().models.effort}</span>
          <span class="mp-name">{effortText}</span>
          <ChevronDown class="mp-caret" size={13} aria-hidden="true" />
        </InputGroup.Button>
      {/snippet}
    </DropdownMenu.Trigger>

    <DropdownMenu.Content align="start" class="w-auto! min-w-48 max-w-72">
      <DropdownMenu.Group>
        <DropdownMenu.Label>{t().models.effort}</DropdownMenu.Label>
        <DropdownMenu.RadioGroup value={effortValue} onValueChange={onPickEffort}>
          <DropdownMenu.RadioItem value="\u0000default" closeOnSelect>
            {t().models.effortDefault}
          </DropdownMenu.RadioItem>
          {#each EFFORT_VALUES as e (e)}
            <DropdownMenu.RadioItem value={e} closeOnSelect>
              {effortLabel(e)}
            </DropdownMenu.RadioItem>
          {/each}
        </DropdownMenu.RadioGroup>
      </DropdownMenu.Group>
    </DropdownMenu.Content>
  </DropdownMenu.Root>

  <!--
    ⚠️ 提示条还是**浮层**（挂在 `.mp` 上面），不挤这一排：
       保存失败那句错误很长（「已经写进配置了，但路由表重载失败 ⇒ 这一轮不会生效」），
       挤在按钮中间只会被截断；截断了用户就只知道「出错了」，不知道该怎么办。

       （清单状态那条已经挪进菜单里了 —— 它在菜单里更合适：
        那是「关于这份清单」的说明，跟选项放在一起用户才看得到上下文。）
  -->
  {#if store.saveFailed}
    <p class="mp-msg mp-msg-bad" role="alert" data-testid="model-error">
      {t().models.saveFailed}{store.error ? `：${store.error}` : ""}
    </p>
  {:else if flash}
    <p class="mp-msg" data-testid="model-applied" aria-live="polite">
      {t().models.applyNextTurn}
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
    ⚠️ 宽度**不能**跟触发按钮一样窄（官方 Content 默认 `w-(--anchor-width)`）——
       模型名 + 上下文大小放不下，会全被 `truncate` 掉。
       `max-h` 由官方那套 `--bits-dropdown-menu-content-available-height` 管，
       这里**不要**再写一个死的 `max-height`（两处都设 ⇒ 一定有一处是错的）。
  */
  /*
    菜单项右侧的次要信息（上下文大小 / 「不能看图」）。

    ## ⚠️ 不要 `margin-left: auto`

    官方 `RadioItem` 内部有一个**绝对定位**的选中勾
    （`right-2`，占 `pr-8` 的右内边距）。用 `auto` 会把 hint 推到那个勾底下，
    两个东西叠在一起（实测截图里「不能看图」压在模型名右边、还伸到了勾的位置）。

    ⇒ 用 `grid` 把「名字」和「hint」分成两列：名字占满剩余，hint 定宽靠右，
       两者都不会跑到指示器那 32px 里。
  */
  .mp-content :global([data-slot="dropdown-menu-radio-item"]) {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    column-gap: var(--sp-2);
  }
  .mp-hint {
    grid-column: 2;
    justify-self: end;
    flex: 0 0 auto;
    font-size: 11.5px;
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }

  /* 菜单里的状态说明（加载中 / 空 / 拉不到 / 过期）—— 不是可点项 */
  .mp-note {
    padding: var(--sp-1) var(--sp-2);
    font-size: 11.5px;
    line-height: 1.45;
    color: var(--text-4);
    white-space: normal;
  }

  /*
    ⭐ 保存失败的提示：浮在这一排**上方**，右对齐。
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

  /* ⚠️ 保存失败是**真错误** —— 用 danger 色，别跟提示混 */
  .mp-msg-bad {
    color: var(--danger);
    border-color: var(--danger);
  }
</style>
