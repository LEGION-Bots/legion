<script lang="ts">
  /**
   * 时间轴底纹：**天分隔线 + 「今天」那一列的淡底 + 「现在」红线**。
   *
   * ## 为什么单独一个组件
   *
   * 表头和每一行都要画同一套底纹。各写一份的话，天分隔线在表头落在 24.7%、
   * 在行里落在 24.5% —— 差半个像素看不出来，滚到第 20 天就错开一整格。
   * 一处渲染，N 处复用，对齐是构造出来的，不是对出来的。
   *
   * ## 单位是**百分比**，不是像素
   *
   * 轨道宽度随窗口变（今天 = 铺满一屏，未来一月 = 31 × 最小列宽 ⇒ 横向滚），
   * 像素值只能在 `ResizeObserver` 里算；百分比交给浏览器，一行都不用写。
   *
   * ⚠️ 百分比是相对**轨道**（`.track`）的，所以本组件必须
   *    `position: absolute; inset: 0` 铺满轨道，不能包一层 padding 的 div。
   */
  interface Props {
    /** 每天在轨道里的位置与宽度（百分比），`today` 那天会垫一层淡底 */
    blocks: { left: number; width: number; today: boolean }[];
    /** 「现在」的位置（百分比）。`null` = 窗口里没有「现在」，不画线 */
    nowPct: number | null;
    /**
     * 表头那份不要「今天」的整列淡底（表头自己那一格已经有高亮），
     * 但**要**红线 —— 不然红线从表头下面才开始，看着像断了。
     */
    bands?: boolean;
    /**
     * 小时刻度（百分比位置）。只在窄窗口（今日）给 —— 7 天 6 小时一根就成尺子了。
     */
    ticks?: number[];
  }

  let { blocks, nowPct, bands = true, ticks = [] }: Props = $props();
</script>

<div class="grid" aria-hidden="true">
  {#if bands}
    {#each blocks as b, i (i)}
      {#if b.today}
        <div class="todayband" style="left: {b.left}%; width: {b.width}%"></div>
      {/if}
    {/each}
  {/if}

  <!-- 天分隔线：画在**左边界**上（第一天那条贴着轨道左端，视觉上就是外框） -->
  {#each blocks as b, i (i)}
    <div class="sep" style="left: {b.left}%"></div>
  {/each}

  {#if nowPct !== null}
    <div class="nowline" style="left: {nowPct}%"></div>
  {/if}

  <!-- 小时刻度线：虚线，比天分隔线还轻一档（它只是量尺上的刻度） -->
  {#each ticks as t (t)}
    <div class="tick" style="left: {t}%"></div>
  {/each}
</div>

<style>
  .grid {
    position: absolute;
    inset: 0;
    pointer-events: none;
    /* 不拦鼠标：它只是一层读数底纹 */
    z-index: 0;
  }

  .sep {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--border);
    /* 天与天的分界要淡 —— 它是最低一层的信息，别跟点抢注意力 */
    opacity: 0.7;
  }

  .sep:first-of-type {
    opacity: 0;
  }

  /**
   * 「今天」那一列：整列垫一层淡底。
   *
   * 这是甘特图最有用的一件东西 —— 31 天里「我现在站在哪」不用找，
   * 眼睛一扫就有。底色必须是淡到不干扰点的：`--muted` + 0.5 太灰，
   * 用 `--accent`（悬停底）刚好，暗色下也可读。
   */
  .todayband {
    position: absolute;
    top: 0;
    bottom: 0;
    background: var(--accent);
  }

  .nowline {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    background: var(--destructive);
    /* 红线比天分隔线高一档，但仍在点下面（点才是内容） */
    z-index: 1;
  }

  .tick {
    position: absolute;
    top: 0;
    bottom: 0;
    width: 1px;
    /* 虚线比实线轻 —— 它是「量尺」不是「分隔」 */
    background: repeating-linear-gradient(
      to bottom,
      var(--border) 0 3px,
      transparent 3px 7px
    );
  }
</style>
