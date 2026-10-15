<script lang="ts">
  import type { Snippet } from "svelte";

  /**
   * 外壳 —— 只负责「窗口 chrome + 四栏容器」。
   *
   * 内容（rail / sessions / chat / workbench）由 App.svelte 组装后从 children 进来。
   * 这样布局归布局、组装归组装。
   */
  let { children }: { children: Snippet } = $props();
</script>

<div class="app">
  <!-- 标题栏（macOS 交通灯 + 应用名） -->
  <div class="titlebar">
    <div class="lights"><i></i><i></i><i></i></div>
    <div class="app-title">legion</div>
  </div>

  <div class="app-body">
    {@render children()}
  </div>
</div>

<style>
  .app {
    height: 100%;
    background: var(--app-bg);
    overflow: hidden;
    display: flex;
    flex-direction: column;
  }

  .titlebar {
    height: var(--h-titlebar);
    flex: 0 0 var(--h-titlebar);
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 0 14px;
  }

  .lights {
    display: flex;
    gap: 8px;
  }

  .lights i {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    display: block;
  }

  .lights i:nth-child(1) {
    background: var(--mac-red);
  }
  .lights i:nth-child(2) {
    background: var(--mac-yellow);
  }
  .lights i:nth-child(3) {
    background: var(--mac-green);
  }

  .app-title {
    font-size: var(--fs-title);
    color: var(--text-4);
    letter-spacing: 0.4px;
  }

  .app-body {
    flex: 1;
    min-height: 0;
    display: flex;
    gap: var(--gap-app);
    padding: 0 var(--pad-app) var(--pad-app);
  }

  /* 面板统一外观 —— 用 :global 让子组件也吃到 */
  .app-body :global(.pane) {
    background: var(--pane);
    border: 1px solid var(--border);
    border-radius: var(--r-pane);
  }
</style>
