<script lang="ts">
  /**
   * ⭐ **3D 模型 viewer**（`model` 档，2026-12-19，issue #1616）—— 只收 `.glb`。
   *
   * ## 它是什么
   *
   * 一份 `.glb` 字节 → three.js 场景（`$lib/document/model-scene`）→ 一块 canvas。
   * 自带工具条：网格 / 坐标轴 / 重置视角；鼠标 + 键盘都能导航。
   *
   * 组件这一层只做四件事：**挂载 / 卸载 / 失败降级 / 工具条按钮** ——
   * three 的脏活全在 `model-scene.ts`（那里有设计理由与尺寸口径）。
   *
   * ## ⚠️ 为什么失败要复用 `UnsupportedView`
   *
   * 「格式支持但这一份解析不了」跟 docx / pptx 是同一件事（见 DocxView 文件头）：
   * 空容器会让用户以为 legion 坏了。`UnsupportedView` 已经解决了「说清原因 +
   * 用系统程序打开」这个出口，`reason` 就传解析错误原文（three 的报错不翻译）。
   *
   * ⚠️ 跟 DocxView 一样：**暂存容器不能藏在 `{#if}` 里** —— 否则失败一次之后
   * `hostEl` 变成 null，$effect 第一句 `if (!el)` 就 return，换一份好文件也永远
   * 不会渲染。这里用 `is-hidden`（`display:none`）把舞台藏着但不拆掉。
   *
   * ## ⚠️ three 是动态 import 的
   *
   * `import("$lib/document/model-scene")` 写在 $effect 里 —— 只有真打开一份 3D 模型才
   * 加载 three（~700KB 的 JS）。开 PDF / 图片的人不该为它付启动成本，SSR / 测试里
   * 也不会把 three 拉进来。
   */
  import { untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Axis3d, Grid3x3, RotateCcw } from "@lucide/svelte";
  import UnsupportedView from "$lib/components/UnsupportedView.svelte";
  import type { ModelScene } from "$lib/document/model-scene";

  let {
    bytes,
    path = "",
    docked = false,
  }: { bytes: ArrayBuffer | null; path?: string; docked?: boolean } = $props();

  /** canvas 被 `model-scene` append 进来的宿主。 */
  let hostEl = $state<HTMLDivElement | null>(null);
  /** 挂好的场景把手（没挂上 / 已卸载 = null）。 */
  let scene = $state<ModelScene | null>(null);
  /** 还在解析 / 初始化 —— 显示「正在加载模型…」。 */
  let loading = $state(true);
  /** 解析失败的原始原因；非空 ⇒ 整块换成 `UnsupportedView`。 */
  let failed = $state<string | null>(null);
  /** 工具条两个开关的状态（重挂一份模型时按当前状态恢复）。 */
  let gridOn = $state(true);
  let axesOn = $state(true);

  /**
   * 渲染序号 —— 丢掉「上一份模型迟到的结果」（同 DocxView 的 seq）。
   * ⚠️ 光靠 cleanup 不够：`await` 期间依赖可能已经变了，回来时必须自己认领。
   */
  let seq = 0;

  $effect(() => {
    const el = hostEl;
    const buf = bytes;
    if (!el || !buf) return;

    const my = ++seq;
    loading = true;
    failed = null;

    let handle: ModelScene | null = null;
    void (async () => {
      try {
        const { mountModelScene } = await import("$lib/document/model-scene");
        handle = await mountModelScene(el, buf);
        if (my !== seq) {
          // 过期的那次：自己收掉，别往已经换了内容的舞台上写
          handle.dispose();
          return;
        }
        scene = handle;
        handle.setGrid(untrack(() => gridOn));
        handle.setAxes(untrack(() => axesOn));
        loading = false;
      } catch (e) {
        if (my !== seq) return;
        loading = false;
        failed = e instanceof Error ? e.message : String(e);
      }
    })();

    return () => {
      if (handle) {
        handle.dispose();
        handle = null;
      }
      scene = null;
    };
  });

  function toggleGrid(): void {
    gridOn = !gridOn;
    scene?.setGrid(gridOn);
  }

  function toggleAxes(): void {
    axesOn = !axesOn;
    scene?.setAxes(axesOn);
  }

  function resetView(): void {
    scene?.resetView();
  }
</script>

<div class="wrap" data-testid="model-view">
  <div class="stage" class:is-hidden={!!failed} bind:this={hostEl} title={t().modelViewer.navHint}>
    <div class="bar">
      <Button
        variant="ghost"
        size="icon-sm"
        aria-pressed={gridOn}
        aria-label={t().modelViewer.grid}
        title={t().modelViewer.grid}
        data-testid="model-toggle-grid"
        onclick={toggleGrid}
      >
        <Grid3x3 />
      </Button>
      <Button
        variant="ghost"
        size="icon-sm"
        aria-pressed={axesOn}
        aria-label={t().modelViewer.axes}
        title={t().modelViewer.axes}
        data-testid="model-toggle-axes"
        onclick={toggleAxes}
      >
        <Axis3d />
      </Button>
      <Button
        variant="ghost"
        size="icon-sm"
        aria-label={t().modelViewer.resetView}
        title={t().modelViewer.resetView}
        data-testid="model-reset-view"
        onclick={resetView}
      >
        <RotateCcw />
      </Button>
    </div>

    {#if loading}
      <p class="hint" data-testid="model-loading">{t().modelViewer.loading}</p>
    {/if}
  </div>

  {#if failed}
    <UnsupportedView {docked} {path} reason={failed} />
  {/if}
</div>

<style>
  .wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: hidden;
    /* 跟 PDF / docx 同一个台面色（比纸暗一档）—— 3D 场景透明底浮在它上面 */
    background: var(--doc-bg);
  }

  /* 解析失败时藏起来但**留在 DOM 里**（理由见文件头） */
  .stage.is-hidden {
    display: none;
  }

  .stage :global(canvas) {
    cursor: grab;
  }

  .stage :global(canvas:active) {
    cursor: grabbing;
  }

  .stage :global(canvas:focus-visible) {
    outline: 2px solid var(--primary);
    outline-offset: -2px;
  }

  .bar {
    position: absolute;
    top: var(--sp-2);
    right: var(--sp-2);
    display: flex;
    gap: var(--sp-1);
    padding: var(--sp-1);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    background: var(--pane);
    z-index: 1;
  }

  /* 开着的开关用品牌色标出来（`aria-pressed` 是事实源，不是另一个 state） */
  .bar :global(button[aria-pressed="true"]) {
    color: var(--primary);
    background: var(--brand-soft);
  }

  .hint {
    position: absolute;
    inset: 0;
    margin: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    color: var(--text-3);
    font-size: var(--fs-meta);
    pointer-events: none;
  }
</style>
