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
    matchesModel,
    modelLabel,
    parsePickKey,
    pickKey,
    prefsOf,
    visionBlocked,
    withEffort,
    withModel,
  } from "./model";
  import { effortGaugeSvg, effortLevel, effortTone } from "./effort-gauge";
  import { cn } from "$lib/utils.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import { ChevronDown, Search } from "@lucide/svelte";

  let { agent }: { agent: Agent | null } = $props();

  /** 现在实际生效的三元组（刚保存过的走 override，否则用 profile 里的值） */
  const prefs = $derived(agent ? store.prefsFor(agent.id, agent) : prefsOf(null));

  /** 「当前是哪个模型」—— 两态，`default` 时 `display` 可能是 `null`（不知道） */
  const pick = $derived(
    currentPick(prefs.model, store.choices, prefs.provider),
  );

  /** 清单三态（`ready` / `empty` / `unavailable`） */
  const catalog = $derived(catalogState(store.choices));

  /** 触发按钮上的模型名 —— **不知道就叫「默认」**，不编名字 */
  const modelText = $derived(pick.display ?? t().models.followDefault);

  /** 触发按钮上的强度名 —— **不再画在按钮上**，只进 `aria-label` / `title`（见下） */
  const effortText = $derived(
    prefs.effort === null ? t().models.effortDefault : effortLabel(prefs.effort),
  );

  /**
   * 触发按钮上的**仪表** —— 五档转指针，「不设」画虚线空表盘。
   *
   * ## ⚠️ 按钮上不写档名了（煊 2026-11-20）
   *
   * > 文字我觉得不要了，直接用仪表图标就好了。
   *
   * 原样态是 `思考强度 默认档 ⌄` —— 4 个汉字 + 3 个汉字，跟左边的模型名
   * 一样重、一样宽，一排两个文字控件分不出主次。换成图标后按钮从 108px 缩到 36px。
   *
   * **代价必须记在这儿**：档名没了，只剩指针角度能说「第几档」。
   * ⇒ 所以 `aria-label` / `title` 都带上完整档名（悬停 + 读屏器补上这一句），
   *   图形那边也把指针调粗调长让 16px 能读（理由在 `./effort-gauge.ts` 文件头）。
   *
   * ⚠️ 尺寸参数没传 —— `InputGroup.Button` 里有一条
   *   `[&>svg:not([class*='size-'])]:size-4` 会把没有 `size-*` 类的 svg 拉成 16px，
   *   传多少都被盖。实测过，别以为改这里能改大小。
   */
  const effortGauge = $derived(effortGaugeSvg(effortLevel(prefs.effort)));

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
  let query = $state("");
  let searchInput = $state<HTMLInputElement | null>(null);
  const groups = $derived(groupByProvider(buildModelList(store.choices)));
  const modelGroups = $derived(query.trim()
    ? groups.map((g) => ({ ...g, models: g.models.filter((m) => matchesModel(m, query)) }))
        .filter((g) => g.models.length > 0)
    : groups);
  const showOffCatalog = $derived(
    pick.kind === "explicit" && pick.offCatalog && matchesModel(pick, query),
  );

  function searchKeydown(event: KeyboardEvent) {
    // 保留菜单导航，避免 typeahead 抢走输入焦点。
    if (event.isComposing || !["Escape", "Tab", "ArrowDown", "ArrowUp"].includes(event.key)) {
      event.stopPropagation();
      if (!event.isComposing && event.key === "Enter") event.preventDefault();
    }
  }

  /**
   * `RadioGroup` 绑定的值 —— 菜单项的 key（`provider:model`，见 [`pickKey`]）。
   *
   * ## ⭐ 默认态（profile 没配过 model）⇒ 打勾在**平台默认那个模型**上
   *
   * 煊 2026-11-17：`ModelOption` 有 `isDefault` 字段，没配过就用它标出「你现在用的是这个」。
   *
   * 这样比「一个勾都没有」好：用户能看见当前真实用的是什么，
   * 而不是对着一个空选择器猜。
   *
   * ⚠️ 而且**安全**：RadioGroup 的值没变就不会触发 `onValueChange`
   *    ⇒ 用户点那个已经打勾的项**不会**写盘、不会把「跟随默认」变成「显式绑死」。
   *
   * ## ⚠️⚠️ 不能给 `undefined`
   *
   * 实测（反证两遍）：`value={undefined}` 时 **`DropdownMenu.Content` 整块不渲染** ——
   * 而 `aria-expanded` 还是 `"true"`。状态对、界面空，最难查的一类。
   * ⇒ 不知道用哪个就打空串。
   */
  const modelValue = $derived(pick.key ?? "");

  /**
   * 选了某一项。
   *
   * ⚠️ 收到的 key 里**带着 provider** —— 必须一起传回 `set_agent_model`
   *    （唯一标识是 `(provider, model)`，只传 model 会走错上游、花错账户）。
   */
  function onPickModel(key: string) {
    const { provider, model } = parsePickKey(key);
    void chooseModel(model, provider);
  }

  /**
   * 强度菜单里「默认档」那一项的值。
   *
   * ⚠️ 用**普通字符串**（不是 `\u0000` 那种控制字符哨兵）：
   *    它会经过「模板 attribute → DOM → 回调」这条链，控制字符在这条链上
   *    的转义行为是暗礁（模型菜单就是这么闯的祸）。
   *    双下划线包起来，跟真实档位（`low` / `high` …）不可能撞。
   */
  const EFFORT_DEFAULT = "__default__";

  /**
   * 同 `modelValue` —— **不能给 `undefined`**（那样整块菜单不渲染）。
   *
   * 强度菜单里**有**「默认档」那一项，所以默认态指向它就是对的，
   * 不用空串（空串在强度这里没有对应项，会变成「一个勾都没有」）。
   */
  const effortValue = $derived(prefs.effort ?? EFFORT_DEFAULT);



  function onPickEffort(v: string) {
    // ⚠️ 显式判那一项，**不靠**「`EFFORT_VALUES` 找不到就 null」的副作用
    if (v === EFFORT_DEFAULT) {
      void chooseEffort(null);
      return;
    }
    // RadioGroup 给的是 `string`，而域里是 `ModelEffortValue` 联合 ——
    // 收窄靠 `EFFORT_VALUES`（**唯一真源**，不是新写一份 switch）。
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

  /**
   * 换模型。
   *
   * ⚠️ `provider` **必须一起传** —— 唯一标识是 `(provider, model)`。
   *    只传 model 会落到平台默认 provider 的同名模型上：**花错账户、能力可能不同，
   *    界面上完全看不出来**（#625 P1 / `ModelOption.provider` 的注释）。
   *
   * ⚠️ **保存成功不给任何提示**（煊 2026-11-17：那句「下一轮生效」没必要）。
   *    判据：选择器本身已经显示了新值 —— 那就是最直接的「生效了」的反馈；
   *    再闪一句只是噪音。（**失败**仍然必须说，见下面的 `mp-msg-bad`。）
   */
  async function chooseModel(model: string, provider: string) {
    if (!agent) return;
    await store.save(agent.id, withModel(prefs, model, provider));
  }

  async function chooseEffort(effort: ModelEffortValue | null) {
    if (!agent) return;
    // 镜面：只传 effort 会把模型清回平台默认
    await store.save(agent.id, withEffort(prefs, effort));
  }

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

  ⚠️ 用 `InputGroup.Button` **不传 variant**（默认 ghost）—— 跟官方示例一致：
     `<InputGroup.Button {...props} size="sm"> GPT-5 <ChevronDownIcon />`
     （裸 `<button>` 会撞 `check:tokens` 的裸元素闸门，而且跟同排按钮长相不一致。）

  ⚠️ 菜单用官方 `DropdownMenu`：它自带 `max-h` + 滚动 + portal
     （自己搓的那个没有，清单长的时候会突破天际 —— 2026-11-17 的教训）。

  ## ⚠️⚠️ 为什么两个触发按钮要显式写 `font-normal text-[var(--text-2)]`（2026-11-19）

  煊 反馈「浅色模式下字体和颜色太粗太深」。实测（627）是两个上游默认值叠在一起：

  | 来源 | 值 | 为什么输不掉 |
  |---|---|---|
  | `Button` 的 `base` | `text-sm font-medium`（**500**） | 写死的，`ghost` variant 只动 hover/底色 |
  | `ghost` variant | **不设** `color` | ⇒ 继承 `body { color: var(--text-1) }` |

  ⇒ 结果：**触发按钮的字色跟正文完全一样**（浅色 17.13:1，整套灰阶里最黑那档），
     字重又是 500 —— 在一个以 placeholder（2.24:1 / 400）为主的输入框里，
     它俩是**仅有的两处最黑最粗的文字**，所以「抢眼」。

  ⚠️ 同排的 `+` / `↑` 看不出这个问题，因为它们是 `size="icon-sm"` 纯图标，
     500 字重对 lucide 图标不生效。**只有文字按钮会把 shadcn 这个 base 的雷显出来。**

  ## 为什么是 400 + `--text-2`（B 方案），没动字号

  对比了 workbuddy 的选择器（煊给的参考图）：它的字**比我们还黑**（笔画核心纯黑 #000），
  不抢眼靠的是**字号退一档**（字号/placeholder = 0.72，我们是 1.00）。
  但改字号会把这两个胶囊的高度节奏跟 `+`/`↑` 弄错开，所以先只动字重和颜色。

  实测对比度（两种主题都远高于 WCAG AA 的 4.5:1）：

  | | 改前 | 改后 |
  |---|---|---|
  | 浅色 | 17.13:1 | **8.31:1** |
  | 深色 | 14.76:1 | **7.53:1** |
-->
<div class="mp" data-testid="model-picker">
  <DropdownMenu.Root
    onOpenChange={(open) => { if (!open) query = ""; }}
    onOpenChangeComplete={(open) => { if (open) searchInput?.focus(); }}
  >
    <DropdownMenu.Trigger>
      {#snippet child({ props })}
        <InputGroup.Button
          {...props}
          size="sm"
          class="max-w-56 min-w-0 font-normal text-[var(--text-2)]"
          aria-label={t().models.model}
          data-testid="model-trigger"
          disabled={!agent}
        >
          <span class="mp-name">{modelText}</span>
          <ChevronDown class="shrink-0 opacity-60" size={13} aria-hidden="true" />
        </InputGroup.Button>
      {/snippet}
    </DropdownMenu.Trigger>

    <!--
      ⚠️⚠️ `max-h-[17.5rem]`（280px ≈ **10 条模型**）是必须的（煊 2026-11-17）。

      官方的 `max-h-(--bits-dropdown-menu-content-available-height)` 是
      「**按可用空间**封顶」—— 窗口越高它越长。实测煊的窗口里菜单长到 1200px+，
      照样「突破天际」，因为它把整屏可用空间都用满了。

      ⇒ 我们要的是「**按内容条数**封顶」：最多 10 条，超过就内部滚。
         每项 28px（`py-1` + `text-sm`）⇒ 10 条 = 280px = `17.5rem`。
    -->
    <DropdownMenu.Content
      align="start"
      class="w-auto! min-w-72 max-w-[26rem] max-h-[17.5rem] flex flex-col overflow-y-hidden!"
    >
      <!-- 搜索框固定顶部：与列表是兄弟，不用 sticky（sticky 在滚动容器里会盖住并裁掉下一项，旧坑） -->
      <div class="shrink-0 p-1 pb-0">
        <InputGroup.Root>
          <InputGroup.Input
            bind:ref={searchInput}
            bind:value={query}
            type="search"
            placeholder={t().models.searchModel}
            aria-label={t().models.searchModel}
            onkeydown={searchKeydown}
          />
          <InputGroup.Addon align="inline-start">
            <Search />
          </InputGroup.Addon>
        </InputGroup.Root>
      </div>
      <!-- 列表独立滚动：搜索框固定、列表滚，两者不再叠在一起 -->
      <div class="min-h-0 flex-1 overflow-y-auto p-1" data-testid="model-list-scroll">
        <DropdownMenu.RadioGroup value={modelValue} onValueChange={onPickModel}>
        <!--
          ⚠️ **没有「跟随平台默认」这一项了**（煊 2026-11-17 拍板去掉）。

          ## 默认态怎么表达

          没单独配过 model 的 agent ⇒ 打勾在**平台默认那个模型**上
          （用 `ModelOption.isDefault` 定位，见 `defaultPickKey`）。

          ⚠️ 这**不是**「拿 `models[0]` 兜底」—— 那是编的；
             打勾的是一个**服务端真的标了默认**的模型，是事实。

          ⚠️ 而且安全：RadioGroup 的值没变就不会触发 `onValueChange`
             ⇒ 用户点那个已打勾的项**不会**写盘、不会把「跟随默认」变成「显式绑死」。

          ## 代价（说清楚，别让人以后猜）

          选了具体模型之后，**没法从界面回到「不指定」**
          （要回就手改 `legion.toml` 删掉 `model` 那行）。
        -->

        <!-- 配的模型**不在清单里**（自定义 provider / 清单没拉到）——
             它**就是当前值**，必须让用户看得见。**不许「纠正」它。** -->
        {#if pick.kind === "explicit" && showOffCatalog}
          <DropdownMenu.Separator />
          <DropdownMenu.Group>
            <DropdownMenu.Label>{t().models.offCatalog}</DropdownMenu.Label>
            <DropdownMenu.RadioItem
              value={pick.provider ? pickKey(pick.provider, pick.model) : pick.model}
              closeOnSelect
            >
              {pick.display}
            </DropdownMenu.RadioItem>
          </DropdownMenu.Group>
        {/if}

        <!-- ② 服务端清单 —— 按 provider 分组 -->
        {#each modelGroups as group, gi (group.title ?? `g${gi}`)}
          {#if gi > 0 || showOffCatalog}
            <DropdownMenu.Separator />
          {/if}
          <DropdownMenu.Group>
            {#if group.title}
              <DropdownMenu.Label>{group.title}</DropdownMenu.Label>
            {/if}
            {#each group.models as m (`${m.provider}:${m.model}`)}
              <!--
                ⚠️ value 用 `(provider, model)` 的组合（`pickKey`），**不是**裸 `model`。

                同名模型在 dgc 和 byok 都可能出现 —— 用裸 model 的话
                两条会**同时打勾**，而且选中哪条传回去都一样（走错上游、花错账户）。
              -->
              <DropdownMenu.RadioItem
                value={pickKey(m.provider, m.model)}
                closeOnSelect
              >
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
        {#if query.trim() && !showOffCatalog && !modelGroups.length && groups.length && !store.loading}
          <div class="mp-note" role="status">{t().models.noMatch}</div>
        {/if}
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
      </div>
    </DropdownMenu.Content>
  </DropdownMenu.Root>

  <DropdownMenu.Root>
    <DropdownMenu.Trigger>
      {#snippet child({ props })}
        <InputGroup.Button
          {...props}
          size="sm"
          class="font-normal text-[var(--text-2)]"
          aria-label={`${t().models.effort} ${effortText}`}
          title={`${t().models.effort} ${effortText}`}
          data-testid="effort-trigger"
          data-effort-level={effortLevel(prefs.effort) ?? "default"}
          disabled={!agent}
        >
          <!--
            ⚠️ 这里**只有图标**，没有文字（煊 2026-11-20 拍板）。

            能省的说法就一句：4 个汉字的前缀 + 档名跟左边模型名等重等宽，
            一排两个文字控件，用户不知道哪个是哪个。

            ⚠️ **也不再跟一个 ⌄ 了**：左边模型选择器末尾已经有一个 ⌄，
               仪表后面再跟一个就是「图标夹在两个箭头中间」，
               实测截图（/tmp/t3-effort-probe.png 第 ① 行）看着像三个箭头。
               现在的形态是 `[模型名 ⌄] [仪表]`，一排只剩一个箭头。

            ⚠️ 别把 `effortText` 也删干净 —— 它是 `aria-label` / `title` 的原料，
               也是读屏器唯一能拿到档位的地方。删了这枚图标对看不见的人来说就是哑的。
          -->

          <span class="mp-gauge" data-tone={effortTone(prefs.effort)} data-testid="effort-gauge">
            <!-- {@html} 的是**本仓库的静态常量**（./effort-gauge.ts），不是外部输入 -->
            {@html effortGauge}
          </span>
        </InputGroup.Button>
      {/snippet}
    </DropdownMenu.Trigger>

    <!-- 强度只有 6 项（默认档 + 5 档），不用封顶 -->
    <DropdownMenu.Content align="start" class="w-auto! min-w-48 max-w-72">
      <DropdownMenu.Group>
        <DropdownMenu.Label>{t().models.effort}</DropdownMenu.Label>
        <DropdownMenu.RadioGroup value={effortValue} onValueChange={onPickEffort}>
          <!--
            ⚠️ 这一项的 value 用 `EFFORT_DEFAULT` 这个**明确常量**，不写字面量哨兵。

            第一版写的是 `\u0000default`（模板里是字面量、不是 NUL）——
            它碰巧能工作（`onPickEffort` 里 `EFFORT_VALUES.find` 找不到就回 `null`），
            但那是**靠巧合**：一旦哪天有个档位叫那个名字就静默错。
            模型菜单那边同样的写法就真的闯祸了（见 `modelValue` 的注释）。
          -->
          <DropdownMenu.RadioItem value={EFFORT_DEFAULT} closeOnSelect>
            <!--
              ⚠️ 菜单项里也带一枚仪表 —— 这不是装饰。

              按钮上只剩图标之后，「弧长/指针角度 = 第几档」这套对应关系
              在**别处学不到**：用户只能靠记忆或 hover。菜单是唯一能顺手学会它的地方，
              把六个状态摆成一列，对比着看一眼就懂。
            -->
            <span class="mp-gauge" data-tone="unset" aria-hidden="true">
              {@html effortGaugeSvg(null)}
            </span>
            {t().models.effortDefault}
          </DropdownMenu.RadioItem>
          {#each EFFORT_VALUES as e (e)}
            <DropdownMenu.RadioItem value={e} closeOnSelect>
              <span class="mp-gauge" data-tone={effortTone(e)} aria-hidden="true">
                {@html effortGaugeSvg(effortLevel(e))}
              </span>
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
    ⚠️⚠️ 触发按钮的样式**必须走 Tailwind 工具类**（直接写在 `class=` 上），
       不能写在本文件的 `<style>` 里。

    ## 为什么（2026-11-17 实测，这是我第二次栽在同一件事上）

    按钮元素是 `InputGroup.Button` **内部**创建的，Svelte 的作用域类名
    只会加在**本组件模板自己创建的元素**上 —— 所以 `.mp-btn { max-width: 14rem }`
    编译成 `.mp-btn.s-xxxx`，而那个 DOM 上只有 `mp-btn`、没有 `s-xxxx`
    ⇒ **永不匹配**。

    实测证据：模型按钮 `maxWidth` 算出来是 `none`（不是我写的 14rem）。

    ⚠️ 而 `max-width` 在这里是**必须的**：模型名可能很长
       （`opencode-go/qwen3.8-flash`），不给的话它会把发送按钮挤出输入框。

    ⇒ `max-w-56 min-w-0` 走 `class=` 传进去，经 `cn`/twMerge 合并 —— 能生效。
       `min-w-0` 是 `text-overflow: ellipsis` 生效的前提（flex 子项默认 `min-width: auto`）。

    ⚠️ 圆角/字号**不要覆盖**：官方 `InputGroup.Button` 的 `size="sm"` 自带那套
       （模型/强度是默认圆角，只有附件/发送那两个 icon 按钮才是 `rounded-full`）。
       我第一版写了 `border-radius: 9999px`，既没生效、方向也错了。
  */

  /*
    思考强度触发器里的仪表。

    ⚠️ 那个 `思考强度` 文字前缀（`.mp-kicker`）2026-11-20 删了 —— 换成这枚图标。
       于是 2026-11-19 那套「前缀 text-3 / 取值 text-2、差一档」的层级讨论也跟着失效了
       （现在没有文字参与层级了）。这条注释留着是给后来人一个交代：
       **别看到「没有前缀」就以为是漏了。**

    ⚠️ 图标必须 `flex: 0 0 auto` 且 `display: flex` —— `{@html}` 进来的 `<svg>`
       在 flex 行里默认会被压缩（`.mp-name` 那套 `overflow: hidden` 会顺手压它）。
  */
  .mp-gauge {
    display: flex;
    flex: 0 0 auto;
    align-items: center;
  }

  /*
    ⭐ 档位色调（煊 2026-11-20：「不同档位颜色不同会更好，最高档位就红色」）。

    这是一座**单调递增的桥**：极淡灰 → 灰 → 深灰 → 暖橙 → 红。
    颜色只是**加强**，不是唯一编码 —— 指针角度已经说了一遍，所以
    色弱用户 / 深色主题 / 单色屏都还读得出这是第几档（反之则不成立，
    只靠颜色区分状态在无障碍上是错的）。

    ## ⚠️ 为什么选择器只写一级

    `.mp-gauge[data-tone="hot"]`，**不用** `.mp-btn[data-level="4"] .mp-gauge`。
    后者要拿**父元素**做锚点 —— 而那个父元素是 `InputGroup.Button` 在组件内部
    创建的 DOM，拿不到本文件的作用域类（`s-xxxx`）⇒ **永不匹配**。
    这就是「样式作用域是谁创建元素、不是谁传了 class」那个坑的又一次现身。
    `data-tone` 写在**我自己模板里创建的 span** 上，单级选择器，稳。

    ## ⚠️ 浅色下 `faint` 只有 3.25:1

    刚过 WCAG 对非文本图标的 3:1 线。极简档本来就是「让模型尽可能少想」，
    淡下去贴切；但**深色主题下这个灰（#6b6b75 on #14141a）只有 3.48:1**，
    如果真机上看着快没了，就把 `faint` 也提到 `--text-3`。

    ## ⚠️ 2026-11-20 第一版在这里翻过车

    第一版我给的映射是：unset → text-3、faint → text-4、**soft → text-3**、base → text-2。
    ⇒ 「默认档」和「低」两档**渲染出来完全同色**（深色下都是 #8f8f99）。

    而当时的测试断言是「六个 tone 名字互不相同」—— **过了**。
    因为测的是**代理指标**（tone 字符串），不是**真结果**（屏幕上的颜色）。
    这就是「以为的和做的不一样」。

    ⇒ 现在的映射是一个**严格递增的灰阶阶梯**，六档各不相同：

    ## ⚠️ 为什么「不设」比「极简」还淡

    第二版把 unset 放在 text-3、faint 放在 text-4，结果菜单里从上往下看是
    「中灰 → 淡 → 深 → 最深」—— **第一项比第二项还深**，眼睛读着打结。

    改成 unset = text-4（最淡）：菜单从上往下是一条**单调加深**的阶梯，
    而不设本来就是「没读数」—— 最淡 + 虚线，两重信号都在说「这里没有值」。

    | tone | 变量 | 浅色 | 深色 |
    |---|---|---|---|
    | unset | `--text-4` | #8a8a94 | #6b6b75 |
    | faint | `--text-3` | #6b6b75 | #8f8f99 |
    | soft  | `--text-2` | #4a4a55 | #a5a5b1 |
    | base  | `--text-1` | #16161c | #e6e6ec |
    | warm  | `--effort-warm` | #a05c00 | #f0a93c |
    | hot   | `--effort-hot` | #b3261e | #f2685c |

    并且 `effort-gauge.test.ts` 里加了一条**真的去对比变量名**的断言。
  */
  .mp-gauge[data-tone="unset"] {
    color: var(--text-4);
  }
  .mp-gauge[data-tone="faint"] {
    color: var(--text-3);
  }
  .mp-gauge[data-tone="soft"] {
    color: var(--text-2);
  }
  .mp-gauge[data-tone="base"] {
    color: var(--text-1);
  }
  .mp-gauge[data-tone="warm"] {
    color: var(--effort-warm);
  }
  .mp-gauge[data-tone="hot"] {
    color: var(--effort-hot);
  }

  .mp-name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /*
    菜单项右侧的次要信息（上下文大小 / 「不能看图」）。

    ## ⚠️ 为什么用 `margin-left: auto` 而不是 grid

    第一版想用 grid 两列，但那条规则要写成
    `.mp-content :global([data-slot="dropdown-menu-radio-item"])` ——
    而 `.mp-content` 后来改成了 Tailwind 类（宽度那个坑），于是它变成**死规则**
    （Svelte 报 unused selector）。

    `margin-left: auto` 在 flex 容器里就能把 hint 推到右边 —— 够了，不用 grid。

    ⚠️ 官方的勾是绝对定位在 `right-2`（占 `pr-8`），所以 hint 会停在勾的左边，
       不会压上去。实测截图确认过。
  */
  .mp-hint {
    margin-left: auto;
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
