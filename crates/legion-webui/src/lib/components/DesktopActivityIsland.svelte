<script lang="ts">
  /**
   * 电脑操控活跃检测 —— **顶部中间那条指示条**（#1688）。
   *
   * 设计稿：`docs/design/feature/desktop-activity/v2-progress.html` 的 **Al** 定稿
   * （浅蓝底 + 深蓝进度；字随进度边界反色）。
   *
   * # 它是什么
   *
   * 两个 deadline 互相顶（没有状态位、不读锁）：
   *
   * ```text
   * agentDeadline = 最近一次 desktop 工具调用 + T      （蓝）
   * userDeadline  = 最近一次用户鼠标活动   + T      （绿）
   * 都不在 → 条消失
   * ```
   *
   * 真值全在 Rust（`legion_core::desktop_activity`）；这里**只读**快照 + 在本地按
   * rAF 递减（轮询 500ms 不决定动画顺不顺）。
   *
   * # 状态切换时它要做的事（不要状态机）
   *
   * | 切换 | 做什么 |
   * |---|---|
   * | 蓝 → 绿 | `agentSubmitMessage(origin: "system")`「用户正在操控电脑」|
   * | 绿 → 蓝 | 同上「用户已归还操控」|
   * | → off | 什么都不发（条自己消失）|
   *
   * 这两条是「用户动鼠标 ⇒ 告诉 agent」的唯一出口 —— 所以**只能有一个实例**。
   *
   * # ⚠️ Al 的「字随进度反色」怎么实现
   *
   * 字跨两块底（深蓝填充上要白、浅蓝底上要深）⇒ 一份内容必然有一边看不清
   * （实测：深字压填充 3.58 ✗ / 白字压浅底 1.53 ✗）。
   * ⇒ 内容渲染**两遍**：底下一份用 `--dact-ink`（深），上面一份（`.dact-ovl`）全白、
   *    `clip-path` 裁到填充区那一段。`clip-path` 的 % 是它自己的宽度 = 岛宽 ⇒ 纯 CSS，
   *    不用量像素。
   *
   * ⚠️ 上面那份是 `aria-hidden` + `pointer-events: none`，按钮用 `<span>` 假扮 ——
   *    别让读屏器念两遍、别让点击打在假按钮上。
   */
  import { onMount } from "svelte";
  import Bot from "@lucide/svelte/icons/bot";
  import MousePointer2 from "@lucide/svelte/icons/mouse-pointer-2";
  import Play from "@lucide/svelte/icons/play";
  import X from "@lucide/svelte/icons/x";
  import { ipc } from "$lib/ipc";
  import { t } from "$lib/i18n/index.svelte";
  import {
    activityMode,
    activityNotice,
    activityProgress,
    activitySecondsLeft,
    type ActivityMode,
    type ActivityNotice,
  } from "$lib/desktop-activity/activity";

  /** 轮询间隔（ms）—— **不决定动画顺不顺**（进度在 rAF 里自己递减）。 */
  const POLL_MS = 500;

  let mode = $state<ActivityMode>("off");
  /** 填充宽度 0..1（= 剩余 / 阈值） */
  let progress = $state(0);
  let secsLeft = $state(0);
  let agentId = $state<string | null>(null);

  /** 本地 deadline（`performance.now()` 基准）—— 每次轮询刷新。 */
  let agentDeadline = 0;
  let userDeadline = 0;
  let ttlSecs = 30;
  let lastMode: ActivityMode = "off";

  let raf = 0;
  let timer: ReturnType<typeof setInterval> | undefined;

  /**
   * 轮询的「代号」。
   *
   * ⚠️ 「点继续 / 点 ×」会先把本地 deadline 清成 0 —— 而一个**已经飞出去、还没回来**的
   *    轮询可能带着旧值回来把它又顶上去（条闪一下 / 又冒出来）。
   *    ⇒ 每次动手（resume / cancel）把代号 +1，旧代号的回包直接丢掉。
   */
  let pollGen = 0;

  function sendNotice(kind: ActivityNotice) {
    const id = agentId;
    if (!id) return;
    const d = t().desktopActivity;
    const text = kind === "userTookOver" ? d.msgUserTookOver : d.msgUserReturned;
    void ipc.call("agentSubmitMessage", { agentId: id, text, origin: "system" }).catch(() => {});
  }

  async function poll() {
    const gen = pollGen;
    try {
      const s = await ipc.call("desktopActivityStatus", {});
      if (gen !== pollGen) return; // 这一包是「动手之前」的旧值，丢掉
      const now = performance.now();
      agentDeadline = now + s.agentRemainingMs;
      userDeadline = now + s.userRemainingMs;
      ttlSecs = s.ttlSecs;
      agentId = s.agentId;
    } catch {
      /* 读不到就什么都不动 —— 本地那份 deadline 自己会走到过期（这就是「自愈」） */
    }
  }

  function frame() {
    const now = performance.now();
    const aRem = agentDeadline - now;
    const uRem = userDeadline - now;
    const next = activityMode({
      agentId,
      ttlSecs,
      agentRemainingMs: aRem,
      userRemainingMs: uRem,
    });
    if (next !== lastMode) {
      const notice = activityNotice(lastMode, next);
      lastMode = next;
      if (notice) sendNotice(notice);
    }
    mode = next;
    const rem = next === "green" ? uRem : aRem;
    progress = activityProgress(next, rem, ttlSecs);
    secsLeft = activitySecondsLeft(rem);
    raf = requestAnimationFrame(frame);
  }

  /** 绿条上的「继续」：清 `userDeadline` ⇒ 下一帧回蓝；`green→blue` 自己会发「已归还」。 */
  async function onResume() {
    pollGen += 1;
    userDeadline = 0;
    try {
      await ipc.call("desktopActivityResume", {});
    } catch {
      /* 没叫成也不报错 —— 等 T 秒自己过期 */
    }
  }

  /**
   * 「×」= 取消控制 ⇒ 真停。
   *
   * ⚠️ 先 `agentAbort`（软插嘴要等一轮 LLM 回来才 drain，期间它还在点）；
   *    再补一条系统消息；最后才清 deadline —— 反过来的话清完那一瞬它还能再调一次
   *    desktop 把条顶回来。
   */
  function onCancel() {
    const id = agentId;
    if (id) {
      void ipc.call("agentAbort", { agentId: id }).catch(() => {});
      void ipc.call("agentSubmitMessage", {
        agentId: id,
        text: t().desktopActivity.msgUserCancelled,
        origin: "system",
      }).catch(() => {});
    }
    agentDeadline = 0;
    userDeadline = 0;
    lastMode = "off";
    mode = "off";
    pollGen += 1;
    void ipc.call("desktopActivityCancel", {}).catch(() => {});
  }

  onMount(() => {
    void poll();
    timer = setInterval(() => {
      void poll();
    }, POLL_MS);
    raf = requestAnimationFrame(frame);
    return () => {
      if (timer !== undefined) clearInterval(timer);
      cancelAnimationFrame(raf);
    };
  });
