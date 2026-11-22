<script lang="ts">
  /**
   * ⭐ **启动台** —— 右栏 tab 里的「新标签页」（#239 第二步）。
   *
   * ## 它是**两个状态**共用的同一个画面
   *
   * | 状态 | 谁画的 |
   * |---|---|
   * | 0 个 tab | `DockPane` 的分派（`{#if activeApp}` 的 else 分支） |
   * | 1 个 blank tab | 同上 |
   *
   * ⚠️ 两者**必须**是同一个组件、同一份布局：
   * 「关光所有 tab」和「点 ＋ 开一个新标签页」落到同一个画面，
   * 是浏览器新标签页那套一致性的直接后果。把它俩画成两个样子，
   * 人会以为「关光 = 出错了」。
   *
   * ## 数据从哪来
   *
   * `apps` 是**目录**（`wb.workbenches`），不是「候选」——
   * 启动台要展示「能开什么」，而同一个 app 开两个 tab 是合法的，
   * 所以这里**不过滤已开的**（那套过滤是 `openCandidates`，属于另一个场景）。
   *
   * ## 为什么没有「侧载 / 已装 MCP」分组
   *
   * 煊 2026-11-22 砍的：侧载暂不设计、应用管理归将来的 app hub。
   * 本步只有**一个平铺网格** —— 别顺手把分组加回来。
   */
  import type { Workbench } from "$lib/workbench/model";
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";

  interface Props {
    /** 应用目录（`wb.workbenches`） */
    apps: Workbench[];
    /** 人点了一个 app ⇒ 当前 tab 就地变身 */
    onPick: (appId: string) => void;
  }

  let { apps, onPick }: Props = $props();
</script>

<div class="lp" data-testid="dock-launchpad">
  <h3 class="lp-title">{t().dock.launchTitle}</h3>

  {#if apps.length === 0}
    <p class="lp-empty">{t().dock.launchEmpty}</p>
  {:else}
    <ul class="lp-grid">
      {#each apps as app (app.id)}
        <li>
          <!--
            ⚠️ 走 `Button` 基元，不用裸 `<button>` —— `check:tokens` 的
               裸元素闸门会打回（基线制，新增即红）。
          -->
          <Button
            variant="ghost"
            class="lp-card"
            onclick={() => onPick(app.id)}
            data-app={app.id}
          >
            <span class="lp-badge" aria-hidden="true">{app.badge}</span>
            <span class="lp-meta">
              <span class="lp-name">{app.name}</span>
              <span class="lp-src">{app.src}</span>
            </span>
          </Button>
        </li>
      {/each}
    </ul>
  {/if}
</div>

<style>
  .lp {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: var(--sp-4);
  }

  .lp-title {
    margin: 0 0 var(--sp-3);
    font-size: var(--fs-title);
    font-weight: var(--fw-strong);
    color: var(--text-1);
  }

  .lp-empty {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .lp-grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(190px, 1fr));
    gap: var(--sp-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  /*
   * ⚠️ `justify-content` / `height` 是在**覆盖 Button 基元**的 `justify-center`
   *   和默认高度。scoped 选择器优先级高于基元的 utility class（跟 `ChatPane`
   *   的 `.ch-btn` 同一条实践，那里是实测过像素的）。改这段之前先在浏览器里看。
   */
  .lp :global(.lp-card) {
    width: 100%;
    height: auto;
    justify-content: flex-start;
    gap: var(--sp-2);
    padding: var(--sp-2);
    text-align: start;
    border: 1px solid var(--border-soft);
    white-space: normal;
  }

  .lp-badge {
    flex: 0 0 auto;
    display: grid;
    place-items: center;
    width: var(--sp-6);
    height: var(--sp-6);
    font-size: var(--fs-meta);
    font-weight: var(--fw-strong);
    color: var(--text-2);
    background: var(--sunken);
    border-radius: var(--radius-sm);
  }

  .lp-meta {
    display: flex;
    flex-direction: column;
    min-width: 0;
    gap: var(--sp-hair);
  }

  .lp-name {
    font-size: var(--fs-name);
    font-weight: var(--fw-medium);
    color: var(--text-1);
  }

  .lp-src {
    font-size: var(--fs-label);
    color: var(--text-5);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
