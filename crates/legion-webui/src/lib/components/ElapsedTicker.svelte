<script lang="ts">
  /**
   * 折叠条右侧那个**会走的**耗时（#266）。
   *
   * 两种数据来源，一条显示路径：
   *
   * | 什么时候 | `fallbackMs` | 行为 |
   * |---|---|---|
   * | 轮次已结束（done / error） | 有值 | 直接显示，**不起定时器** |
   * | 正在跑 | `undefined` + 有 `startedAt` | 每 1s 算一次 `now - startedAt` |
   * | 不知道起点（中途重连 / 历史） | 都 `undefined` | **不显示**（不编 0） |
   *
   * ## ⚠️ 为什么是独立组件（不是塞进 ChatMessage）
   *
   * `$state` 更新会让**组件级**重渲染。如果 `now` 放在 `ChatMessage` 里，
   * 每秒整条消息（含 markdown 正文 + 几十条 trace 事件）都要重跑一遍 ——
   * 一条长回复就能感到卡。
   *
   * 拆出来 ⇒ 只有这个 `<span>` 重算。
   *
   * ## ⚠️ 为什么 1s 不是 100ms
   *
   * 煊 2026-11-09 定的：1s 够了。10 次/秒对「看着舒服」没有实质提升，
   * 但对长列表是实打实的成本。
   *
   * ## ⚠️ 为什么不自己 import store
   *
   * store 是**工厂函数**（`createChatStore`），没有模块级单例。
   * 而且组件不碰全局状态更好测 —— `startedAt` 传进来就行。
   */
  import { onDestroy } from "svelte";
  import { formatToolElapsed } from "$lib/chat/trace";

  let {
    /** 这一轮开始于什么时候（`performance.now()` 基准）；不知道就 `undefined` */
    startedAt,
    /** 已结束的轮次带着的耗时；执行中是 `undefined` */
    fallbackMs,
  }: {
    startedAt?: number;
    fallbackMs?: number;
  } = $props();

  /** 当前要显示的毫秒数。`undefined` = 不知道 ⇒ 什么都不画 */
  let ms = $state<number | undefined>(undefined);
  /** 这一轮是不是还在跑（决定亮一点还是常规色） */
  let live = $state(false);

  let timer: ReturnType<typeof setInterval> | undefined;

  function stop() {
    if (timer !== undefined) {
      clearInterval(timer);
      timer = undefined;
    }
  }

  /*
   * `$effect` 每次依赖变化都重跑 ⇒ 必须自己清旧的定时器。
   * 返回的 cleanup 会在组件卸载时被调用，**两条路都要干净**。
   */
  $effect(() => {
    stop();

    // ① 轮次已结束：直接用终值，不起定时器
    if (fallbackMs !== undefined) {
      ms = fallbackMs;
      live = false;
      return stop;
    }

    // ② 正在跑，但不知道起点 ⇒ 不编数
    if (startedAt === undefined) {
      ms = undefined;
      live = false;
      return stop;
    }

    live = true;
    // ⭐ 立刻给第一个值 —— 让用户一眼看到「计时开始了」，
    //    而不是空着等满 1 秒
    ms = performance.now() - startedAt;
    timer = setInterval(() => {
      ms = performance.now() - startedAt;
    }, 1000);

    return stop;
  });

  // 组件卸载时也清一次（`$effect` 的 cleanup 通常已经覆盖，双保险）
  onDestroy(stop);
</script>

{#if ms !== undefined}
  <span class="elapsed" class:live>{formatToolElapsed(ms)}</span>
{/if}

<style>
  .elapsed {
    /* 等宽数字：`54.4s` → `55.0s` 不会因字宽变化而左右抖 */
    font-variant-numeric: tabular-nums;
    /* 颜色走 token，跟 meta 区其他信息一致 */
    color: var(--text-4);
  }
  /* 执行中稍亮一点，暗示「这个数在动」 */
  .elapsed.live {
    color: var(--text-3);
  }
</style>
