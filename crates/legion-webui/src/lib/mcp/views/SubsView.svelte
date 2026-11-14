<script lang="ts">
  /**
   * **订阅** —— 「这些『可装的』是从哪来的」。
   *
   * ## ⚠️ 订阅源只影响「发现里能看到什么」
   *
   * 它是**外部世界的入口**，不是事实。装了没装、跑没跑，只有「已安装」里才算数。
   * 所以从任何源来的数据**都不会直接给 agent 看**。
   *
   * ## ⭐ 2026-11-14 接真数据（#473 / S4）
   *
   * 之前这里是 `mock-sources.ts` 里写死的 3 个假源（假名字、假条数、假时间）。
   * 现在读 `~/.legion/registries.toml`（IPC `listMcpRegistries`）。
   *
   * ⚠️ **不显示「N 个可装的」** —— 那要读每个源的 hub 缓存，
   * 而缓存可能是旧的/没有的。显示一个自己都没把握的数字，
   * 比不显示更糟。这里只说**上次什么时候拉的、拉成功没** —— 那是配置层的事实
   * （`lastFetchedAt` / `lastError`），不是猜的。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { mcpStore } from "../store.svelte";

  onMount(() => {
    void mcpStore.loadRegistries();
  });

  /** unix 秒 → 本地时间（`null` = 从没拉过） */
  function when(secs: number | undefined): string | null {
    if (secs === undefined || secs === null) return null;
    return new Date(secs * 1000).toLocaleString();
  }
</script>

<p class="info">{t().mcp.subsIntro}</p>

{#if mcpStore.registriesError}
  <!-- ⚠️ 读失败要说「读不出来」，不能显示成「一个都没有」 -->
  <div class="sub failed">
    <div class="hd">
      <div class="txt">
        <div class="nm">{t().mcp.sourcesLoadFailed}</div>
        <div class="url">{mcpStore.registriesError}</div>
      </div>
    </div>
  </div>
{:else if mcpStore.registriesLoading && mcpStore.registries.length === 0}
  <p class="info">{t().mcp.loadingSources}</p>
{:else if mcpStore.registries.length === 0}
  <p class="info">{t().mcp.sourcesEmpty}</p>
{:else}
  <div class="subs">
    {#each mcpStore.registries as s (s.id)}
      {@const at = when(s.lastFetchedAt)}
      {@const failed = !!s.lastError}
      <div class="sub" class:failed class:off={!s.enabled}>
        <div class="hd">
          <div class="txt">
            <div class="nm">
              {s.name}
              {#if s.url === null}
                <span class="bdg">{t().mcp.builtinBadge}</span>
              {/if}
              {#if !s.enabled}
                <span class="bdg">{t().mcp.sourceDisabled}</span>
              {/if}
            </div>
            <div class="url">{s.url ?? t().mcp.builtinNoUrl}</div>
          </div>
          <!--
            ⚠️ 右上角只说**状态**，不说时间 —— 时间在下面那行（`.stats`）。
            我第一版两处都写了「上次拉取」，同一个信息重复出现两次，看着像 bug。
          -->
          <div class="meta" class:err={failed}>
            {#if failed}
              {t().mcp.fetchFailed}
            {:else if at === null}
              {t().mcp.neverFetched}
            {/if}
          </div>
        </div>

        {#if at !== null}
          <div class="stats">
            {#if failed}
              <span>{t().mcp.lastOk} <b>{at}</b></span>
            {:else}
              <span>{t().mcp.lastFetched} <b>{at}</b></span>
            {/if}
          </div>
        {/if}

        {#if failed}
          <!-- ⚠️ 失败原因原样显示（不转述）—— 那是源给的人话 -->
          <div class="warn">
            ⚠️ <b>{s.lastError}</b>
          </div>
        {/if}

        {#if !s.enabled}
          <div class="stats">{t().mcp.sourceDisabledNote}</div>
        {/if}
      </div>
    {/each}
  </div>
{/if}

<div class="cache-note">
  {t().mcp.cacheNoteTitle}<br />
  {t().mcp.cacheNoteReason1}
  {t().mcp.cacheNoteReason2}<br />
  {t().mcp.cacheNoteWarning}
</div>

<style>
  .info {
    display: flex;
    gap: var(--sp-2);
    padding: var(--sp-2) var(--sp-3);
    margin-bottom: var(--sp-3);
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    font-size: var(--fs-caption);
    color: var(--text-3);
    line-height: 1.7;
    flex-wrap: wrap;
  }

  .subs {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    margin-bottom: var(--sp-3);
  }

  .sub {
    border: 1px solid var(--border);
    border-radius: var(--r-md);
    background: var(--sunken);
    padding: var(--sp-3) var(--sp-3);
  }

  /* 关掉的源压暗（跟已安装那边 `.srv.off` 同一个口径：0.72，别压到看不清） */
  .sub.off {
    opacity: 0.72;
  }

  .sub.failed {
    border-color: var(--danger-line);
    background: var(--danger-bg);
  }

  .hd {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  .txt {
    min-width: 0;
    flex: 1;
  }

  .nm {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
  }

  .bdg {
    font-size: var(--fs-caption);
    font-weight: normal;
    color: var(--text-4);
    border: 1px solid var(--border);
    padding: 0 var(--sp-1);
    border-radius: 4px;
  }

  .url {
    font-family: var(--font-mono);
    font-size: var(--fs-caption);
    color: var(--text-4);
    margin-top: var(--sp-1);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta {
    font-family: var(--font-mono);
    font-size: var(--fs-caption);
    color: var(--text-4);
    flex: none;
  }

  .meta.err {
    color: var(--danger);
  }

  .stats {
    display: flex;
    gap: var(--sp-2);
    margin-top: var(--sp-2);
    padding-top: var(--sp-2);
    border-top: 1px solid var(--border-soft);
    font-size: var(--fs-caption);
    color: var(--text-4);
  }

  .stats b {
    color: var(--text-3);
    font-weight: normal;
  }

  .warn {
    margin-top: var(--sp-2);
    padding: var(--sp-2) var(--sp-3);
    border-radius: var(--r-sm);
    background: var(--pane);
    border: 1px solid var(--danger-line);
    font-size: var(--fs-caption);
    color: var(--text-3);
    line-height: 1.7;
  }

  .warn b {
    color: var(--danger);
  }

  .cache-note {
    font-size: var(--fs-caption);
    color: var(--text-4);
    line-height: 1.85;
    padding: var(--sp-2) var(--sp-3);
    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
  }

</style>
