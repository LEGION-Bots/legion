<script lang="ts">
  /**
   * **订阅** —— 「这些『可装的』是从哪来的」。
   *
   * 2026-12-16（煊）：改成**列表**，并允许用户**添加 / 删除自定义 registry**。
   * 之前两条提示已按煊的要求删掉（订阅源说明条 / 缓存说明块）。
   *
   * ⚠️ **内置源 `builtin`（「精选」，dgc 自营 registry）对用户隐藏**（煊 2026-12-16）：
   * 不列在这里，列表只显示 `mcpStore.customRegistries`（用户自己加的源）。
   * 它的地址也不暴露（在前端 `hub/official-source.ts` 的常量里）。
   *
   * - 单条源：名字 + 地址 + 上次拉取时间 / 失败原因；行尾有删除按钮。
   * - 顶部「添加订阅源」：名称 + 地址（要 http(s)），保存走 `saveMcpRegistries`。
   *
   * ⚠️ 不显示「N 个可装的」—— 那要读每个源的 hub 缓存，可能是旧的/没有的。
   * 这里只说**上次什么时候拉的、拉成功没**（`lastFetchedAt` / `lastError`），
   * 那是配置层的事实，不是猜的。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { mcpStore } from "../store.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Input } from "$lib/components/ui/input/index.js";
  import Trash2Icon from "@lucide/svelte/icons/trash-2";
  import LoaderCircleIcon from "@lucide/svelte/icons/loader-circle";

  onMount(() => {
    void mcpStore.loadRegistries();
  });

  /** unix 秒 → 本地时间（`null` = 从没拉过） */
  function when(secs: number | undefined): string | null {
    if (secs === undefined || secs === null) return null;
    return new Date(secs * 1000).toLocaleString();
  }

  // ── 添加表单 ─────────────────────────────────────────────
  // ⚠️ 开关在 store（顶栏「添加订阅源」按钮在 McpPanel），字段本地的就行
  let newName = $state("");
  let newUrl = $state("");
  let addError = $state<string | null>(null);
  let saving = $state(false);

  // ── 删除 ────────────────────────────────────────────────
  let removingId = $state<string | null>(null);
  let removeError = $state<string | null>(null);

  function closeAdd() {
    if (saving) return;
    mcpStore.closeAddRegistry();
    newName = "";
    newUrl = "";
    addError = null;
  }

  function validUrl(s: string): boolean {
    try {
      const u = new URL(s.trim());
      return u.protocol === "http:" || u.protocol === "https:";
    } catch {
      return false;
    }
  }

  async function submitAdd() {
    const name = newName.trim();
    const url = newUrl.trim();
    if (!name) {
      addError = t().mcp.subsNameRequired;
      return;
    }
    if (!validUrl(url)) {
      addError = t().mcp.subsUrlInvalid;
      return;
    }
    saving = true;
    addError = null;
    try {
      await mcpStore.addRegistry(name, url);
      mcpStore.closeAddRegistry();
      newName = "";
      newUrl = "";
    } catch (e) {
      addError = t().mcp.subsAddFailed(e instanceof Error ? e.message : String(e));
    } finally {
      saving = false;
    }
  }

  async function removeOne(id: string) {
    if (removingId) return;
    removingId = id;
    removeError = null;
    try {
      await mcpStore.removeRegistry(id);
    } catch (e) {
      removeError = t().mcp.subsDeleteFailed(e instanceof Error ? e.message : String(e));
    } finally {
      removingId = null;
    }
  }
</script>

