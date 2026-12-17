<script lang="ts">
  /**
   * **发现** —— 「有什么可装的」。
   *
   * 点卡片 = 下钻进产品页（`openDetail`），不再是直接弹安装框。
   *
   * ## 数据来源
   *
   * `FakeHubSource`（{P1 已完工）。换官方 registry 时**这个文件一行不用改** ——
   * 因为 `HubSource` 接口保证了「fetch() 交出来的永远是归一化后的 HubEntry[]」。
   *
   * ## ⚠️ Hub 的数据是不可信的
   *
   * server 自报的名字 / 描述 / 图标都是**宣传材料**。这里只用来「让人挑」，
   * 永远不进 agent 的 context。界面上也标了「装完才知道要花多少」。
   */
  import { untrack } from "svelte";
  import { mcpStore } from "../store.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { nextTierOfWindow, tierOfWindow, type Tier } from "$lib/layout/columns";
  import {
    ALL_INSTALLS,
    DEFAULT_SOURCE,
    countByInstall,
    countBySource,
    filterByInstall,
    filterBySource,
    installKind,
    installKinds,
  } from "../model";
  import type { HubEntry } from "../hub/types";
  import type { InstallKind } from "../model";
  import { Button } from "$lib/components/ui/button/index.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import * as ToggleGroup from "$lib/components/ui/toggle-group/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import SearchIcon from "@lucide/svelte/icons/search";

  /**
   * 筛选 + 搜索的复合结果 —— 纯函数链，组件不自己算。
   *
   * ⚠️ 顺序有含义：**先搜后筛**（先缩小语义范围，再按形态切）。
   * 反过来会得到一样的结果，但计数会错 —— `counts` 看的是原始集合。
   */
  let visible = $derived(
    filterByInstall(
      filterBySource(mcpStore.hubEntries, mcpStore.sourceFilter),
      mcpStore.installFilter,
    ),
  );

  /**
   * ⭐ **列表是不是「当前搜索词」的结果**。
   *
   * 输入框比数据先变（防抖 + 一次 3~4 秒的请求）。在这中间：
   * - 不能点「显示更多」—— 会把新词的第 2 页追加到旧词的结果后面
   * - 空列表也不能说「没搜到」—— 那是「还没搜」
   */
  let stale = $derived(mcpStore.search.trim() !== mcpStore.loadedQuery);

  /** 空态文案：**搜过没结果** 和 **根本没搜过** 是两件事 */
  let emptyText = $derived.by(() => {
    const q = mcpStore.loadedQuery;
    if (q !== "") {
      return mcpStore.serverSearch
        ? t().mcp.searchNoMatchServer(q)
        : t().mcp.searchNoMatchLocal(q, mcpStore.hubScanned);
    }
    return sourceLabel(mcpStore.sourceFilter) + " · 0";
  });

  /*
   * ⭐ 左侧「来源」栏列的是**启用的订阅源**（`mcpStore.sourceOptions`），不是从
   * hub 条目反推 —— 某个源拉失败时它一条条目都没有，从条目反推会让它整行消失。
   * 内置源（dgc 自营 registry）显示成「默认」，用户自加的源显示自己的名字。
   */
  let srcRegs = $derived(mcpStore.sourceOptions);
  let counts = $derived(countBySource(mcpStore.hubEntries));
  let kinds = $derived(installKinds(mcpStore.hubEntries));
  let kindCounts = $derived(countByInstall(mcpStore.hubEntries));

  /**
   * ⭐ **窄屏响应式（2026-12-17）**：窗口落到 `small` 档（< 641，走
   * `lib/layout/columns.ts` 同一套阈值）时，左侧来源竖栏改为顶部一条
   * 横向来源带——不另写 @media 断点，跟外壳用同一套 window 档位。
   *
   * 为什么必须收：168px 竖栏 + 288px 最小卡 + 主区 padding = ~488，
   * 窗口 480 时主区只剩 ~240，卡片会横向溢出。
   */
  let winW = $state(0);
  let tier = $state<Tier | null>(null);

  $effect(() => {
    const update = () => (winW = window.innerWidth);
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  });

  $effect(() => {
    const w = winW;
    if (w <= 0) return;
    const prev = untrack(() => tier);
    const next = nextTierOfWindow(prev, w);
    if (next !== prev) tier = next;
  });

  const activeTier = $derived<Tier>(tier ?? (winW > 0 ? tierOfWindow(winW) : "large"));
  const stackSide = $derived(activeTier === "small");

  /**
   * ⭐ 按安装方式分组（app store 改造 / 隔断）。
   *
   * 待办页按「进行中 / 待办 / 已完成」分组，每组一条淡线 + 浅灰小标题。
   * 发现页对应的维度就是安装方式（remote / npm / pypi）—— registry 里唯一
   * 可信、且每个 server 都有的字段。组顺序跟 srcbar 的 `kinds` 一致，
   * 搜索后某种方式一条不剩时整组消失（不显示空的「npm 0」）。
   */
  let grouped = $derived.by(() => {
    const map = new Map<InstallKind, HubEntry[]>();
    for (const e of visible) {
      const k = installKind(e);
      const arr = map.get(k) ?? [];
      arr.push(e);
      map.set(k, arr);
    }
    return kinds
      .filter((k) => map.has(k))
      .map((k) => ({ kind: k, label: installKindLabel(k), entries: map.get(k)! }));
  });

  /**
   * 安装形态的显示名。
   *
   * ⚠️ `remote` / `npm` / `pypi` / `oci` 是**机器值**，`package` 是「未知
   * registryType」的兜底 —— 直接上屏会出现一个叫 `package` 的分类，没人看得懂。
   * 后三个（npm / pypi / oci）本身是专有名词，不翻。
   */
  function installKindLabel(k: InstallKind): string {
    switch (k) {
      case "remote":
        return t().mcp.installRemote;
      case "package":
        return t().mcp.installOtherPackage;
      default:
        return k;
    }
  }

  /** 安装方式短标签 —— ⚠️ 机器值 → 文案映射放这里，不塞进 model.ts（纯函数里不写中文） */
  /**
   * 来源 id → 显示名。
   *
   * ⚠️ 不能直接显示 id：`builtin` 是**机器标识**，用户看不懂 ⇒ 显示「默认」。
   * 自定义源取 `mcpStore.registries` 里的 `name`（用户自己填的）；
   * 删掉了的源在列表里找不到 ⇒ 原样显示 id（不编一个）。
   */
  function sourceLabel(id: string): string {
    if (id === DEFAULT_SOURCE) return t().mcp.sourceDefault;
    const reg = mcpStore.registries.find((r) => r.id === id);
    return reg?.name ?? id;
  }

  /**
   * 这条要不要凭据才能装。
   *
   * 判据：**有必填项，或者任何 secret** ⇒ 要。
   * ⚠️ 只看 `required` 会漏掉「可选的 secret」—— 那种虽然不装不了，
   * 但**不填就用不了**，用户该在点进去之前知道。
   */
  function needsCredential(e: HubEntry): boolean {
    return e.env.some((v) => v.required || v.secret);
  }

  function kindLabel(e: HubEntry): string {
    const k = installKind(e);
    if (k === "remote") return "remote";
    return k;
  }

  /** 图标色 —— 从名字算，保证同一个 server 每次同一个颜色 */
  function iconHue(entry: HubEntry): number {
    let h = 0;
    for (const c of entry.name) h = (h * 31 + c.charCodeAt(0)) % 360;
    return h;
  }

  function initial(entry: HubEntry): string {
    return (entry.title ?? entry.name).slice(0, 1).toUpperCase();
  }

  /**
   * id 那一行的悬停提示：**完整 id + 版本**。
   *
   * ⚠️ 版本从卡片上撤掉了（#473 卡片密度，2026-11-21 实测）：
   * 放在右上角时它跟徽章一起吃掉 **115px**，把标题可用宽度从 185 压到 134，
   * 标题开始截断；放到 id 那行又会把 id 挤到换行。而它对「选哪一张」没有
   * 增量信息 —— 100/100 张卡都有版本，装的时候也是装 latest。
   *
   * 撤掉不等于丢掉：挪到悬停提示里，要用的人拿得到，不占一像素。
   */
  function idTip(e: HubEntry): string {
    return e.version !== "unknown" ? e.name + "  ·  v" + e.version : e.name;
  }

  /**
   * 图标加载失败 ⇒ **自己隐掉，露出底下的色块**。
   *
   * ⚠️ 不用 `$state` 记失败集合：那会给每张卡片一份额外状态，
   * 而这里要的只是「这张图没来，就用兜底」。`<img>` 叠在色块上面，
   * 隐掉就自然降级 —— 单层，没有第二个真源。
   *
   * ⚠️ 用 `style.display` 而不是 `remove()`：`remove()` 真删 DOM 节点，
   * keyed each 重渲染时会被 Svelte 重建，一来一回就是「一会儿有一会儿没」。
   */
  function hideBrokenIcon(ev: Event & { currentTarget: Element }) {
    // `currentTarget` 在 Svelte 的事件类型里是 `Element`（不是 `HTMLImageElement`）
    // —— 绑在 `<img>` 上，所以转成 `HTMLElement` 拿 `style` 就够。
    (ev.currentTarget as HTMLElement).style.display = "none";
  }
