<script lang="ts">
  /**
   * ⭐ **会表演的 agent 头像** —— 内部把「这个 agent 在不在跑」翻译成 mood。
   *
   * ## 为什么要有这一层（2026-11-12，煊：
   *    「左侧 item 要有动作，然后聊天消息流的头像要有动作」）
   *
   * `AgentAvatar` 是**纯展示**组件：给它 mood 它就演，不给就待命。
   * 但「这个 agent 此刻在不在跑」这件事，两个调用方都得自己算一遍 ——
   * 而且算法不是一眼能写对的（要识别**边沿**，见下）。
   *
   * ⇒ 抽出来一次：**谁要「会动的头像」，就用这个**。
   *
   * ## 边沿检测是本组件存在的理由
   *
   * `streaming === false` 分不出两种状态：
   *
   * ```
   * 从没跑过   → 不该有表情
   * 刚跑完     → 该 happy 一下
   * ```
   *
   * 所以要记上一帧的值，只在 **true → false** 那一刻触发 happy。
   * 每个 agent 都要独立一份这个状态 —— 塞进 `App.svelte` 会变成一堆
   * `Record<string, boolean>`，那正是该收进组件的东西。
   *
   * ⚠️ 只用**事件驱动的现有状态**（`hasLiveStream`），不新开订阅 ——
   *    判据：能加分支解决的事，不要加订阅。
   */
  import AgentAvatar from "./AgentAvatar.svelte";
  import type { AvatarSpec } from "$lib/ipc/contract";

  let {
    avatar,
    fallback,
    /** 这个 agent 现在有没有 live stream（由调用方从 chat store 取） */
    streaming,
    /**
     * 消息 id（可选）。**变了就重置状态** —— 换 agent / 换会话时
     * 不能让上一次的 happy 残留到新的那个头上。
     */
    resetKey,
    /**
     * ⭐ **这个位置是否允许跟随**（默认 `true`）。
     *
     * 侧栏只有**选中的那个**传 `true`，其它传 `false` —— 见 `AgentAvatar`
     * 里 `canFollow` 的长注释（issue #432：「只有选中的聊天的 avatar
     * 才开启视线跟随」）。
     */
    canFollow = true,
    /**
     * 播不播动画（默认 `true`）。
     *
     * 消息流传「是不是最后一个 turn 所属的」——
     * 旧消息一律 `false` ⇒ 走库的 `still` 模式（**一张静态 SVG，零帧开销**）。
     */
    animate = true,
    size = 32,
    class: className,
  }: {
    avatar?: AvatarSpec | null;
    fallback: string;
    streaming: boolean;
    resetKey?: string;
    canFollow?: boolean;
    animate?: boolean;
    size?: number;
    class?: string;
  } = $props();

  let mood = $state<"idle" | "thinking" | "happy">("idle");
  let prevStreaming = false;
  let happyTimer: ReturnType<typeof setTimeout> | null = null;

  /** ⚠️ 换人了 ⇒ 立刻清干净，别把上一个的 happy 带过来 */
  let lastKey = resetKey;

  $effect(() => {
    const now = streaming;
    const keyChanged = resetKey !== lastKey;
    if (keyChanged) {
      lastKey = resetKey;
      if (happyTimer) {
        clearTimeout(happyTimer);
        happyTimer = null;
      }
      prevStreaming = now;
      mood = now ? "thinking" : "idle";
      return;
    }

    if (now) {
      // 开始跑 ⇒ 清掉可能还挂着的 happy 计时器
      if (happyTimer) {
        clearTimeout(happyTimer);
        happyTimer = null;
      }
      mood = "thinking";
    } else if (prevStreaming) {
      // ⭐ turn end ⇒ happy（不区分 reason —— mood 表达生命周期，不是成败评价）
      mood = "happy";
      happyTimer = setTimeout(() => {
        happyTimer = null;
        if (!streaming) mood = "idle";
      }, 2500);
    } else {
      mood = "idle";
    }

    prevStreaming = now;
  });

  // ⚠️ 卸载时清计时器 —— 不清的话组件没了还在改 $state
  $effect(() => {
    return () => {
      if (happyTimer) clearTimeout(happyTimer);
    };
  });
</script>

<AgentAvatar
  {avatar}
  {fallback}
  {size}
  {mood}
  {canFollow}
  anim={animate}
  class={className}
/>
