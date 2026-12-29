<script lang="ts">
  /**
   * ⭐ MCP App 住户的**宿主状态页**（loading / empty / error）—— #1627。
   *
   * ## 为什么是**全屏**的
   *
   * 这三种时刻 iframe 里**什么都没有**（连不上 server / 工具回了 isError / 根本没数据）。
   * 以前只在上角浮一条「连接中…」小字 —— 快的时候看不见，慢了也没存在感，
   * 真机反馈原话：「整片灰，没画布、没 loading、没报错，等 10s 不变」。
   * 煊的口径：**学浏览器** —— 整片区域盖一层（大 spinner + 一句话）。
   *
   * ⚠️ 必须 `position: absolute; inset: 0`**盖在** `.rs-view` 上：不能进文档流 ——
   *    iframe 被挤走会让 `sync()` 这一帧的握手白做（同 CastApp 的 loading 遮罩）。
   *
   * ⚠️ 三种状态共用同一套版式（居中一列：图标 → 标题 → 说明），照 CastApp 的
   *    状态页形状（icon 56px 圆 → 标题 → 详情）—— 投屏 app 和 MCP app 在右栏里
   *    不该是两套「坏了 / 没内容」的样子。
   */
  import type { Component } from "svelte";
  import TriangleAlert from "@lucide/svelte/icons/triangle-alert";
  import { Button } from "$lib/components/ui/button/index.js";
  import { t } from "$lib/i18n/index.svelte";

  interface Props {
    /** loading = 连 server → 读 ui:// → 握手 → 首次喂数据；empty = 没数据；error = 出错了 */
    phase: "loading" | "empty" | "error";
    /** app 的显示名（「正在加载 Excalidraw…」用它） */
    name: string;
    /** 没有 icon / iconUrl 时的降级角标（MCP app 首字） */
    badge?: string;
    icon?: Component;
    /** ⭐ 外部 MCP App 的图片图标 URL（没有就退 icon / badge） */
    iconUrl?: string;
    /** 空态：入口工具名（告诉人让伙伴调哪个） */
    tool?: string;
    /** error：原话（不吞细节） */
    message?: string;
    /**
     * ⭐ 「帮帮我」按钮的回调（#1659）—— 空态 / 错误态才有，点了由宿主拼一条
     * `chat/send` 发给当前会话的伙伴（拼法在 `lib/workbench/app-help.ts`）。
     *
     * `undefined` = 不画按钮（loading 态不该有；只读渲染 / 测试也走这条）。
     */
    onHelp?: () => void;
    /**
     * ⭐ 错误页的「重试」回调（2026-12-29）—— `undefined` = 不画这个按钮。
     *
     * MCP app 没有这条（「帮帮我」才是它的出口），文档 app 走这条：
     * 重读同一份 = `DocApp` 的 `retryDoc`。形状照投屏 app 的错误页
     * （标题 → 原话 → 重试 → 脚注）。
     */
    onRetry?: () => void;
    /** 重试下面那行脚注（只在 `onRetry` 给了时才画）—— 重试也不行时的退路。 */
    retryHint?: string;
  }

  let { phase, name, badge, icon, iconUrl, tool, message, onHelp, onRetry, retryHint }: Props =
    $props();
</script>

<div
  class="rst"
  class:rst-error={phase === "error"}
  data-testid={`dock-resident-${phase}`}
  role={phase === "error" ? "alert" : "status"}
>
  {#if phase === "loading"}
    <div class="rst-spinner" aria-hidden="true"></div>
    <p class="rst-detail">{t().dock.appLoading(name)}</p>
  {:else if phase === "empty"}
    <div class="rst-badge" aria-hidden="true">
      {#if icon}
        {@const Icon = icon}
        <Icon class="size-[22px]" />
      {:else if iconUrl}
        <img class="rst-img" src={iconUrl} alt="" referrerpolicy="no-referrer" />
      {:else}
        <span class="rst-glyph">{badge ?? "·"}</span>
      {/if}
    </div>
    <p class="rst-title">{t().dock.appEmptyTitle(name)}</p>
    <p class="rst-detail">{t().dock.appEmptyDetail(tool ?? name)}</p>
  {:else}
    <div class="rst-badge rst-badge-danger" aria-hidden="true">
      <TriangleAlert class="size-[22px]" />
    </div>
    <p class="rst-title">{t().dock.appErrorTitle(name)}</p>
    <p class="rst-detail rst-msg">{message}</p>
  {/if}

  {#if phase === "error" && onRetry}
    <Button size="sm" data-testid="dock-resident-retry" onclick={onRetry}>
      {t().dock.appRetry}
    </Button>
    {#if retryHint}
      <p class="rst-foot">{retryHint}</p>
    {/if}
  {/if}

  <!--
    ⭐ 「帮帮我」—— 只给空态 / 错误态（loading 时还不知道发生了什么，没有可转给伙伴的事）。
    ⚠️ 按钮在**宿主这侧**：不能让 App 自己发 `ui/message`（不可信方伪造用户轮次，#1640）。
  -->
  {#if phase !== "loading" && onHelp}
    <Button size="sm" data-testid="dock-resident-help" onclick={onHelp}>
      {t().dock.appHelp}
    </Button>
  {/if}
</div>

<style>
  .rst {
    position: absolute;
    inset: 0;
    z-index: 2;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--sp-3);
    padding: var(--sp-5);
    /* ⚠️ 不透明：半透明会透出还没出帧的 iframe（一片灰），比空态更糟 */
    background: var(--pane);
    text-align: center;
  }

  .rst-spinner {
    width: 56px;
    height: 56px;
    flex: none;
    border-radius: 50%;
    border: 4px solid var(--border);
    border-top-color: var(--primary);
    animation: rst-spin 0.9s linear infinite;
  }

  @keyframes rst-spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .rst-spinner {
      animation: none;
    }
  }

  .rst-badge {
    width: 56px;
    height: 56px;
    flex: none;
    display: grid;
    place-items: center;
    margin-bottom: var(--sp-1);
    border-radius: 50%;
    color: var(--text-3);
    background: var(--sunken-2);
    border: 1px solid var(--border);
  }

  .rst-badge-danger {
    color: var(--danger);
    background: var(--danger-bg);
    border-color: var(--danger-line);
  }

  .rst-glyph {
    font-size: 22px;
    font-weight: var(--fw-strong);
    line-height: 1;
  }

  .rst-img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: contain;
    border-radius: inherit;
  }

  .rst-title {
    margin: 0;
    font-size: var(--fs-title);
    font-weight: var(--fw-strong);
    letter-spacing: 0.01em;
    color: var(--text-1);
  }

  .rst-detail {
    margin: 0;
    max-width: 46ch;
    font-size: var(--fs-meta);
    line-height: 1.65;
    color: var(--text-3);
  }

  /* error 的原话可能很长（server 的 -32602 原文）—— 限高 + 可滚 + 可选中复制 */
  .rst-msg {
    max-height: 7.4em;
    overflow-y: auto;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
  }

  /* 重试下面那行脚注（同投屏 app 错误页的 .cast-state-foot 一档） */
  .rst-foot {
    margin: 0;
    font-size: 11px;
    color: var(--text-5);
  }
</style>
