<script lang="ts">
  /**
   * `legion_show` 的 **dev 调试区** —— 打开一份文档。
   *
   * ⚠️ 这条**跟 agent 调 `legion_show({path})` 走同一个
   *    `legion_core::document::show`**：一律开副本、原件永不被改。
   *    两个入口，一个实现。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import DbgRow from "../DbgRow.svelte";

  let { onDone }: { tool: ToolDescriptor; onDone: () => void } = $props();

  let path = $state("/tmp/docviewer-test.pdf");
  let msg = $state<{ text: string; error: boolean } | null>(null);
  let busy = $state(false);

  async function open() {
    const p = path.trim();
    if (!p || busy) return;
    busy = true;
    msg = null;
    try {
      await documentStore.show(p);
      // 打开后关掉设置 —— 让用户直接看到文档
      onDone();
    } catch (e) {
      msg = {
        text: t().settings.docOpenFailed(e instanceof Error ? e.message : String(e)),
        error: true,
      };
    } finally {
      busy = false;
    }
  }
</script>

<DbgRow>
  <input
    class="st-dbg-input"
    bind:value={path}
    placeholder={t().settings.docPathPlaceholder}
    onkeydown={(e) => e.key === "Enter" && open()}
  />
  <button class="st-dbg-btn" data-testid="open-doc" onclick={open} disabled={busy}>
    ▶ {t().settings.openDoc}
  </button>
  <span class="st-dbg-hint" class:err={msg?.error}>
    {msg?.text ?? (documentStore.editing ? `editing → ${documentStore.editing}` : t().settings.showHint)}
  </span>
</DbgRow>

<style>
  .st-dbg-input {
    flex: 1;
    min-width: 220px;
    padding: 5px 9px;
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--pane);
    color: var(--text-1);
    font-family: var(--font-mono, ui-monospace, monospace);
    font-size: var(--fs-meta);
  }
  .st-dbg-input::placeholder {
    color: var(--text-4);
  }
  .st-dbg-btn {
    padding: 5px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-sm);
    background: var(--pane);
    color: var(--text-1);
    font-size: var(--fs-meta);
    cursor: pointer;
    font-family: inherit;
  }
  .st-dbg-btn:hover {
    background: var(--hover);
  }
  .st-dbg-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .st-dbg-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .st-dbg-hint.err {
    color: var(--danger);
  }
</style>
