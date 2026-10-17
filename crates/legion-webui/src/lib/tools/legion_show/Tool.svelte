<script lang="ts">
  /**
   * `legion_show` 的 Tool 组件。
   *
   * ## 它的两个槽
   *
   * | 槽 | 内容 | 为什么归这里 |
   * |---|---|---|
   * | `setting` | 默认文档路径（将来可能有"打开时是否复制副本"之类） | 这是**配置** |
   * | `debugPanel` | 路径输入 + 「打开文档」 | 这是**操作** |
   *
   * ⚠️ 这条**跟 agent 调 `legion_show({path})` 走同一个
   *    `legion_core::document::show`**：一律开副本、原件永不被改。
   *    两个入口，一个实现。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import type { ToolDescriptor } from "$lib/ipc/contract";
  import ToolCard from "../ToolCard.svelte";

  let { tool, onDone }: { tool: ToolDescriptor; onDone: () => void } = $props();

  /** 默认要打开的路径（记在 localStorage 太早：先把默认值给出来） */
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

<ToolCard {tool} {onDone}>
  {#snippet setting()}
    <!--
      ⚠️ 这里目前**没有真正的配置项** —— 放一句说明是诚实的：
          "打开时一律用副本" 是**规则**，不是可配项（2026-10-17 煊定）。
          等真出现可配的东西（比如默认缩放）再加控件。
    -->
    <div class="sh-rule">{t().settings.showCopyRule}</div>
  {/snippet}

  {#snippet debugPanel()}
    <input
      class="sh-input"
      bind:value={path}
      placeholder={t().settings.docPathPlaceholder}
      onkeydown={(e) => e.key === "Enter" && open()}
    />
    <button class="sh-btn" data-testid="open-doc" onclick={open} disabled={busy}>
      ▶ {t().settings.openDoc}
    </button>
    <span class="sh-hint" class:err={msg?.error}>
      {msg?.text ??
        (documentStore.editing ? `editing → ${documentStore.editing}` : t().settings.showHint)}
    </span>
  {/snippet}
</ToolCard>

<style>
  .sh-rule {
    font-size: var(--fs-meta);
    color: var(--text-4);
    line-height: 1.5;
  }
  .sh-input {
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
  .sh-input::placeholder {
    color: var(--text-4);
  }
  .sh-btn {
    padding: 5px 12px;
    border: 1px solid var(--border-strong);
    border-radius: var(--r-sm);
    background: var(--pane);
    color: var(--text-1);
    font-size: var(--fs-meta);
    cursor: pointer;
    font-family: inherit;
  }
  .sh-btn:hover {
    background: var(--hover);
  }
  .sh-btn:disabled {
    opacity: 0.55;
    cursor: default;
  }
  .sh-hint {
    font-size: var(--fs-meta);
    color: var(--text-4);
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .sh-hint.err {
    color: var(--danger);
  }
</style>
