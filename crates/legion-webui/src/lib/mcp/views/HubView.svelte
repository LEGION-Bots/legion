<script lang="ts">
  /**
   * **发现** —— 「有什么可装的」。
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
    ALL_SOURCES,
    countBySource,
    filterBySource,
    installKind,
    searchEntries,
    sourceIds,
  } from "../model";
  import type { HubEntry } from "../hub/types";

  /** 筛选 + 搜索的复合结果 —— 纯函数链，组件不自己算 */
  let visible = $derived(
    filterBySource(
      searchEntries(mcpStore.hubEntries, mcpStore.search),
      mcpStore.sourceFilter,
    ),
  );

  let srcIds = $derived(sourceIds(mcpStore.hubEntries));
  let counts = $derived(countBySource(mcpStore.hubEntries));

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
</script>

<div class="search-row">
  <input
    class="search"
    type="text"
    placeholder={t().mcp.searchPlaceholder}
    value={mcpStore.search}
    oninput={(e) => mcpStore.setSearch(e.currentTarget.value)}
  />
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
{/if}

{#if mcpStore.hubError}
  <!-- ⚠️ 失败不假装成空列表 -->
  <div class="err">{mcpStore.hubError}</div>
{/if}

{#if mcpStore.hubLoading && mcpStore.hubEntries.length === 0}
  <p class="hint">…</p>
{:else if visible.length === 0}
  <!-- ⚠️ 空 ≠ 错误：这里确实没有匹配的，说清楚是「搜不到」还是「没有」 -->
  <div class="empty">
    <p>{t().mcp.sourceAll} · 0</p>
  </div>
{:else}
  <div class="grid">
    {#each visible as e (e.name)}
      <button class="card" onclick={() => mcpStore.openInstall(e)}>
        <div class="top">
          <span
            class="ico"
            style="background:hsl({iconHue(e)} 32% 32%)"
          >{initial(e)}</span>
          <span class="nm-wrap">
            <span class="nm">{e.title ?? e.name}</span>
            <span class="meta">
              <!-- ⭐ 作者名（从命名空间提取）—— registry 没有 author 字段，见 types.ts -->
              {#if e.author}
                <span class="au">{e.author}</span>
              {/if}
              <span class="k">{kindLabel(e)}</span>
            </span>
          </span>
        </div>
        <span class="desc">{e.description}</span>
        <!-- ⭐ 需凭据 —— 有必填 env/header，或任何 secret ⇒ 一个锁 -->
        {#if needsCredential(e)}
          <span class="lock" title={t().mcp.needsCredential}>
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <path d="M6 10V8a6 6 0 0 1 12 0v2" />
              <rect x="4" y="10" width="16" height="10" rx="2" />
            </svg>
          </span>
        {/if}
        <span class="id">{e.name}</span>
      </button>
    {/each}
  </div>
{/if}


{#if mcpStore.nextCursor}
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

<style>
  .search-row {
    flex: none;
    margin-bottom: var(--sp-3);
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
    border-color: var(--border-2);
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
    font-size: var(--fs-caption);
    color: var(--text-4);
    margin-right: var(--sp-1);
  }

  .src {
    border: 1px solid var(--border);
    background: var(--sunken);
    color: var(--text-3);
    font: inherit;
    font-size: var(--fs-caption);
    padding: var(--sp-1) var(--sp-2);
    border-radius: 20px;
    cursor: pointer;
    display: flex;
    align-items: center;
    gap: var(--sp-1);
    transition: 0.14s;
  }

  .src:hover {
    border-color: var(--border-2);
    color: var(--text-1);
  }

  .src i {
    font-style: normal;
    font-size: var(--fs-caption);
    color: var(--text-4);
  }

  .src.on {
    background: var(--accent-soft);
    border-color: var(--accent-line);
    color: var(--accent);
  }

  .src.on i {
    color: var(--accent);
    opacity: 0.75;
  }

  /* ── 卡片网格 ── */
  .grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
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
    border-radius: var(--r-md);
    color: inherit;
    font: inherit;
    cursor: pointer;
    transition: 0.14s;
  }

  .card:hover {
    border-color: var(--border-2);
    transform: translateY(-1px);
  }

  .top {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    min-width: 0;
  }

  .ico {
    width: 28px;
    height: 28px;
    flex: none;
    border-radius: 7px;
    display: grid;
    place-items: center;
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    color: var(--on-solid);
    /* ⚠️ 深色 logo 在深底上会看不见 —— 极淡内描边把它们「抠」出来 */
    /* token-exempt: 这是**纯白 9% 的内描边**，不是语义色 —— 它把深色 logo 在深底上「抠」出来。
       跟着主题变反而不对：底永远是彩色实底，描边永远是「提亮一档」，两套主题同一个值。 */
    box-shadow: inset 0 0 0 1px rgb(255 255 255 / 9%);
  }

  .nm-wrap {
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  .nm {
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta {
    display: flex;
    gap: var(--sp-1);
  }

  .k {
    font-size: var(--fs-caption);
    color: var(--text-4);
    font-family: var(--font-mono);
  }

  .desc {
    font-size: var(--fs-caption);
    color: var(--text-3);
    line-height: 1.6;
    display: -webkit-box;
    /* ⚠️ 标准属性和 -webkit- 前缀都要写 —— 只写前缀 svelte-check 会警告 */
    line-clamp: 3;
    -webkit-line-clamp: 3;
    -webkit-box-orient: vertical;
    overflow: hidden;
    min-height: 3.2em;
  }

  .id {
    font-family: var(--font-mono);
    font-size: var(--fs-caption);
    color: var(--text-4);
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
    font-size: var(--fs-caption);
    margin-bottom: var(--sp-2);
  }

  .hint {
    color: var(--text-4);
    font-size: var(--fs-caption);
    padding: var(--sp-4) 0;
  }

  .empty {
    padding: var(--sp-6) 0;
    text-align: center;
    color: var(--text-4);
    font-size: var(--fs-caption);
  }

  /* ── 作者名 / 锁 ── */
  .au {
    font-size: var(--fs-caption);
    color: var(--text-4);
  }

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
    border-color: var(--border-2);
    color: var(--text-1);
  }

  .more-btn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .more-hint {
    font-size: var(--fs-caption);
    color: var(--text-4);
  }
</style>