<div class="subs-page">
  {#if addError && !mcpStore.addRegistryOpen}
    <div class="err-bar">{addError}</div>
  {/if}
  {#if removeError}
    <div class="err-bar">{removeError}</div>
  {/if}

  {#if mcpStore.registriesError}
    <!-- ⚠️ 读失败要说「读不出来」，不能显示成「一个都没有」 -->
    <div class="row failed">
      <div class="row-main">
        <div class="nm">{t().mcp.sourcesLoadFailed}</div>
        <div class="url">{mcpStore.registriesError}</div>
      </div>
    </div>
  {:else if mcpStore.registriesLoading && mcpStore.customRegistries.length === 0}
    <p class="empty">{t().mcp.loadingSources}</p>
  {:else if mcpStore.customRegistries.length === 0}
    <p class="empty">{t().mcp.sourcesEmpty}</p>
  {:else}
    <ul class="list">
      {#each mcpStore.customRegistries as s (s.id)}
        {@const at = when(s.lastFetchedAt)}
        {@const failed = !!s.lastError}
        <li class="row" class:failed class:off={!s.enabled}>
          <div class="row-main">
            <div class="hd">
              <span class="nm">{s.name}</span>
              {#if !s.enabled}
                <span class="bdg">{t().mcp.sourceDisabled}</span>
              {/if}
              <span class="meta" class:err={failed}>
                {#if failed}
                  {t().mcp.fetchFailed}
                {:else if at === null}
                  {t().mcp.neverFetched}
                {/if}
              </span>
            </div>
            {#if s.url}
              <div class="url">{s.url}</div>
            {/if}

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
              <div class="warn">⚠️ <b>{s.lastError}</b></div>
            {/if}

            {#if !s.enabled}
              <div class="stats">{t().mcp.sourceDisabledNote}</div>
            {/if}
          </div>

          <Button
            variant="ghost"
            size="icon-sm"
            class="del"
            title={t().mcp.subsDelete}
            aria-label={t().mcp.subsDelete}
            onclick={() => removeOne(s.id)}
            disabled={removingId === s.id}
          >
            {#if removingId === s.id}
              <LoaderCircleIcon class="animate-spin" />
            {:else}
              <Trash2Icon />
            {/if}
          </Button>
        </li>
      {/each}
    </ul>
  {/if}

  {#if mcpStore.addRegistryOpen}
    <form
      class="addform"
      onsubmit={(e) => {
        e.preventDefault();
        void submitAdd();
      }}
    >
      <div class="field">
        <label class="lbl" for="subs-name">{t().mcp.subsName}</label>
        <Input
          id="subs-name"
          bind:value={newName}
          placeholder={t().mcp.subsNamePlaceholder}
          disabled={saving}
        />
      </div>
      <div class="field">
        <label class="lbl" for="subs-url">{t().mcp.subsUrl}</label>
        <Input
          id="subs-url"
          bind:value={newUrl}
          placeholder={t().mcp.subsUrlPlaceholder}
          disabled={saving}
        />
        <p class="hint">{t().mcp.subsUrlHint}</p>
      </div>

      {#if addError}
        <p class="err-text">{addError}</p>
      {/if}

      <div class="actions">
        <Button type="button" variant="ghost" size="sm" onclick={closeAdd} disabled={saving}>
          {t().mcp.subsCancel}
        </Button>
        <Button type="submit" size="sm" disabled={saving}>
          {#if saving}
            <LoaderCircleIcon class="animate-spin" />
          {/if}
          {t().mcp.subsSave}
        </Button>
      </div>
    </form>
  {/if}
</div>

<style>
  .subs-page {
    display: flex;
    flex-direction: column;
    gap: var(--sp-3);
  }

  .empty {
    padding: var(--sp-3) 0;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .err-bar {
    padding: var(--sp-2) var(--sp-3);
    border: 1px solid var(--danger-line);
    border-radius: var(--r-sm);
    background: var(--danger-bg);
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  .list {
    list-style: none;
    margin: 0;
    padding: 0;
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
  }

  .row {
    display: flex;
    align-items: flex-start;
    gap: var(--sp-2);
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    background: var(--sunken);
    padding: var(--sp-3);
  }

  /* 关掉的源压暗（跟已安装那边 `.srv.off` 同一个口径：0.72，别压到看不清） */
  .row.off {
    opacity: 0.72;
  }

  .row.failed {
    border-color: var(--danger-line);
    background: var(--danger-bg);
  }

  .row-main {
    flex: 1;
    min-width: 0;
  }

  .hd {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }

  .nm {
    font-size: var(--fs-body);
    font-weight: var(--fw-strong);
  }

  .bdg {
    font-size: var(--fs-meta);
    font-weight: normal;
    color: var(--text-4);
    border: 1px solid var(--border);
    padding: 0 var(--sp-1);
    border-radius: var(--r-sm);
  }

  .url {
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-4);
    margin-top: var(--sp-1);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .meta {
    margin-left: auto;
    flex: none;
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    color: var(--text-4);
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
    font-size: var(--fs-meta);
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
    font-size: var(--fs-meta);
    color: var(--text-3);
    line-height: 1.7;
  }

  .warn b {
    color: var(--danger);
  }

  .subs-page :global(.del) {
    flex: none;
    color: var(--text-4);
  }

  .addform {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
    border: 1px solid var(--border);
    border-radius: var(--r-item);
    background: var(--pane);
    padding: var(--sp-3);
  }

  .field {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  .lbl {
    font-size: var(--fs-label);
    color: var(--text-3);
  }

  .hint {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .err-text {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--danger);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
    gap: var(--sp-2);
  }
</style>
