<script lang="ts">
  /**
   * 甘特图的悬浮提示浮层 —— **全图就这一个**。
   *
   * 谁把文案塞进来：`ScheduleTrack.svelte` 的 `pointerover` 委托（从 `data-tip` 读）。
   * 所以这个组件只管**画**，不认识任何闹钟类型。
   *
   * ⚠️ `position: fixed` 是必须的，不是随便挑的：
   *    轨道 `.track` 是 `overflow: hidden`（端点上的点要裁一半），
   *    浮层若是 `absolute` 就会被那一层裁掉 —— 表头第一行上 hover 什么都看不见，
   *    而**其它行都正常**，这种"只有一行有 bug"最难查。
   *
   * ⚠️ `pointer-events: none`：浮层不能自己接鼠标。
   *    否则鼠标移到浮层上，底下那个点的 `pointerover` 就断了，提示会闪。
   */
  import { tip } from "./hover-tip.svelte";
</script>

{#if tip.text}
  <div
    class="tip"
    class:below={tip.below}
    style="left: {tip.x}px; top: {tip.y}px"
    role="tooltip"
  >
    {tip.text}
  </div>
{/if}

<style>
  .tip {
    position: fixed;
    z-index: 60;
    /* 锚点上方 8px：`translate(-50%)` 让浮层以锚点为中心对齐 */
    transform: translate(-50%, calc(-100% - var(--sp-1)));
    background: var(--foreground);
    color: var(--background);
    font-size: var(--fs-label);
    line-height: 1.5;
    padding: var(--sp-1) var(--sp-2);
    border-radius: var(--r-sm);
    box-shadow: var(--shadow-pop);
    white-space: nowrap;
    pointer-events: none;
  }
  /* 贴着视口顶部时翻到下方（`ScheduleTrack` 量的 `below`） */
  .tip.below {
    transform: translate(-50%, var(--sp-1));
  }
</style>