</script>

<!-- 一份内容画两遍：`overlay = true` 那份是白的、被 clip 到填充区（见文件头） -->
{#snippet body(overlay: boolean)}
  <span class="dact-ic" aria-hidden="true">
    {#if mode === "blue"}
      <Bot size={13} />
    {:else}
      <MousePointer2 size={13} />
    {/if}
  </span>
  <!-- ⚠️ aria-live 只放在这两句主文案上（不放在岛上）：岛里还有每秒变的倒计时，
       放岛上会让读屏器每秒念一遍。反色层整层 aria-hidden。 -->
  <span class="dact-text" aria-live={overlay ? undefined : "polite"}>
    {mode === "blue" ? t().desktopActivity.blue : t().desktopActivity.green}
  </span>
  <span class="dact-more">
    {mode === "blue"
      ? t()
          .desktopActivity.moreBlue.replace("{agent}", agentId ?? "")
          .replace("{n}", String(secsLeft))
      : t()
          .desktopActivity.moreGreen.replace("{agent}", agentId ?? "")
          .replace("{n}", String(secsLeft))}
  </span>
  <span class="dact-acts">
    {#if mode === "green"}
      {#if overlay}
        <span class="dact-btn"><Play size={13} /></span>
      {:else}
        <button
          type="button"
          class="dact-btn"
          title={t().desktopActivity.resumeTitle}
          aria-label={t().desktopActivity.resumeTitle}
          onclick={onResume}
        >
          <Play size={13} />
        </button>
      {/if}
    {/if}
    {#if overlay}
      <span class="dact-btn"><X size={13} /></span>
    {:else}
      <button
        type="button"
        class="dact-btn"
        title={t().desktopActivity.cancelTitle}
        aria-label={t().desktopActivity.cancelTitle}
        onclick={onCancel}
      >
        <X size={13} />
      </button>
    {/if}
  </span>
{/snippet}

{#if mode !== "off"}
  <div class="dact-slot">
    <div class="dact-island" data-mode={mode} style="--p:{progress}">
      <span class="dact-fill"></span>
      {@render body(false)}
      <span class="dact-ovl" aria-hidden="true">{@render body(true)}</span>
    </div>
  </div>
{/if}

<style>
  .dact-slot {
    position: fixed;
    top: 10px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 60;
    display: flex;
    justify-content: center;
    pointer-events: none; /* 只有岛自己接收事件，其余透传给底下的界面 */
  }

  .dact-island {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
    height: 36px;
    padding: 0 var(--pad-app);
    border-radius: 999px;
    overflow: hidden;
    background: var(--dact-track-blue);
    color: var(--dact-ink);
    font-family: var(--font-sans);
    font-size: var(--fs-meta);
    font-weight: var(--fw-medium);
    letter-spacing: 0.01em;
    white-space: nowrap;
    pointer-events: auto;
    box-shadow: var(--shadow-pop);
  }

  .dact-island[data-mode="green"] {
    background: var(--dact-track-green);
  }

  /* 填充层：宽 = 剩余比例（--p），从左往右 */
  .dact-fill {
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: calc(var(--p, 0) * 100%);
    background: var(--dact-fill-blue);
    pointer-events: none;
  }

  .dact-island[data-mode="green"] .dact-fill {
    background: var(--dact-fill-green);
  }

  .dact-ic,
  .dact-text,
  .dact-more,
  .dact-acts {
    position: relative;
    z-index: 1;
  }

  .dact-ic {
    flex: none;
    display: grid;
    place-items: center;
    width: 22px;
    height: 22px;
    border-radius: 999px;
    background: color-mix(in oklab, currentColor 16%, transparent);
  }

  .dact-ic :global(svg) {
    width: 13px;
    height: 13px;
  }

  .dact-more {
    display: inline-block;
    max-width: 0;
    opacity: 0;
    overflow: hidden;
    font-weight: var(--fw-normal);
    transition:
      max-width 0.22s ease,
      opacity 0.16s ease;
  }

  .dact-island:hover .dact-more {
    max-width: 260px;
    opacity: 0.82;
  }

  .dact-acts {
    display: flex;
    align-items: center;
    gap: var(--sp-1);
  }

  .dact-btn {
    display: grid;
    place-items: center;
    width: 24px;
    height: 24px;
    padding: 0;
    border: 0;
    border-radius: 999px;
    background: transparent;
    color: inherit;
    cursor: pointer;
  }

  .dact-btn:hover {
    background: color-mix(in oklab, currentColor 18%, transparent);
  }

  .dact-btn :global(svg) {
    width: 13px;
    height: 13px;
  }

  /* ⚠️ 反色内容层：同一份内容全白，clip 到填充区那一段（--p 是岛宽的比例） */
  .dact-ovl {
    position: absolute;
    inset: 0;
    z-index: 2;
    display: inline-flex;
    align-items: center;
    gap: var(--sp-2);
    padding: 0 var(--pad-app);
    color: var(--dact-on-fill);
    pointer-events: none;
    clip-path: inset(0 calc(100% - var(--p, 0) * 100%) 0 0);
  }

  @media (prefers-reduced-motion: reduce) {
    .dact-more {
      transition: none;
    }
  }
</style>
