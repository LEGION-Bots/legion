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
   *
   * ## 怎么知道用哪个组件
   *
   * ⭐ **不再自己 `if (kind === "md")`** —— 走 `viewerFor(id)`（#918 第 2 步）。
   * 判据在 Rust 的那张表，组件在前端的那张表，这里只负责「查一下、渲染」。
   * 以前这里写死 `kind === "md"`，Rust 那边一改值（`md` → `markdown`）就是静默错。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import { viewerFor } from "$lib/document/viewer-registry";

  const params = new URLSearchParams(window.location.search);
  const file = params.get("file") ?? "";

  /**
   * 这一档的注册项。`null` = **这张表里还没有它**（不是「文件看不了」）。
   *
   * ⚠️ `$derived` 而不是模板里现调：`props()` 每次读 store，模板里直接调
   * 拿不到响应性（store 变了不会重渲）。
   */
  const entry = $derived(
    documentStore.info ? viewerFor(documentStore.info.kind) : null,
  );
  const ViewerComp = $derived(entry?.component ?? null);
  // ⚠️ 外部窗口是**整页独占** ⇒ docked = false（覆盖层形态）
  const viewerProps = $derived(entry?.props(false) ?? {});
  const ready = $derived(entry?.ready() ?? false);

  onMount(() => {
    // ⚠️ 两个参数都是 `file`，这是**对的**、不是手滑：
    // 外部窗口这条路上，URL 里那份**就是服务端开好的副本**
    // （`serve_view` 保证 —— dev 走跳板页、打包版走 302，两条都验过）。
    // 原件路径服务端没告诉这个页面，所以「来源」也只能显示副本。
    if (file) void documentStore.loadExternal(file, file);
  });
</script>

<main class="viewer-root">
  {#if !file}
    <p class="v-msg">{t().viewer.missingFile}</p>
  {:else if !documentStore.info}
    {#if documentStore.status}
      <p class="v-msg" class:bad={documentStore.status.error}>
        {documentStore.status.text}
      </p>
    {:else}
      <p class="v-msg">{t().viewer.loading}</p>
    {/if}
  {:else if !ViewerComp}
    <!--
      这一档还没接组件（`PENDING_VIEWERS` 里）。
      ⚠️ 说真话：不是「文件坏了」，是「这个窗口里暂时看不了」。
      外部窗口只有 HTTP，`openWithDefault` 那个 IPC 这里没有 ——
      所以这一版**不给**「用系统程序打开」的按钮（给了也是假的）。
    -->
    <p class="v-msg">{t().viewer.unsupported}</p>
  {:else if !ready}
    <p class="v-msg">{t().viewer.loading}</p>
  {:else}
    <ViewerComp {...viewerProps} />
  {/if}
</main>

<style>
  /* 前缀 v- 避免撞车；颜色走 token */
  .viewer-root {
    min-height: 100vh;
    background: var(--app-bg);
    overflow-y: auto;
  }

  .v-msg {
    padding: 40px;
    text-align: center;
    color: var(--text-2);
    font-size: 14px;
  }
  .v-msg.bad {
    color: var(--danger);
  }
</style>
