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
  <!--
    ⭐ 标题栏 —— 跟 macOS **原生标题栏融合**（2026-10-16 落地「甲」，同 ides）。

    ## 怎么做的（tauri.conf.json + 这里，两处配合）

    1. 窗口配 `titleBarStyle: "Overlay"` + `hiddenTitle: true`
       ⇒ **原生标题栏那条消失**，红绿灯**浮在 HTML 上**
    2. 这里**不再画假红绿灯**，改成给真红绿灯**留位置**（`.lights-slot`）
       ⇒ 看起来就是"一条自绘标题栏 + 左侧红绿灯"，像网易云

    ⚠️ **为什么不能留着假红绿灯**：v6 设计稿画的那三个 `<i>` 是**设计稿示意**
    （设计稿是纯 HTML，没有真窗口）。落地时**必须二选一**，两份都留 = 双额头。

    ## ⚠️⚠️ 拖动 —— 光有这个属性**不够**（踩过，2026-10-16）

    两件事缺一不可：

    1. 这里带 `data-tauri-drag-region`（**裸值 = self**：只有直接点到标题栏本身才触发；
       子元素除非自己带这个属性，否则不触发 ⇒ 装饰元素设 `pointer-events: none`
       让事件落到标题栏上）
    2. ⭐ **`src-tauri/capabilities/default.json` 里要有 `core:window:allow-start-dragging`**

    ⚠️ 第 2 条是坑：Tauri 2 官方注入的拖拽脚本
    （`tauri/src/window/scripts/drag.js`）调的是 `plugin:window|start_dragging`
    —— **plugin 命令要走权限**，而 `core:window:default` 那 28 条里
    **有 `allow-internal-toggle-maximize`（双击最大化）却没有 `allow-start-dragging`**
    ⇒ **默认权限下拖动被静默拒绝**（不报错，就是不动）。

    （那个 JSON 文件不能写注释，所以这条记在这儿。）

    ⚠️ 已知：**窗口失焦时拖不动**（tauri#4316），上游行为，不是我们的 bug。
  -->
  <div class="titlebar" data-tauri-drag-region>
    <!-- macOS 红绿灯的位置（真红绿灯由窗口 overlay 浮在上面）——
         宽度 = 左边距 20 + 三灯 52 + 一点余量 -->
    <div class="lights-slot" aria-hidden="true"></div>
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
    /* 左边距归 0 —— 红绿灯那条由 `.lights-slot` 精确留位（不靠 padding 凑） */
    padding: 0 14px 0 0;
  }

  /**
   * macOS 红绿灯的**位置占位**（真红绿灯浮在它上面）。
   *
   * 宽度 = `trafficLightPosition.x`(20) + 三灯总宽(12×3 + 8×2 = 52) + 余量(6)。
   * ⚠️ 改 `trafficLightPosition` 时这个宽度要跟着改（两处得对得上）。
   */
  .lights-slot {
    flex: 0 0 78px;
    height: 100%;
    /* 装饰元素不接收事件 ⇒ 点它也落到标题栏上（能拖窗口） */
    pointer-events: none;
  }

  .app-title {
    font-size: var(--fs-title);
    color: var(--text-4);
    letter-spacing: 0.4px;
    /* 同上：点标题也能拖窗口 */
    pointer-events: none;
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
