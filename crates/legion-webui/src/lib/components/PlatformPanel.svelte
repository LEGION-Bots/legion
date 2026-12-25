<script lang="ts">
  /**
   * ⭐ **平台模块的统一外壳**（v9 规范 §2）。
   *
   * ## 判据：外壳统一，内容自由
   *
   * 六个模块（待办 / 日程 / 资料库 / 定时任务 / MCP / Skills）共用这个骨架 ——
   * 用户换一个模块时，**不用重新学一遍标题和操作在哪**。
   *
   * ## ⚠️ 只有两条硬约束给内容区
   *
   * 1. **左内边距 18px**（跟标题文字对齐）
   * 2. **自己滚动**，标题栏不滚
   *
   * 其余（分组 / 列表 / 卡片 / 看板）各模块自由。
   *
   * ## ⚠️ 不要再套一层卡片
   *
   * `stage` 本身已经是一张浮起的 card（`--shadow-card`），
   * 再套一层会变成「卡中卡」，视觉上塌。
   *
   * ## ⚠️ 标题栏高度必须 = 聊天头（42px）
   *
   * 跟聊天态一致，切换时视觉不跳。
   */
  import type { Snippet } from "svelte";
  import { t } from "$lib/i18n/index.svelte";

  interface Props {
    /** 标题 —— ⭐ 用**第一人称**（「我的待办」）：廉价但有效的归属暗示 */
    title: string;
    /**
     * 标题**左边**的可选按钮（#1568）—— 比如待办的窄屏「列表导航」汉堡。
     * ⚠️ 只留给「占位很小、属于壳」的导航按钮；筛选/新建这类操作仍归 `actions`（右侧）。
     */
    leading?: Snippet;
    /** 标题栏右侧的操作区（通常是筛选 + 主按钮） */
    actions?: Snippet;
    /** 内容区 */
    children: Snippet;
  }

  let { title, leading, actions, children }: Props = $props();
</script>

<div class="panel">
  <div class="panel-head">
    {#if leading}{@render leading()}{/if}
    <h2>{title}</h2>
    <span class="sp"></span>
    {#if actions}{@render actions()}{/if}
  </div>
  <div class="panel-body">
    {@render children()}
  </div>
</div>

<style>
  .panel {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    /* ⚠️ 不加背景/阴影 —— stage 已经是浮起的 card，套了会塌 */
  }

  .panel-head {
    height: var(--h-chathead);
    flex: 0 0 var(--h-chathead);
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 18px;
    border-bottom: 1px solid var(--border-soft);
  }

  .panel-head h2 {
    font-size: var(--fs-title);
    font-weight: var(--fw-strong);
    color: var(--text-1);
  }

  .sp {
    flex: 1;
  }

  .panel-body {
    flex: 1;
    min-height: 0;
    /*
     * ⚠️ `min-width: 0` 不能省（P9）——`.panel-body` 是 flex 项，默认 `min-width: auto`
     *    会把内容的 min-content 往上顶到 `Sidebar.Inset`（也是 min-width:auto），
     *    一旦内容里有个不折行的长串，整块面板就会比窗口宽（白板右栏因此被裁）。
     */
    min-width: 0;
    /* ⚠️ 内容自己滚，标题栏不滚 */
    overflow: hidden;
    /**
     * ⭐ **必须是 flex 容器** —— 否则模块内部的 `flex: 1` 全部失效，
     * 内容区只按自身内容高度长，底部留一大片空白（实测踩过：面板 817px、内容只有 388px）。
     *
     * 约定：模块的内容根元素给 `flex: 1; min-height: 0`，就能撑满。
     */
    display: flex;
    flex-direction: column;
  }
</style>
