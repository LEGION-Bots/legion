<script lang="ts">
  /**
   * ⭐ **会表演的 agent 头像** —— 内部把「这个 agent 此刻在干什么」翻译成 state。
   *
   * ## 2026-11-21 重写（open-bot-avatar 0.3.0）
   *
   * 上一版只有一个布尔 `streaming`：
   *
   * ```
   * streaming          → thinking（外加 legion 自己挂的三个点）
   * true → false 那一瞬 → happy 2.5 秒
   * ```
   *
   * 0.3.0 有六个 state 了，「在跑」这件事被拆成了 `thinking`（在推理）和
   * `working`（在吐字 / 在跑工具）—— 它们从 `iters[].parts[].status` 就能读出来，
   * **一个事件都不用新订**（判据在 `$lib/avatar/phase.ts`，纯函数、37 条测试）。
   *
   * ## 这个组件现在只剩三件事
   *
   * 1. **边沿检测**：`done` / `blocked` 是**事件**不是状态（见下）
   * 2. **计时**：演 4 秒 / 6 秒
   * 3. **位置层**：侧栏里没被选中的那个 ⇒ `waiting`（见 `phase.ts`）
   *
   * ## ⚠️ 为什么 `done` / `blocked` 必须靠边沿，不能看 `turn.status`
   *
   * 一轮跑完/失败后，那个 turn **永远留在 `messages` 里**。
   * 要是「`status === "error"` ⇒ 演 blocked」，打开一个「上次失败过」的会话，
   * 那个 agent 会**几十年后还在闪感叹号**。
   *
   * ⇒ 只在 **忙 → 不忙** 的那一**刻**触发一次，然后计时收掉。
   *
   * ⚠️ 这也解释了为什么 `resetKey` 要清干净：切换会话时不能把上一段
   *    的庆祝/报警带过来（那个 happy 是别人的）。
   */
  import AgentAvatar from "./AgentAvatar.svelte";
  import type { AvatarSpec } from "$lib/ipc/contract";
  import type { AssistantTurn } from "$lib/chat/reducer";
  import {
    endedWith,
    forSidebar,
    livePhaseOf,
    withPosition,
    type AgentPhase,
  } from "$lib/avatar/phase";

  /** `done` 演多久（毫秒） */
  const DONE_MS = 4000;
  /** `blocked` 演多久 —— 比 done 长一点：出错要多看一眼才读得完 */
  const BLOCKED_MS = 6000;

  let {
    avatar,
    fallback,
    /**
     * ⭐ **这个 agent 最后一个 assistant 轮次**（`chat.lastAssistant(id)`）。
     *
     * `null` = 还没有任何一轮 ⇒ 待命。
     *
     * ## ⚠️ 为什么现在收 turn 而不是布尔
     *
     * 「在推理」和「在跑工具」的区别**只有 part 的 status 知道** ——
     * 布尔 `streaming` 把它们糊成一个「在忙」。要分清就得把 turn 拿进来。
     */
    turn = null,
    /**
     * 换人 / 换会话时**变了就重置**。不清的话上一段的 `done` / `blocked`
     * 会残留到新的那个头上。
     */
    resetKey,
    /**
     * ⭐ **这个位置是否允许跟随鼠标**（默认 `true`）。
     *
     * 侧栏只有**选中的那个**传 `true` —— 见 `AgentAvatar` 里 `canFollow`
     * 的长注释（issue #432）。
     */
    canFollow = true,
    /**
     * ⭐ **在哪儿** —— 决定要不要套「位置层」和「侧栏降级」。
     *
     * | | `"sidebar"` | `"inline"`（默认） |
     * |---|---|---|
     * | `idle` 且未选中 ⇒ `waiting` | ✅ | ❌ 永远 `idle` |
     * | `thinking` ⇒ `working` | ✅ 认人优先 | ❌ 保留 `thinking` |
     *
     * ## 为什么侧栏要降级（2026-11-21 实测）
     *
     * 0.3.0 的 `thinking` **把身体缩到 0**，32px 圆里是空的一片。
     * 侧栏是**认人**的地方：一排 8 个头像里有一个变空白，第一反应是
     * 「没加载出来」，不是「它在思考」。而 `working` 有丝带转圈、气泡还在。
     *
     * ## 为什么 `waiting` 不能用 `canFollow` 推
     *
     * `canFollow` 的语义是「**有没有资格跟随**」，`selected` 的语义是
     * 「**用户是不是在看它**」。侧栏目前两者恰好同一个判据
     * （`a.id === chat.agentId`），但消息流是 `canFollow={false}` +
     * 「它当然是被看着的」—— 硬套会把消息头像全变 `waiting`。
     */
    place = "inline",
    /** 只在 `place="sidebar"` 时有意义：这个 agent 是不是当前打开的那个 */
    selected = true,
    /**
     * 播不播动画（默认 `true`）。
     *
     * 消息流传「是不是最后一个 turn 所属的」—— 旧消息一律 `false`
     * ⇒ 走库的 `still` 模式（**一张静态 SVG，零帧开销**）。
     */
    animate = true,
    size = 32,
    class: className,
  }: {
    avatar?: AvatarSpec | null;
    fallback: string;
    turn?: AssistantTurn | null;
    resetKey?: string;
    canFollow?: boolean;
    place?: "sidebar" | "inline";
    selected?: boolean;
    animate?: boolean;
    size?: number;
    class?: string;
  } = $props();

  /** 这一轮在干什么（`idle` / `thinking` / `working`）—— 纯函数算，零状态 */
  const base = $derived(livePhaseOf(turn));

  /** 刚结束的那一下（`done` / `blocked`），平时是 `null` */
  let celebrating = $state<AgentPhase | null>(null);
  let timer: ReturnType<typeof setTimeout> | null = null;

  /** 上一帧是不是在忙 —— **边沿检测的全部状态就是这一个布尔** */
  let prevBusy = false;
  /** 上一次的 resetKey，用来识别「换人了」 */
  let lastKey = resetKey;

  function clearCelebration() {
    if (timer) {
      clearTimeout(timer);
      timer = null;
    }
    celebrating = null;
  }

  $effect(() => {
    const busy = base !== "idle";

    // ---- 换人 / 换会话 ⇒ 立刻清干净 ----
    if (resetKey !== lastKey) {
      lastKey = resetKey;
      clearCelebration();
      prevBusy = busy;
      return;
    }

    // ---- 边沿：忙 → 不忙 ----
    if (prevBusy && !busy) {
      const outcome = endedWith(turn);
      if (outcome) {
        clearCelebration();
        celebrating = outcome === "failed" ? "blocked" : "done";
        timer = setTimeout(
          () => {
            timer = null;
            celebrating = null;
          },
          outcome === "failed" ? BLOCKED_MS : DONE_MS,
        );
      }
    }

    prevBusy = busy;
  });

  // ⚠️ 卸载时清计时器 —— 不清的话组件没了还在改 $state
  $effect(() => {
    return () => {
      if (timer) clearTimeout(timer);
    };
  });

  /**
   * 最终显示哪个。
   *
   * ⚠️ 顺序：**庆祝态压过一切** —— 刚跑完的那 4 秒里，即使你正好切走了
   * （位置层会想给 `waiting`），也应该把庆祝演完。它刚干完活，不是刚空闲。
   */
  const phase = $derived<AgentPhase>(
    celebrating ?? (place === "sidebar" ? forSidebar(withPosition(base, selected)) : base),
  );
</script>

<AgentAvatar
  {avatar}
  {fallback}
  {size}
  state={phase}
  {canFollow}
  anim={animate}
  class={className}
/>
