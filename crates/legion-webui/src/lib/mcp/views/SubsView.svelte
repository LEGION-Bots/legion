<script lang="ts">
  /**
   * **订阅** —— 「这些『可装的』是从哪来的」。
   *
   * ## ⚠️ 订阅源只影响「发现里能看到什么」
   *
   * 它是**外部世界的入口**，不是事实。装了没装、跑没跑，只有「已安装」里才算数。
   * 所以从任何源来的数据**都不会直接给 agent 看**。
   *
   * ## ⚠️ 当前是静态展示
   *
   * P2 正在加 `~/.legion/registries.toml` + IPC（`mcp.registries.*`）。
   * 接上之后这块改成读 store，形状已经对齐。
   */
  import { t } from "$lib/i18n/index.svelte";
  /** 占位数据挪到独立文件（是数据不是文案）；{}P2 接 registries.toml 后这里换 store */
  import { FAKE_SOURCES as sources } from "../mock-sources";
</script>

<p class="info">{t().mcp.subsIntro}</p>

<div class="subs">
  {#each sources as s (s.id)}
    <div class="sub" class:failed={!s.ok}>
      <div class="hd">
        <div class="txt">
          <div class="nm">
            {s.name}
            {#if s.builtin}
              <span class="bdg">{t().mcp.builtinBadge}</span>
            {/if}
          </div>
          <div class="url">{s.url ?? t().mcp.builtinNoUrl}</div>
        </div>
        <div class="meta" class:err={!s.ok}>
          {#if s.ok}
            {t().mcp.countServers(s.count)}
          {:else}
            {t().mcp.fetchFailed}
          {/if}
        </div>
      </div>

      <div class="stats">
        {#if s.ok}
          <span>{t().mcp.lastFetched} <b>{s.at}</b></span>
        {:else}
          <span>{t().mcp.lastOk} <b>{s.at}</b></span>
        {/if}
      </div>

      {#if !s.ok}
        <!-- ⚠️ 必须说清「用的是旧缓存」，否则人会以为看到的是最新的 -->
        <div class="warn">
          ⚠️ <b>{s.reason}</b>。<br />
          {t().mcp.staleCacheWarn(s.at)}
        </div>
      {/if}
    </div>
  {/each}
</div>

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
