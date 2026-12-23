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
   * URL：`/doc?file=<绝对路径>&token=<一次性>`
   * server 已经保证：PDF 的那个 `file` 是**副本**（原件不可能被改）。
   *
   * ## 怎么知道用哪个组件
   *
   * ⭐ **不自己判 `kind`** —— 走 `viewerFor(id)`（#918 第 2/3 步）。
   * 判据在 Rust 的那张表，组件 + 取数 + props 在前端的那张表，这里只负责
   * 「问元信息 → 查一下 → 渲染」。
   *
   * ⚠️ 这里**没有** `legion_show` 那条 `showDoc` 命令：外部窗口是「展示结果」的
   * 落点，不是「发起展示」的入口（发起会再开一个新窗口 —— 无限套娃）。
   */
  import { onMount } from "svelte";
  import type { Component } from "svelte";
  import type { ViewerId } from "$lib/ipc/contract";
  import { ipc } from "$lib/ipc";
  import { t } from "$lib/i18n/index.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import { viewerFor } from "$lib/document/viewer-registry";

  const params = new URLSearchParams(window.location.search);
  const file = params.get("file") ?? "";

  /** 这份归哪个 viewer（`docInfo` 给，判据在 Rust）。`null` = 还没问出来。 */
  let kind = $state<ViewerId | null>(null);

  /**
   * 这一档的注册项。`null` = **这张表里还没有它**（不是「文件看不了」）。
   *
   * ⚠️ `$derived` 而不是模板里现调：`props()` 每次读 store，模板里直接调
   * 拿不到响应性（store 变了不会重渲）。
   */
  const entry = $derived(kind ? viewerFor(kind) : null);
  /**
   * ⭐ **组件按需加载**（#1451）：`entry.component` 是 loader（`() => import(...)`），
   * 不是组件本体。
   *
   * ⚠️ 大写开头：Svelte 5 里小写标签会被当成 HTML 元素（不报错，也不画）。
   */
  let loadedComp = $state<Component<any, any, any> | null>(null);
  /** 上面那个组件是给哪一档加载的 —— 换档瞬间不许拿旧组件顶上。 */
  let loadedKind = $state<ViewerId | null>(null);
  const ViewerComp = $derived(
    loadedKind !== null && loadedKind === kind ? loadedComp : null,
  );
  // ⚠️ 外部窗口是**整页独占** ⇒ docked = false（覆盖层形态 / 无 IPC 按钮）
  // 第二个参数：这一份的路径（外部窗口里就是 URL 里那个，服务端已保证是副本）
  const viewerProps = $derived(entry?.props(false, file) ?? {});
  const ready = $derived(entry ? entry.ready() : false);

  /** 这一档的组件：`kind` 一变就重新去加载（动态 import 的模块浏览器自己有缓存）。 */
  $effect(() => {
    const k = kind;
    const e = entry;
    if (!k || !e) {
      loadedComp = null;
      loadedKind = null;
      return;
    }
    let cancelled = false;
    void e
      .component()
      .then((m) => {
        if (cancelled) return;
        loadedComp = m.default;
        loadedKind = k;
      })
      .catch(() => {
        // ⚠️ 组件 chunk 拉不下来时 `ViewerComp` 保持 null ⇒ 走下面的「看不了」告示牌，
        //    不抛到 console（同 `load()` 里那条「不造 unhandled rejection」）。
      });
    return () => {
      cancelled = true;
    };
  });

  onMount(() => {
    // ⚠️ 第二个参数是 `file`，这是**对的**、不是手滑：
    // 外部窗口这条路上，URL 里那份**就是服务端开好的副本**
    // （`serve_view` 保证 —— dev 走跳板页、打包版走 302，两条都验过）。
    // 原件路径服务端没告诉这个页面，所以「来源」也只能显示副本。
    if (file) void load();
  });

  async function load(): Promise<void> {
    try {
      const meta = await ipc.call("docInfo", { path: file });
      kind = meta.kind;
      const v = viewerFor(meta.kind);
      if (v) await documentStore.loadExternal(meta, file, v.load);
    } catch {
      // ⚠️ 吞掉是**对的**：`loadExternal` 已经把原因写进 `documentStore.status`，
      //    而这个页面唯一的报错通道就是它（下面 `{#if documentStore.status}`）。
      //    再抛一次只会在控制台留一条 unhandled rejection。
    }
  }
</script>

<main class="viewer-root">
  {#if !file}
    <p class="v-msg">{t().viewer.missingFile}</p>
  {:else if !kind}
    {#if documentStore.status}
      <p class="v-msg" class:bad={documentStore.status.error}>
        {documentStore.status.text}
      </p>
    {:else}
      <p class="v-msg">{t().viewer.loading}</p>
    {/if}
  {:else if !entry}
    <!--
      表里没有这一档。六档全接了 ⇒ 这是「契约漂了」的告示牌，不是正常路径。
      ⚠️ 说真话：不是「文件坏了」，是「这个窗口里暂时看不了」。
    -->
    <p class="v-msg">{t().viewer.unsupported}</p>
  {:else if !ViewerComp || !ready}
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
    /* ⚠️ viewer 组件按「自己在 flex 容器里」设计的（右栏那个 `.stage`）——
       这里补上同样的上下文，不然 `<img>` 的 `flex: 1` 之类会失效。 */
    display: flex;
    flex-direction: column;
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
