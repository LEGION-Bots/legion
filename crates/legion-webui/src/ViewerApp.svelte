<script lang="ts">
  /**
   * ⭐ **外部 viewer 的入口** —— 由 `local_server` 供的页面。
   *
   * ## 跟 `App.svelte` 什么关系
   *
   * | | `App.svelte` | `ViewerApp.svelte` |
   * |---|---|---|
   * | 谁打开 | Tauri 主窗口（用户点开的 legion） | **外部浏览器 `--app` 窗口** |
   * | 显示什么 | 侧栏 + 聊天 + 工作台 + 设置 | ⭐ **只有文档** |
   * | 数据从哪 | IPC（`tauri-adapter`） | HTTP（`http-adapter`） |
   *
   * 判据：**外部窗口里不该出现侧栏、聊天框、"新建会话"** ——
   * 用户要的是"看这份文档"，多一个 chrome 都是噪音。
   *
   * ## 怎么知道要显示哪份文档
   *
   * URL：`/view?file=<绝对路径>&token=<一次性>`
   * server 已经保证：PDF 的那个 `file` 是**副本**（原件不可能被改）。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import DocViewer from "$lib/components/DocViewer.svelte";
  import MarkdownView from "$lib/components/MarkdownView.svelte";

  const params = new URLSearchParams(window.location.search);
  const file = params.get("file") ?? "";

  onMount(() => {
    if (file) void documentStore.loadExternal(file);
  });
</script>

<main class="viewer-root">
  {#if !file}
    <p class="v-msg">{t().viewer.missingFile}</p>
  {:else if documentStore.info?.kind === "md"}
    {#if documentStore.markdown !== null}
      <MarkdownView source={documentStore.markdown} />
    {:else}
      <p class="v-msg">{t().viewer.loading}</p>
    {/if}
  {:else if documentStore.visible}
    <DocViewer />
  {:else if documentStore.status}
    <p class="v-msg" class:bad={documentStore.status.error}>
      {documentStore.status.text}
    </p>
  {:else}
    <p class="v-msg">{t().viewer.loading}</p>
  {/if}
</main>

<style>
  /* 前缀 v- 避免撞车；颜色走 token */
  .viewer-root {
    min-height: 100vh;
    background: var(--surface-base);
    overflow-y: auto;
  }

  .v-msg {
    padding: 40px;
    text-align: center;
    color: var(--text-secondary);
    font-size: 14px;
  }
  .v-msg.bad {
    color: var(--danger);
  }
</style>