</script>

<div class="hub" class:stacked={stackSide}>
  <!--
    ⭐ **左侧源侧栏** —— 按 registry 数据源筛选（app store 改造）。

    以前这里按「安装方式」（#473，2026-11-21），现在对调：源上左栏，
    安装方式降到右主区那条 pill 筛选条。两个轴都保留，只是换了位置。

    当前数据源来自**订阅源列表**（`~/.legion/registries.toml`）—— 内置的
    dgc 自营 registry（显示成「默认」）+ 用户自加的源（显示用户自己起的名字）。
    列表从启用的订阅源来，不从 hub 条目反推（煊 2026-12-16：只有内置源时
    侧栏整块不见了 —— 条目都在内置源里，反推/过滤就一条也没剩）。
    不假造分类（registry 没有可信的分类字段：实测 800 条里带 publisher
    categories 的只有 3 条，keywords 同样 3 条，tag/label/topic 全 0）。

    ⚠️ 没有「全部」这一项：筛选永远落在一个具体源上，默认选「默认」（内置源）。

    结构性固定：滚动容器是主区的 `.scroll`，侧栏在它外面，天然不滚。
  -->
  {#if srcRegs.length > 0}
  <aside class="side">
    <div class="side-h">{t().mcp.sourceLabel}</div>
    <!--
      ⭐ 侧栏项走 `Button` 基元（#473 CI 教训）：裸 `<button>` 会被
      `check:tokens` 的裸元素闸门拦下。组件不能用 `class:on` 指令，
      要写成 `class="... {cond ? 'on' : ''}"`。
    -->
    {#each srcRegs as r (r.id)}
      <Button
        variant="ghost"
        class="side-item {mcpStore.sourceFilter === r.id ? 'on' : ''}"
        onclick={() => mcpStore.setSourceFilter(r.id)}
      >
        <span class="k">{sourceLabel(r.id)}</span>
        <i>{counts[r.id] ?? 0}</i>
      </Button>
    {/each}
  </aside>
  {/if}

  <div class="main">
    <!--
      ⭐ 固定工具栏（煊 2026-12-12）：搜索框 + 安装方式筛选。
      结构性固定：滚动容器是下面的 `.scroll`，工具栏在它外面，天然不滚。
      底部一条 `--border-soft` 分隔线 + `--shadow-seg` 投影，让滚动边界清楚。
    -->
    <div class="toolbar">
    <div class="search-row">
      <!--
        搜索框用 shadcn InputGroup（官方搜索框就是 Input + Addon 图标），
        替代原来那条裸 <input class="search">。「自定义连接器」按钮已挪到顶栏。
      -->
      <InputGroup.Root class="search-group">
        <InputGroup.Addon align="inline-start">
          <SearchIcon class="text-muted-foreground" />
        </InputGroup.Addon>
        <InputGroup.Input
          type="text"
          placeholder={t().mcp.searchPlaceholder}
          value={mcpStore.search}
          oninput={(e) => mcpStore.setSearch(e.currentTarget.value)}
        />
      </InputGroup.Root>
    </div>

    <!-- 按安装方式筛选：ToggleGroup，跟顶栏视图切换同一材质 -->
    <div class="srcbar">
      <span class="sl">{t().mcp.installKindLabel}</span>
      <ToggleGroup.Root
        type="single"
        value={mcpStore.installFilter}
        onValueChange={(v) => v && mcpStore.setInstallFilter(v)}
        spacing={2}
        variant="outline"
        size="sm"
        class="src-toggle"
      >
        <ToggleGroup.Item value={ALL_INSTALLS}>
          {t().mcp.installAll} <i>{mcpStore.hubEntries.length}</i>
        </ToggleGroup.Item>
        {#each kinds as k (k)}
          <ToggleGroup.Item value={k}>
            {installKindLabel(k)} <i>{kindCounts[k] ?? 0}</i>
          </ToggleGroup.Item>
        {/each}
      </ToggleGroup.Root>
    </div>
    </div>

    <!--
      ⭐ 卡片滚动区（煊 2026-12-12：「让 mcp grid 整个容器 overflow scroll，撑满就完事」）。
      工具栏 + 侧栏在它外面，结构性不滚 —— 不用 sticky。
    -->
    <div class="scroll">
    {#if mcpStore.hubError}
      <!-- ⚠️ 失败不假装成空列表 -->
      <div class="err">{mcpStore.hubError}</div>
    {/if}

    {#if mcpStore.hubLoading && mcpStore.hubEntries.length === 0}
      <p class="hint">{mcpStore.search.trim() !== "" ? t().mcp.searching : "…"}</p>
    {:else if visible.length === 0}
      <!--
        ⚠️ 空 ≠ 错误，也 ≠ 「没有」：
        搜过没搜到、还没搜、筛得太窄，是三种不同的事实，不能都说成「N · 0」。
      -->
      <div class="empty">
        <p>{stale ? t().mcp.searching : emptyText}</p>
      </div>
    {:else}
      {#each grouped as g (g.kind)}
        <!-- 隔断：跟待办「进行中 / 待办 / 已完成」同款——淡分隔线 + 浅灰小标题 + 计数 -->
        <section class="group">
          <!-- 只有一个分组时标题 + 分隔线不传递任何信息（当前就只有「远程」一种）—— 收起 -->
          {#if grouped.length > 1}
            <div class="group-h">
              <Separator class="group-line" />
              <span class="group-t">{g.label} <i>{g.entries.length}</i></span>
            </div>
          {/if}
          <div class="grid">
        {#each g.entries as e (e.name)}
          <button class="card" onclick={() => mcpStore.openDetail(e)}>
            <div class="top">
              <!--
                ⭐ 色块 + 首字母是**兜底**，真 logo 盖在上面（#473，2026-11-21）。

                盖而不是「有就换掉」—— 图挂了只需要隐掉 `<img>`，
                色块一直在下面，不会出现一瞬间的空框。
              -->
              <span class="ico" style="background:hsl({iconHue(e)} 32% 32%)">
                <span class="ini">{initial(e)}</span>
                {#if e.icon}
                  <img
                    class="logo"
                    src={e.icon}
                    alt=""
                    loading="lazy"
                    referrerpolicy="no-referrer"
                    onerror={hideBrokenIcon}
                  />
                {/if}
              </span>
              <span class="nm-wrap">
                <span class="nm">{e.title ?? e.name}</span>
                <!--
                  ⭐ id 上移到标题下面（#473 卡片密度，2026-11-21）。

                  原来它单独占卡片底部一行（14px + 8px 间距 = 22px）。移到
                  这里之后，`nm`(17) + `sub`(14) = 31 < 图标高度 40 ⇒ **白送**。
                  实测卡片 134px → 110px（-18%），一屏多出约 3 张。

                  ⚠️ **作者名不渲染了**：它是从 id 派生的（`namespaceAuthor(e.name)`），
                  实测 100/100 张卡的作者都出现在 id 里 —— 同一个字符串显示两遍。
                  id 一显示，作者那行没有任何增量信息。
                -->
                <span class="sub">
                    <!--
                      ⚠️ **标题和 id 一模一样时不重复显示 id**（实测 10/100）。

                      ⚠️⚠️ 比较的是**上屏的那个标题** `e.title ?? e.name`，
                      不是 `e.title`。registry 很多条目的 `title` 是缺省值，
                      这时标题位置显示的就是 `name` —— 拿原始字段比会判成「不重复」，
                      屏幕上却是同一串字出现两遍。第一次就是在这里写错的。
                    -->
                    {#if (e.title ?? e.name) !== e.name}
                      <span class="id" title={idTip(e)}>{e.name}</span>
                    {/if}
                    <!-- ⭐ 需凭据 —— 有必填 env/header，或任何 secret ⇒ 一个锁 -->
                    {#if needsCredential(e)}
                      <span class="lock" title={t().mcp.needsCredential}>
                        <svg viewBox="0 0 24 24" aria-hidden="true">
                          <path d="M6 10V8a6 6 0 0 1 12 0v2" />
                          <rect x="4" y="10" width="16" height="10" rx="2" />
                        </svg>
                      </span>
                    {/if}
                </span>
              </span>
              <span class="kind-badge">{kindLabel(e)}</span>
            </div>
            <span class="desc">{e.description}</span>
          </button>
        {/each}
          </div>
        </section>
      {/each}
    {/if}


    {#if mcpStore.nextCursor && !stale}
      <!-- ⭐ 「显示更多」增量拉（照 magpie）—— 全量 1200+ 条，一次拉完要 30 秒以上 -->
      <div class="more">
        <Button
          variant="outline"
          size="sm"
          onclick={() => mcpStore.loadMore()}
          disabled={mcpStore.loadingMore}
        >
          {#if mcpStore.loadingMore}
            {t().mcp.loadingMore}
          {:else}
            {t().mcp.loadMore}
          {/if}
        </Button>
        <span class="more-hint">{t().mcp.loadedCount(mcpStore.hubEntries.length)}</span>
      </div>
    {/if}
    </div>
  </div>
</div>

<style>
  /**
   * 两栏：左来源侧栏 + 右主区，整体撑满 cbody 高度。
   *
   * ⭐ 滚动边界下移到 `.scroll`（煊 2026-12-12）：整页不滚，只有卡片滚。
   * 所以侧栏和工具栏都不再需要 sticky —— 它们天然固定。
   * `height: 100%` 相对 cbody 的 content box（hub 视图下 cbody 的 padding 归零，
   * 见 McpPanel 的 `.cbody.hub-mode` —— 左右栏各自管自己的内边距）。
   */
  .hub {
    display: flex;
    align-items: stretch;
    height: 100%;
  }

  /**
   * ⭐ 左栏 = 一条**真正的列**（2026-12-17，煊：「左右栏没有明显层次边界」）。
   *
   * 跟待办 `.tree` 同款：`border-right` 整高贯穿 + 自己带 padding / 底色。
   * 以前只有 `gap: 16px` 一条白缝 —— 左右都是白底，没有线、没有底色、
   * 顶部也不在同一基线上，看起来就是贴在搜索框旁边的一个标签。
   * 外层 cbody 的 padding 在 hub 视图下归零，这栏才能从 chead 线一直贯到底。
   */
  .side {
    flex: none;
    width: 168px;
    display: flex;
    flex-direction: column;
    gap: var(--sp-hair);
    border-right: 1px solid var(--border-soft);
    background: var(--pane);
    padding: var(--sp-3) var(--sp-2);
  }

  .side-h {
    font-size: var(--fs-label);
    color: var(--text-4);
    padding: 0 var(--sp-2) var(--sp-1);
  }

  /* ── 窄屏（small 档）：左栏收成顶部一条来源带 ── */
  .hub.stacked {
    flex-direction: column;
  }

  .hub.stacked .side {
    width: auto;
    flex: none;
    flex-direction: row;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--sp-1);
    border-right: 0;
    border-bottom: 1px solid var(--border-soft);
    padding: var(--sp-2) var(--sp-4);
  }

  .hub.stacked .side-h {
    padding: 0 var(--sp-1) 0 0;
  }

  .hub.stacked .side :global(.side-item) {
    width: auto;
    padding: var(--sp-1) var(--sp-2);
  }

  /**
   * ⚠️ 这里**必须**用 `.side :global(.side-item)` —— 不能直接写 `.side-item`。
   *
   * 类名是通过 `class="side-item ..."` 传给 `Button` 组件的，Svelte 编译器
   * 在 HubView 的模板里看不到这个类落在哪个元素上，于是：
   *   1. 报 `Unused CSS selector .side-item`
   *   2. **scoped hash 不挂到 Button 渲染出的元素上** ⇒ 样式整段不生效
   *
   * 实测过（2026-11-21）：不加 :global 时侧栏项的 `margin-left:auto` 没生效，
   * 计数数字贴着文字、不靠右 —— 而且它**不报错**，只能在截图上肉眼发现。
   *
   * `.side` 是本组件的元素，留着它当作用域，样式不会漏到别处。
   * 另外 `:global()` **只能出现在序号的开头或结尾**，不能夹在中间 ——
   * 所以后代选择器要整段塞进 `:global(.side-item .k)`。
   */
  .side :global(.side-item) {
    display: flex;
    align-items: center;
    justify-content: flex-start;
    gap: var(--sp-2);
    width: 100%;
    height: auto;
    padding: var(--sp-2);
    border: 0;
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--text-2);
    font: inherit;
    font-size: var(--fs-meta);
    font-weight: 400;
    text-align: left;
    cursor: pointer;
    transition: 0.14s;
  }

  .side :global(.side-item:hover) {
    background: var(--accent);
    color: var(--text-1);
  }

  .side :global(.side-item.on) {
    background: var(--sunken);
    color: var(--text-1);
    font-weight: 600;
  }

  .side :global(.side-item .k) {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .side :global(.side-item i) {
    margin-left: auto;
    flex: none;
    font-style: normal;
    font-size: var(--fs-label);
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
  }

  /**
   * 主区 —— 纵向两段：工具栏（固定）+ 卡片滚动区。
   * `min-width: 0` 不写会撑破两栏；`min-height: 0` 不写，`.scroll` 的 flex:1
   * 无法收缩，整页就会随内容撑高而不是内部滚。
   */
  .main {
    flex: 1;
    min-width: 0;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  /**
   * ⭐ 工具栏（搜索 + 安装方式筛选）—— 在滚动区外面，结构性不滚。
   * 不用 sticky：滚动边界已经下移到 `.scroll`，这一块根本不参与滚动。
   *
   * 底部一条分隔线 + 轻投影，让滚动边界清楚（煊 2026-12-12）。
   * - `border-bottom: var(--border-soft)`：跟卡片、Separator 同一套分隔材质。
   * - `box-shadow: var(--shadow-seg)`：项目现成的 `0 1px 3px` 边界投影；
   *   ⚠️ 不能直接把 light-dark() 套在整个 box-shadow 上（app.css:222 的坑）。
   * - `position: relative; z-index: 1`：**不是 sticky**，不产生滚动位移，只在层叠顺序上
   *   把工具栏抬到 `.scroll` 之上 —— 否则滚上来的卡片（后绘制）会把底边投影盖掉，
   *   阴影就只在没滚动时可见，等于白加。
   */
  .toolbar {
    flex: none;
    position: relative;
    z-index: 1;
    border-bottom: 1px solid var(--border-soft);
    /* 主区自己的内边距：顶 12 跟左栏顶对齐，左右 16，底 8 呼吸位 */
    padding: var(--sp-3) var(--sp-4) var(--sp-2);
    box-shadow: var(--shadow-seg);
  }

  /**
   * ⭐ 卡片滚动区（煊 2026-12-12）：`flex: 1` 吃掉工具栏之外的全部高度，
   * `min-height: 0` 允许它比内容矮（否则 flex 不收缩、撑满内容高度），
   * `overflow-y: auto` 让卡片在里面滚 —— 工具栏和侧栏保持不动。
   */
  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    /* 内边距从 cbody 挪到这里：工具栏自己带 padding，滚动区内容也留一份 */
    padding: var(--sp-3) var(--sp-4) var(--sp-4);
  }

  .search-row {
    flex: none;
    margin-bottom: var(--sp-3);
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  /**
   * 搜索框（InputGroup.Root）吃满整行 —— 原来的「添加」按钮已挪到顶栏，
   * 这里只剩搜索框一个，跟待办的搜索行一样干净。
   */
  .search-group {
    width: 100%;
  }

  /* ── 安装方式筛选（ToggleGroup）── */
  .srcbar {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    flex-wrap: wrap;
    /* 到分隔线的呼吸位由 .toolbar 的 padding-bottom 统一承担 —— 这里不再叠一份 */
  }

  .sl {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  /** ToggleGroup.Item 里的计数 —— scoped 样式跨组件插槽需 :global */
  .srcbar :global(.src-toggle i) {
    font-style: normal;
    font-size: var(--fs-label);
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
  }

  /* ── 分组隔断（跟待办「进行中 / 待办 / 已完成」同款）── */
  .group + .group {
    /* spacing-exempt: 20px 是分组之间的视觉留白，不是间距刻度 */
    margin-top: 20px;
  }

  .group-h {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    /* spacing-exempt: 8px 是「头—线」之间的呼吸位 */
    margin-bottom: 8px;
  }

  /** 分隔线吃掉标题右侧的剩余宽度 */
  .group-h :global(.group-line) {
    flex: 1;
  }

  .group-t {
    order: -1;
    flex: none;
    font-size: var(--fs-meta);
    color: var(--text-4);
    white-space: nowrap;
  }

  .group-t i {
    font-style: normal;
    font-variant-numeric: tabular-nums;
    opacity: 0.7;
  }

  /* ── 卡片网格 ── */
  .grid {
    display: grid;
    /*
     * ⭐ 固定尺寸 item（2026-12-12 煊：「size 固定，名字描述太长就省略，别撑高撑大」）。
     * 旧版 `minmax(300px, 1fr)` 会把卡随面板宽度拉成 1000px 巨卡 —— 名字一行放得下，
     * .nm/.desc 的 line-clamp 永远不触发，看起来就是「没省略、大小不一」。
     * 固定列宽后 clamp 才真正生效；左侧对齐、右侧留白，与 app store 网格一致。
     * `auto-fill` + 固定 px：面板宽就多列，窄就单列，卡本身尺寸不变。
     */
    grid-template-columns: repeat(auto-fill, 288px);
    /* 固定行高：内容再多也不许把某一行撑高，一排永远等高 */
    grid-auto-rows: 148px;
    justify-content: start;
    gap: var(--sp-2);
  }

  .card {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    text-align: left;
    padding: var(--sp-3);
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    color: inherit;
    font: inherit;
    cursor: pointer;
    transition: 0.14s;
    /* 固定高度铺满网格单元 + 裁掉溢出：名字/描述再长也不撑卡 */
    height: 100%;
    overflow: hidden;
  }

  .card:hover {
    border-color: var(--border-hi);
    transform: translateY(-1px);
  }

  .top {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-width: 0;
  }

  .ico {
    position: relative;
    width: 40px;
    height: 40px;
    flex: none;
    border-radius: var(--r-sm);
    display: grid;
    place-items: center;
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    color: var(--on-solid);
    /* 圆角裁切 —— 不裁的话 logo 会溢出到色块外面 */
    overflow: hidden;
    /* ⚠️ 深色 logo 在深底上会看不见 —— 极淡内描边把它们「抠」出来 */
    /* token-exempt: 这是**纯白 9% 的内描边**，不是语义色 —— 它把深色 logo 在深底上「抠」出来。
       跟着主题变反而不对：底永远是彩色实底，描边永远是「提亮一档」，两套主题同一个值。 */
    box-shadow: inset 0 0 0 1px rgb(255 255 255 / 9%);
  }

  /**
   * ⭐ **色块是兜底，img 盖在上面**（#473，2026-11-21）。
   *
   * 盖而不是替换的两个理由：
   * 1. 图没加载完的那一瞬白底空框 → 盖着就是色块，没有空窗
   * 2. 图挂了只需隐掉 img，不用改任何状态
   *
   * `background: var(--sunken)` 给透明 logo 一个底 —— 透明 PNG 直接铺在
   * 彩色色块上会把作者的意图弄脏。
   */
  .logo {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: contain;
    background: var(--sunken);
  }

  .ini {
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    line-height: 1;
  }

  .nm-wrap {
    /*
     * ⚠️ `flex: 1` 不能省：不写的话 `nm-wrap` 只占内容宽（实测 121px），
     * 短名字后面空着、长名字靠收缩撑 —— 两种情况下布局不稳定。
     * 给它吃满剩余空间，`kind-badge` 的 `margin-left: auto` 才有意义。
     */
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  .nm {
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    /*
     * ⚠️ **允许两行，不再单行 ellipsis**（#473, 2026-11-21）。
     *
     * 单行 + `nowrap` 在窄卡片里（实测主区 332px）把名字截成 `infer...` /
     * `ac.s...` —— 而名字是「选不选这张卡」的第一依据，截了等于没给。
     * 两行后同样的宽度能看清全部；真超长才截到第二行。
     */
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    overflow-wrap: anywhere;
  }

  /**
   * 标题下面那行：id + 锁。跟 `nm` 一起塞在图标右边那 40px 里。
   *
   * ⚠️ **`min-height` 不能省**：`title === name` 的卡（实测 10/100）不渲染 id，
   * 那一行就空了。不占位的话这些卡的描述会**比其他卡高一截**，
   * 同一排里描述起点参差 —— 截图里能直接看出来。
   */
  .sub {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    min-width: 0;
    min-height: calc(var(--fs-meta) * 1.5);
  }

  /** 右上角的安装形态徽章（remote / npm / pypi） */
  .kind-badge {
    flex: none;
    font-size: var(--fs-label);
    color: var(--text-4);
    font-family: var(--font-mono);
    padding: var(--sp-hair) var(--sp-2);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    white-space: nowrap;
  }

  .desc {
    font-size: var(--fs-meta);
    color: var(--text-3);
    line-height: 1.6;
    display: -webkit-box;
    /*
     * ⚠️ 两行，不是三行（宽卡之后）。
     * 宽卡一行能装下的字多了不少，三行会把卡片拉到 200px+ 高，一屏只看得到
     * 三张 —— 而卡片这一屏的任务是「扫过去挑一个」，不是读完每份描述。
     */
    line-clamp: 2;
    -webkit-line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
    /* 留位给两行：描述短的卡片不会被拉矮、跟旁边的一排参差不齐 */
    min-height: calc(2 * 1.6em);
  }

  /**
   * 完整 id —— **单行，超出才 ellipsis**，并且 `title` 带全文。
   *
   * ## ⚠️ 从「允许换行」改成「单行」的理由（#473 卡片密度，2026-11-21 实测）
   *
   * 允许换行时，长 id 会把**整行**卡片抬高一档（实测 134 → 161px，`:has()`
   * 之外没办法只抬一张）—— 34 行里出现 3 种行高，滚动时节奏是乱的。
   *
   * 现在它在标题下面、宽度跟标题一样（卡 399px 时 ≈327px），
   * 实测 100 条 registry 数据的 id 长度 p50 = 19 / p90 = 31 / max = 45 字符，
   * **399px 下 0 条被截**。窄到 297px 时会有几条截断，所以必须带 `title`。
   */
  .id {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-4);
    min-width: 0;
    /* 注释早说单行省略但 CSS 没写 —— 补上。长 id 不换行、不撑高 */
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* ── 状态 ── */
  .err {
    padding: var(--sp-2) var(--sp-3);
    border-radius: var(--r-sm);
    background: var(--danger-bg);
    border: 1px solid var(--danger-line);
    color: var(--danger);
    font-size: var(--fs-meta);
    margin-bottom: var(--sp-2);
  }

  .hint {
    color: var(--text-4);
    font-size: var(--fs-meta);
    padding: var(--sp-4) 0;
  }

  .empty {
    padding: var(--sp-6) 0;
    text-align: center;
    color: var(--text-4);
    font-size: var(--fs-meta);
  }

  /* ── 锁 ── */

  .lock {
    width: 12px;
    height: 12px;
    flex: none;
    display: inline-grid;
    place-items: center;
  }

  .lock svg {
    width: 11px;
    height: 11px;
    stroke: var(--text-4);
    stroke-width: 2;
    fill: none;
  }

  /* ── 显示更多 ── */
  .more {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--sp-3);
    padding: var(--sp-4) 0 var(--sp-2);
  }

  .more-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
</style>
