<script lang="ts">
  /**
   * ⭐ **住户** —— tab 里那个 app 的界面（#239 第二步的 example）。
   *
   * ## ⚠️ 本步的住户是**假数据**，别在 PR / issue 里写成「app 能用了」
   *
   * `WORKBENCHES`（`lib/workbench/fixtures.ts`）里五个 app：
   *
   * | app | 有 `demo` | 本步画什么 |
   * |---|---|---|
   * | `wb-media` / `wb-web` / `wb-stock` | ✅ | 渲染 `demo`（sub / stats / rows） |
   * | `wb-time` / `wb-stopwatch` | ❌（有 `mcp`） | 一句「需要 MCP 连接 —— 还没做」 |
   *
   * ⇒ 前者证明「点 app → tab 里有东西」这条链路通，**内容是编的**；
   *   后者老实说没接。两者都不许说成「应用能用了」。
   *
   * ## 为什么不做 iframe（`host.ts` 那套）
   *
   * 那需要真 MCP server 在线（`:3001` 的 time / 进程内的 stopwatch），
   * 而本步验的是**容器**。接 `host.ts` 是第三个 app 的事，另开。
   */
  import type { Workbench } from "$lib/workbench/model";
  import { t } from "$lib/i18n/index.svelte";

  interface Props {
    app: Workbench;
  }

  let { app }: Props = $props();
</script>

<div class="rs" data-testid="dock-resident" data-app={app.id}>
  <header class="rs-head">
    <span class="rs-badge" aria-hidden="true">{app.badge}</span>
    <span class="rs-name">{app.name}</span>
  </header>

  <div class="rs-body">
    <p class="rs-src">{app.src}</p>

    {#if app.demo}
      <p class="rs-sub">{app.demo.sub}</p>

      <div class="rs-stats">
        {#each app.demo.stats as s (s.k)}
          <div class="rs-stat">
            <span class="rs-k">{s.k}</span>
            <span class="rs-v">{s.v}</span>
          </div>
        {/each}
      </div>

      <p class="rs-listhead">{app.demo.listHead}</p>
      <ul class="rs-rows">
        {#each app.demo.rows as r (r.text)}
          <li class="rs-row">
            <span class="rs-text">{r.text}</span>
            <span class="rs-tag" data-tone={r.tone ?? "flat"}>{r.badge}</span>
          </li>
        {/each}
      </ul>
    {:else}
      <p class="rs-needs">{t().dock.needsMount}</p>
    {/if}
  </div>
</div>

<style>
  .rs {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    overflow-y: auto;
  }

  .rs-head {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-3) var(--sp-4) 0;
  }

  .rs-badge {
    display: grid;
    place-items: center;
    width: var(--sp-5);
    height: var(--sp-5);
    font-size: var(--fs-meta);
    font-weight: var(--fw-strong);
    color: var(--text-2);
    background: var(--sunken);
    border-radius: var(--radius-sm);
  }

  .rs-name {
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    color: var(--text-1);
  }

  .rs-body {
    padding: var(--sp-3) var(--sp-4) var(--sp-4);
    display: flex;
    flex-direction: column;
    gap: var(--sp-3);
  }

  .rs-src {
    margin: 0;
    font-size: var(--fs-label);
    color: var(--text-5);
  }

  .rs-sub {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-2);
  }

  .rs-stats {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(120px, 1fr));
    gap: var(--sp-2);
  }

  .rs-stat {
    display: flex;
    flex-direction: column;
    gap: var(--sp-hair);
    padding: var(--sp-2);
    background: var(--sunken);
    border-radius: var(--radius-sm);
  }

  .rs-k {
    font-size: var(--fs-label);
    color: var(--text-5);
  }

  .rs-v {
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    color: var(--text-1);
  }

  .rs-listhead {
    margin: 0;
    font-size: var(--fs-meta);
    font-weight: var(--fw-medium);
    color: var(--text-3);
  }

  .rs-rows {
    margin: 0;
    padding: 0;
    list-style: none;
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }

  .rs-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-2);
    padding: var(--sp-2);
    background: var(--pane);
    border: 1px solid var(--border-soft);
    border-radius: var(--radius-sm);
  }

  .rs-text {
    font-size: var(--fs-meta);
    color: var(--text-1);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .rs-tag {
    flex: 0 0 auto;
    font-size: var(--fs-label);
    padding: 0 var(--sp-1);
    color: var(--text-5);
    background: var(--sunken);
    border-radius: var(--radius-sm);
  }

  .rs-tag[data-tone="up"] {
    color: var(--ok);
    background: var(--ok-bg);
  }

  .rs-tag[data-tone="down"] {
    color: var(--danger);
    background: var(--danger-bg);
  }

  .rs-needs {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--text-5);
  }
</style>
