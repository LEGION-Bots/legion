<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { navBottom, navMain, type NavItem } from "$lib/shell/nav";
  import { DEV_MODE } from "$lib/shell/shell.svelte";
  import type { Agent } from "$lib/workbench/model";

  /**
   * 左栏 —— ⭐ **2026-10-16 范式修订后的新形态**（替代原来的 Rail + AgentList 两栏）。
   *
   * 三段：
   *   上：**系统功能入口**（平台界面：Todo / 日程 / 项目记忆 / 定时任务 / MCP / Skills）
   *   下：**agent 会话列表**
   *   底：**账户 / 设置**（+ 开发面板）
   *
   * ⚠️ **无边框** —— 不给背景、不给描边，直接坐在窗口底色上。
   * 与右侧「浮起的 card」形成 **平 / 浮** 对比，这是 v6 的主要视觉语言。
   *
   * ⚠️ 工作台图标**不在这里了**（范式修订）：工作台属于会话，
   * 入口在**会话内**（右侧工作台栏 / blank 欢迎页）。
   *
   * ⚠️ **UI 上叫「会话」，模型上是「agent」** —— 不矛盾：
   * 一个 agent = 永远同一个会话（见 `lib/ipc/contract.ts` 的 `Agent` 注释）。
   */
  let {
    agents,
    activeId,
    onSelect,
    badgesOf,
    activeNav,
    onSelectNav,
  }: {
    agents: Agent[];
    activeId: string;
    onSelect: (id: string) => void;
    /** 会话行右侧的招牌：这个 agent **pin** 的工作台 badge */
    badgesOf: (a: Agent) => string[];
    activeNav: string;
    onSelectNav: (item: NavItem) => void;
  } = $props();

  const isActive = (id: string) => activeNav === id;
</script>

<aside class="sidebar" data-testid="sidebar">
  <div class="side-scroll scroll">
    <!-- ① 上：系统功能入口（平台界面，不是工作台）-->
    <div class="sec">
      <div class="sec-label">{t().sidebar.system}</div>
      {#each navMain as item (item.id)}
        <button
          class="side-item"
          class:active={isActive(item.id)}
          data-nav={item.id}
          onclick={() => onSelectNav(item)}
        >
          <svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            stroke-linejoin="round">{@html item.svg}</svg>
          <span>{t().nav[item.id]}</span>
        </button>
      {/each}
    </div>

    <!-- ② 下：agent 会话列表 -->
    <div class="sec">
      <div class="sec-label">
        {t().sessions.title}
        <button class="sec-add" aria-label={t().sessions.newSession}>＋</button>
      </div>

      {#each agents as a (a.id)}
        <button
          class="agent"
          class:active={a.id === activeId}
          data-session={a.id}
          onclick={() => onSelect(a.id)}
        >
          <span class="av">{a.avatar}</span>
          <span class="meta">
            <span class="nm">{a.name}</span>
            <span class="pv">{a.preview}</span>
          </span>
          <!-- ⭐ 招牌 = 这个 agent **pin** 的工作台（不是"开了几个 tab"） -->
          <span class="wbs">
            {#if badgesOf(a).length === 0}
              <i class="none" title={t().agent.noWorkbench}>—</i>
            {:else}
              {#each badgesOf(a) as b, i (i)}
                <i class="on" title={t().agent.pinnedWorkbench}>{b}</i>
              {/each}
            {/if}
          </span>
        </button>
      {/each}
    </div>
  </div>

  <!-- ③ 底：账户 / 设置 / 开发面板
       ⚠️ 开发面板**只在 dev 构建里渲染**（生产包里连按钮都没有，不是灰掉）。
          判据是构建期 `DEV_MODE`（`import.meta.env.DEV`），不是"用户是不是开发者"。 -->
  <div class="side-foot">
    {#each navBottom.filter((i) => i.id !== "dev" || DEV_MODE) as item (item.id)}
      <button
        class="side-item"
        class:active={isActive(item.id)}
        data-nav={item.id}
        onclick={() => onSelectNav(item)}
      >
        <svg
          viewBox="0 0 24 24"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round">{@html item.svg}</svg>
        <span>{t().nav[item.id]}</span>
      </button>
    {/each}
  </div>
</aside>

<style>
  /* ⚠️ 无边框：不给 background、不给 border —— 直接坐在窗口底色上 */
  .sidebar {
    width: var(--w-sidebar);
    flex: 0 0 var(--w-sidebar);
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .side-scroll {
    flex: 1;
    min-height: 0;
    padding: 6px 0;
  }

  .sec {
    display: flex;
    flex-direction: column;
  }

  .sec-label {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: var(--fs-meta);
    color: var(--text-5);
    padding: 10px 10px 6px;
    letter-spacing: 0.6px;
  }

  .sec-add {
    border: 0;
    background: transparent;
    color: var(--text-4);
    cursor: pointer;
    font-size: 14px;
    line-height: 1;
    padding: 0 2px;
    font-family: inherit;
  }

  .sec-add:hover {
    color: var(--accent);
  }

  /* ---- 系统功能入口 ---- */
  .side-item {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 7px 10px;
    border: 0;
    background: transparent;
    cursor: pointer;
    color: var(--text-2);
    font-size: var(--fs-body);
    font-family: inherit;
    border-radius: var(--r-item);
    text-align: left;
    transition:
      background 0.13s,
      color 0.13s;
  }

  .side-item :global(svg) {
    width: 16px;
    height: 16px;
    flex: 0 0 16px;
    opacity: 0.85;
  }

  .side-item:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .side-item.active {
    background: var(--hover);
    color: var(--text-1);
  }

  /* ---- agent 会话行 ---- */
  .agent {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 9px;
    padding: var(--pad-sess);
    border: 0;
    background: transparent;
    cursor: pointer;
    border-radius: var(--r-item);
    text-align: left;
    font-family: inherit;
    color: inherit;
    transition: background 0.13s;
  }

  .agent:hover {
    background: var(--hover);
  }

  .agent.active {
    background: var(--pane-2);
  }

  .av {
    width: 30px;
    height: 30px;
    flex: 0 0 30px;
    border-radius: 9px;
    display: grid;
    place-items: center;
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .meta {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }

  .nm {
    font-size: var(--fs-name);
    color: var(--text-1);
  }

  .pv {
    font-size: var(--fs-meta);
    color: var(--text-4);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  /* ---- 会话行右侧：pin 的工作台招牌 ---- */
  .wbs {
    display: flex;
    gap: 3px;
    flex: 0 0 auto;
  }

  .wbs i {
    width: 17px;
    height: 17px;
    border-radius: 5px;
    display: grid;
    place-items: center;
    font-size: var(--fs-label);
    font-style: normal;
    background: var(--sunken);
    color: var(--text-3);
    border: 1px solid var(--border);
  }

  .wbs i.on {
    background: var(--accent-soft);
    color: var(--accent);
    border-color: var(--accent-line);
  }

  .wbs i.none {
    border-style: dashed;
    color: var(--text-5);
  }

  /* ---- 底部 ---- */
  .side-foot {
    flex: 0 0 auto;
    padding: 6px 0 2px;
    border-top: 1px solid var(--border-soft);
  }
</style>
