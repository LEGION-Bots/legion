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
  import { mcpStore } from "../store.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import {
    ALL_INSTALLS,
    ALL_SOURCES,
    countByInstall,
    countBySource,
    filterByInstall,
    filterBySource,
    installKind,
    installKinds,
    sourceIds,
  } from "../model";
  import type { HubEntry } from "../hub/types";
  import type { InstallKind } from "../model";
  import { Button } from "$lib/components/ui/button/index.js";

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
    return t().mcp.sourceAll + " · 0";
  });

  let srcIds = $derived(sourceIds(mcpStore.hubEntries));
  let counts = $derived(countBySource(mcpStore.hubEntries));
  let kinds = $derived(installKinds(mcpStore.hubEntries));
  let kindCounts = $derived(countByInstall(mcpStore.hubEntries));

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
   * ⚠️ 不能直接显示 id：`builtin` / `official` 是**机器标识**，
   * 用户看不懂。未知 id 原样显示（自定义源的名字就是它自己的 id）。
   */

  function sourceLabel(id: string): string {
    // 两个内置源的**人话名字**在 i18n 里（切语言要跟着变）。
    // 未知 id 原样显示 —— 自定义源的名字就是它自己的 id，没有翻译的必要。
    if (id === "builtin") return t().mcp.sourceBuiltin;
    if (id === "official") return t().mcp.sourceOfficial;
    return id;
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

<div class="hub">
  <!--
    ⭐ **左侧安装形态侧栏**（#473，2026-11-21 煊：「发现页要左边做个分类侧栏」）。

    ⚠️ **不是「分类」，是「怎么装」** —— registry 没有分类字段。
    实测 800 条：带 `_meta…publisher-provided.categories` 的只有 3 条（0.4%），
    `keywords` 是同样的 3 条，`tag` / `label` / `topic` / `industry` 
    **全 JSON 扫下来 0 次**。

    而 `install.kind` 是**每条都有的结构化字段** —— 这是唯一能当主轴的真数据。
    文案上也叫「安装方式」，不叫「分类」——否则用户以为分类是全的。

    `position: sticky`：面板滚的时候侧栏跟住。不粘的话滚到卡片区
    侧栏就没了 —— 那就白做了。
  -->
  <aside class="side">
    <div class="side-h">{t().mcp.installKindLabel}</div>
    <!--
      ⭐ 侧栏项走 `Button` 基元（#473 CI 教训）。

      裸 `<button>` 会被 `check:tokens` 的裸元素闸门拦下：基线 5 → 7。
      `class:on` 是指令、只能用在元素上，组件要写成 `class="... {cond ? 'on' : ''}"`。
    -->
    <Button
      variant="ghost"
      class="side-item {mcpStore.installFilter === ALL_INSTALLS ? 'on' : ''}"
      onclick={() => mcpStore.setInstallFilter(ALL_INSTALLS)}
    >
      <span class="k">{t().mcp.installAll}</span>
      <i>{mcpStore.hubEntries.length}</i>
    </Button>
    {#each kinds as k (k)}
      <Button
        variant="ghost"
        class="side-item {mcpStore.installFilter === k ? 'on' : ''}"
        onclick={() => mcpStore.setInstallFilter(k)}
      >
        <span class="k">{installKindLabel(k)}</span>
        <i>{kindCounts[k] ?? 0}</i>
      </Button>
    {/each}
  </aside>

  <div class="main">
    <div class="search-row">
      <input
        class="search"
        type="text"
        placeholder={t().mcp.searchPlaceholder}
        value={mcpStore.search}
        oninput={(e) => mcpStore.setSearch(e.currentTarget.value)}
      />
      <!--
        ⭐ 「+ 添加」—— 这个按钮就是 #808 的全部意义。
        在此之前，发现页只有「装 registry 里有的」，而这台机器上 8 个 server
        （本地网关 / 本地二进制 / 内网 gitea）**一个都不在 registry 里**，
        唯一装法是手工去 ~/.legion/mcp/ 下写 toml。
      -->
      <Button
        variant="outline"
        size="sm"
        class="add-btn"
        data-testid="mcp-add-custom"
        onclick={() => mcpStore.openCustomInstall()}>{t().mcp.addCustom}</Button
      >
    </div>

    {#if srcIds.length > 1}
      <!-- ⭐ 多源之后必须能按源看，否则「这堆东西哪来的」说不清 -->
      <div class="srcbar">
        <span class="sl">{t().mcp.sourceLabel}</span>
        <button
          class="src"
          class:on={mcpStore.sourceFilter === ALL_SOURCES}
          onclick={() => mcpStore.setSourceFilter(ALL_SOURCES)}
        >
          {t().mcp.sourceAll} <i>{mcpStore.hubEntries.length}</i>
        </button>
        {#each srcIds as id (id)}
          <button
            class="src"
            class:on={mcpStore.sourceFilter === id}
            onclick={() => mcpStore.setSourceFilter(id)}
          >
            {sourceLabel(id)} <i>{counts[id] ?? 0}</i>
          </button>
        {/each}
      </div>
    {:else if srcIds.length === 1}
      <!--
        ⭐ **单源也要说清来源**（#473，2026-11-21）。

        以前这里是 `{#if srcIds.length > 1}` —— 而发现页只有一个数据源，
        所以整条筛选条**永远不渲染**。写了等于没写。

        单源时不需要「筛」（没得选），但**「这堆东西从哪来的」仍然要回答** ——
        所以降级成一行静态文字，不假造一排只有一个按钮的筛选条。
      -->
      <div class="srcbar">
        <span class="sl">{t().mcp.sourceLabel}</span>
        <span class="src-static">
          {sourceLabel(srcIds[0])} <i>{counts[srcIds[0]] ?? 0}</i>
        </span>
      </div>
    {/if}

    {#if mcpStore.hubError}
      <!-- ⚠️ 失败不假装成空列表 -->
      <div class="err">{mcpStore.hubError}</div>
    {/if}

    {#if mcpStore.hubLoading && mcpStore.hubEntries.length === 0}
      <p class="hint">{mcpStore.search.trim() !== "" ? t().mcp.searching : "…"}</p>
    {:else if visible.length === 0}
      <!--
        ⚠️ 空 ≠ 错误，也 ≠ 「没有」：
        搜过没搜到、还没搜、筛得太窄，是三种不同的事实，不能都说成 `全部 · 0`。
      -->
      <div class="empty">
        <p>{stale ? t().mcp.searching : emptyText}</p>
      </div>
    {:else}
      <div class="grid">
        {#each visible as e (e.name)}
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
    {/if}


    {#if mcpStore.nextCursor && !stale}
      <!-- ⭐ 「显示更多」增量拉（照 magpie）—— 全量 1200+ 条，一次拉完要 30 秒以上 -->
      <div class="more">
        <button class="more-btn" onclick={() => mcpStore.loadMore()} disabled={mcpStore.loadingMore}>
          {#if mcpStore.loadingMore}
            {t().mcp.loadingMore}
          {:else}
            {t().mcp.loadMore}
          {/if}
        </button>
        <span class="more-hint">{t().mcp.loadedCount(mcpStore.hubEntries.length)}</span>
      </div>
    {/if}
  </div>
</div>

<style>
  /**
   * 两栏：左安装方式侧栏 + 右主区。
   *
   * ⚠️ `align-items: flex-start` 是给 `.side` 的 `position: sticky` 留的 ——
   * flex 子项默认 `stretch`，一拉长就跟容器一样高，sticky 就无处可粘。
   */
  .hub {
    display: flex;
    gap: var(--sp-4);
    align-items: flex-start;
  }

  .side {
    flex: none;
    width: 132px;
    display: flex;
    flex-direction: column;
    gap: var(--sp-hair);
    /* 面板滚的时候侧栏跟住 —— 否则滚到卡片区侧栏就没了 */
    position: sticky;
    /* chead 高度 + padding；粘住时不要贴到标题上 */
    top: 0;
  }

  .side-h {
    font-size: var(--fs-label);
    color: var(--text-4);
    padding: 0 var(--sp-2) var(--sp-1);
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

  /** 主区 —— `min-width: 0` 不写就会撑破两栏（flex 子项默认不收缩） */
  .main {
    flex: 1;
    min-width: 0;
  }

  /* 单源时的静态标签 —— 不可点，所以要看起来不像按钮 */
  .src-static {
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .src-static i {
    font-style: normal;
    color: var(--text-4);
    font-variant-numeric: tabular-nums;
  }

  .search-row {
    flex: none;
    margin-bottom: var(--sp-3);
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  /*
   * 搜索框吃满剩下的宽度，按钮按内容宽 —— 反过来的话输入框会跟着计数变宽。
   *
   * ⚠️ 必须 `:global()`：`class="add-btn"` 传给的是 `Button` 组件，
   * Svelte 编译器在模板里看不到它落在哪个元素上 ⇒ scoped hash 不挂、
   * 整段失效且报 `Unused CSS selector`（#790 踩过同一个坑）。
   */
  .search-row :global(.add-btn) {
    flex: none;
    white-space: nowrap;
  }

  .search {
    width: 100%;
    height: 34px;
    padding: 0 var(--sp-3);
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    color: var(--text-1);
    font: inherit;
    font-size: var(--fs-body);
    outline: none;
  }

  .search:focus {
    border-color: var(--border-hi);
  }

  .search::placeholder {
    color: var(--text-4);
  }

  /* ── 来源筛选 ── */
  .srcbar {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    flex-wrap: wrap;
    margin-bottom: var(--sp-3);
  }

  .sl {
    font-size: var(--fs-meta);
    color: var(--text-4);
    margin-right: var(--sp-1);
  }

  .src {
    border: 1px solid var(--border);
    background: var(--sunken);
    color: var(--text-3);
    font: inherit;
    font-size: var(--fs-meta);
    padding: var(--sp-1) var(--sp-2);
    border-radius: 20px;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    transition: 0.14s;
  }

  .src:hover {
    border-color: var(--border-hi);
    color: var(--text-1);
  }

  .src i {
    font-style: normal;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .src.on {
    background: var(--brand-soft);
    border-color: var(--brand-line);
    color: var(--primary);
  }

  .src.on i {
    color: var(--primary);
    opacity: 0.75;
  }

  /* ── 卡片网格 ── */
  .grid {
    display: grid;
    /*
     * ⚠️ **宽卡，不是窄卡**（#473，2026-11-21 煊：「学 magpie 那样宽 card」）。
     *
     * 160px 是在只放「名字 + 三个字描述」时的尺寸；加上作者、版本、完整 id
     * 之后同样的宽度全被 ellipsis 吃掉（实测名字变成 `infer...`）。
     * 300px 是「图标 40 + 两行标题 + 两行描述」不用截断的最小值。
     *
     * `auto-fill` 而不是 `auto-fit`：一列时不把卡片拉成整行宽的那一张。
     *
     * ⚠️ `minmax(min(300px, 100%), 1fr)` 的 `min(…, 100%)` **不能省**：
     * 面板窄于 300px 时（窗口拉窄 / 侧栏展开），裸的 `minmax(300px, …)`
     * 会让卡片比容器还宽 ⇒ 横向溢出，而外层 `overflow` 是竖的，
     * 用户看到的是「右边被切掉」，不是滚动条。
     */
    grid-template-columns: repeat(auto-fill, minmax(min(300px, 100%), 1fr));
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
    overflow-wrap: anywhere;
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

  .more-btn {
    border: 1px solid var(--border-strong);
    background: var(--sunken);
    color: var(--text-2);
    font: inherit;
    font-size: var(--fs-body);
    padding: var(--sp-2) var(--sp-4);
    border-radius: var(--r-sm);
    cursor: pointer;
    transition: 0.14s;
  }

  .more-btn:hover:not(:disabled) {
    border-color: var(--border-hi);
    color: var(--text-1);
  }

  .more-btn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .more-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
</style>
