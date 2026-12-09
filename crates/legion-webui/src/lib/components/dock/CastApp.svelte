<script lang="ts">
  /**
   * ⭐ **投屏 app** —— 右栏第二个内建住户（Phase2）。
   *
   * ## 它是什么
   *
   * 「把当前伙伴的浏览器画面，作为一串 MJPEG 帧挂到 `<img src>` 上」。
   * 它**只是呈现口，不拥有浏览器实例**（spec §0 硬语义 1）：
   *
   * | 它做 | 它不做 |
   * |---|---|
   * | 按 agentId 调 `cast_start` 拿 MJPEG URL | 建/关浏览器、动 profile |
   * | 把 URL 喂给 `<img>` | 解帧、解码、碰帧字节（浏览器自己干） |
   * | 关 tab 时 `cast_close` 停帧泵 | 关 agent 的浏览器会话 |
   *
   * ## 生命周期（spec §3.3，viewer↔session 1:1）
   *
   * - `$effect` 跟踪 `agentId`：**切 agent → 旧 session close、新 session start**。
   * - 组件卸载（关 tab / 收起右栏重挂）→ cleanup 里 `close` 停帧泵。
   * - ⚠️ **切聊天不破坏宿主浏览器会话** —— close 只停帧流，不动浏览器/profile。
   *
   * ## ⚠️ $effect 不读它写的 $state（同 runtimes.svelte.ts 文件头）
   *
   * `store.start/close` 写 store 内部 `$state`；本 effect 的依赖面**只有 `agentId`**，
   * 渲染用的 `state` 走 `$derived`（模板读），不在 effect 里读 ⇒ 不成环。
   * SSR（`svelte/server` 的 render）里 effect 不跑 ⇒ `state` 是 idle ⇒ 显示空态，不崩。
   */
  import { t } from "$lib/i18n/index.svelte";
  import { getCastStore } from "$lib/workbench/cast-store.svelte";

  interface Props {
    /** 当前会话的 agentId（`null` = 还没选中会话） */
    agentId: string | null;
  }

  let { agentId }: Props = $props();

  const store = getCastStore();

  /** 渲染用的状态 —— `$derived`，模板读；effect 不碰它（防成环）。 */
  const state = $derived(agentId ? store.get(agentId) : null);

  $effect(() => {
    const id = agentId;
    if (!id) return;
    void store.start(id);
    // cleanup：这个 agent 的 viewer 关了 / 切走了 ⇒ 停帧泵（不动浏览器）
    return () => {
      void store.close(id);
    };
  });
</script>

<div
  class="cast"
  data-testid="dock-cast"
  data-app="browser-cast"
  data-status={state?.status ?? "no-agent"}
>
  {#if !agentId}
    <p class="cast-hint" data-testid="dock-cast-no-agent">{t().dock.needsAgent}</p>
  {:else if state?.status === "ready" && state.castUrl}
    <!--
      ⭐ MJPEG 多部分流直接喂 <img>：浏览器逐帧替换，不需要 canvas / 解码库。
      ⚠️ URL 带 local_server 的 per-launch token，不进对话、不落盘。
    -->
    <div class="cast-view">
      <img class="cast-frame" src={state.castUrl} alt={t().dock.castAlt} />
    </div>
  {:else if state?.status === "starting"}
    <p class="cast-hint" data-testid="dock-cast-starting">{t().dock.castStarting}</p>
  {:else if state?.status === "no-browser"}
    <p class="cast-hint" data-testid="dock-cast-empty">{t().dock.castNoBrowser}</p>
  {:else if state?.status === "error"}
    <p class="cast-err" data-testid="dock-cast-error">{state.message}</p>
  {:else}
    <p class="cast-hint" data-testid="dock-cast-idle">{t().dock.castIdle}</p>
  {/if}
</div>

<style>
  .cast {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .cast-view {
    flex: 1;
    min-height: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    background: var(--sunken);
  }

  /**
   * ⚠️ 第一档固定尺寸 + CSS 缩放（spec §4④）：
   *   帧是 CastSession 按实际 css 吐的（实测 758×482，不是请求的 1280），
   *   这里只负责把它缩放进容器，**不开 emulation 凑尺寸**。
   * object-fit: contain ⇒ 不变形，整幅都看得见。
   */
  .cast-frame {
    max-width: 100%;
    max-height: 100%;
    width: 100%;
    height: 100%;
    object-fit: contain;
  }

  .cast-hint {
    margin: 0;
    padding: var(--sp-3) var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .cast-err {
    margin: 0;
    padding: var(--sp-3) var(--sp-4);
    font-size: var(--fs-meta);
    color: var(--danger);
    white-space: pre-wrap;
  }
</style>
