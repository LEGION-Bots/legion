<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { Workbench } from "$lib/workbench/model";
  import { WB_ICON } from "$lib/shell/nav";
  import { getWorkbenchRuntimes } from "$lib/workbench/runtimes.svelte";
  import type { WorkbenchTarget } from "$lib/workbench/runtimes.svelte";
  // 浮层形态的键盘契约（Tab 陷阱 / Esc / 焦点归还）—— 与 #324 的抽屉共用
  import { modalTrap } from "$lib/ui/modal-trap";

  /**
   * 工作台栏 —— ⭐ 2026-10-16 起它是**右侧那张融合 card 的右半**。
   *
   * 形态**像浏览器**：
   *   - 顶部一排 **tab**（可复数）；**打开 tab = 注册给这个会话**（挂载 MCP）
   *   - **关掉 tab = 卸载**（软收回）
   *   - **pin 的 tab**：**没有 ✕**，改成一个**图钉**，且**置顶**
   *   - 会话什么都没开 ⇒ **blank 欢迎页**（像浏览器新标签页）从那里开
   *
   * ⚠️ 底色跟聊天栏**一致**（`--pane`）—— 两栏是**同一张 card**，只靠分隔线分。
   * （用 `--sunken` 视觉上会裂成"两张 card"，实测踩过。）
   */
  let {
    /** ⭐ 宽度（issue 297）—— 由 App 算好传进来（右栏是唯一被拖的那一栏） */
    width = 620,
    /**
     * **浮层形态**（v17 / #321）—— 中档和小档为 `true`。
     *
     * ⚠️ 只是**换定位**，不是换容器：组件实例和内部的 MCP iframe 都不重建
     *    （煊拍板「抽屉可以临时操作一下」⇒ 关掉再开，里面的东西得还在）。
     */
    overlay = false,
    /** 浮层形态下按 Esc / 点遮罩时回调（App 负责收起） */
    onCloseOverlay,
    agentId,
    tabs,
    active,
    pinnedIds,
    blank,
    candidates,
    onOpenTab,
    onCloseTab,
    onActivateTab,
    onTogglePin,
    onAsk,
  }: {
    /** ⭐ 实例所属的会话（各一份实例的落点） */
    width?: number;
    overlay?: boolean;
    onCloseOverlay?: () => void;
    agentId: string;
    tabs: Workbench[];
    active: Workbench | null;
    pinnedIds: string[];
    /** 会话没开任何工作台 ⇒ 显示欢迎页 */
    blank: boolean;
    /** 「打开一个工作台」的候选（还没开着的） */
    candidates: Workbench[];
    onOpenTab: (id: string) => void;
    onCloseTab: (id: string) => void;
    onActivateTab: (id: string) => void;
    onTogglePin: (id: string) => void;
    /** 工作台代用户说话（`ui/message`）—— 落点 = 本会话 */
    onAsk: (text: string) => void;
  } = $props();

  /** 会话管理器 —— **模块级单例**（组件重挂不重建，否则连接会泄漏） */
  const sessions = getWorkbenchRuntimes();
  let frameEl = $state<HTMLIFrameElement>();

  let picking = $state(false);

  const isMcp = $derived(!!active?.mcp);
  const isPinned = (id: string) => pinnedIds.includes(id);

  /**
   * ⚠️ 唯一的 $effect —— 只做「把当前工作台 + iframe 同步给会话」。
   *
   * 铁律（踩过坑）：**这里绝不能读 `sessions` 的任何状态**。
   * 上一版在这读了 `logs` 又写 `logs` → 无限循环 → 页面卡死。
   */
  $effect(() => {
    const wb = active;
    const el = frameEl;
    if (!wb?.mcp || !el) return;
    const target: WorkbenchTarget = {
      agentId, // ⭐ 各一份实例：实例属于会话
      id: wb.id,
      serverId: wb.mcp.serverId,
      tool: wb.mcp.tool,
    };
    sessions.sync(target, el);
  });

  function open(id: string) {
    picking = false;
    onOpenTab(id);
  }

  /**
   * ⚠️ 隔离：iframe 的 sandbox。
   * 值取自 MCP Apps 官方 host 的实测（docs/design.md D11）。
   * 同源时 `allow-same-origin + allow-scripts` 会让 sandbox 形同虚设
   * （父页能读子页 DOM —— 实测过），所以 View 必须走**独立源**。
   */
  const SANDBOX =
    "allow-forms allow-popups allow-popups-to-escape-sandbox allow-same-origin allow-scripts";
</script>

<!-- 浮层形态下：role="dialog" + 焦点陷阱 + Esc（`modalTrap` action，与 #324 共用同一份实现）。
     ⚠️ `class:wb-as-overlay` 只改 CSS 定位，DOM 树和组件实例保持不变 ——
        MCP App 的 iframe 不会重载。

     ⚠️⚠️ **类名必须带 `wb-` 前缀** —— 第一版我写的是 `class:overlay`，
        跟本文件第 301 行「MCP App 失败态」的 `.overlay` **撞上了**：
        `.wb.overlay` 同时命中两条规则，后果是子元素被
        `align-items: center` 压成内容宽度（实测：420 的浮层里 `.wb-body` 只有 379，
        卡片墙贴着左边排）、还被染上 `background: var(--overlay)` 和 `color: var(--danger)`。
        ⇒ 判据同 skill 里那条：**组件内类名加前缀**，
          `overlay` / `empty` / `tag` / `on` 这类通用词尤其危险。 -->
<!-- ⚠️ 类名用模板串拼，**不能写 `class:wb-as-overlay`** ——
     Svelte 的 `class:` 指令只收合法标识符，连字符会被解析成减法
     （`wb - as - overlay`），直接编译报 `Cannot find name 'wb'`）。
     ⇒ 带连字符的条件类名一律走 `class="a {cond ? 'b-c' : ''}"`。 -->
<section
  class="wb {overlay ? 'wb-as-overlay' : ''}"
  data-testid="workbench"
  style="flex-basis: {width}px"
  role={overlay ? "dialog" : undefined}
  aria-modal={overlay ? "true" : undefined}
  aria-label={overlay ? t().workbench.title : undefined}
  tabindex={overlay ? -1 : undefined}
  use:modalTrap={{ enabled: overlay, onEscape: onCloseOverlay }}
>
  <!-- ⭐ tab 栏：像浏览器；pin 的没有 ✕（改图钉），且在最前 -->
  <div class="wb-tabs">
    {#each tabs as tb (tb.id)}
      {@const pinned = isPinned(tb.id)}
      <button
        class="tab"
        class:active={active?.id === tb.id}
        data-tab={tb.id}
        data-pinned={pinned}
        onclick={() => onActivateTab(tb.id)}
      >
        <span class="tico">{tb.badge}</span>
        <span class="tname">{tb.name}</span>
        {#if pinned}
          <!-- pin 的：**没有 ✕**，只有一个图钉（点它取消 pin） -->
          <i
            class="pin"
            role="button"
            tabindex="0"
            title={t().workbench.unpin}
            data-testid="unpin"
            onclick={(e) => {
              e.stopPropagation();
              onTogglePin(tb.id);
            }}
            onkeydown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                e.stopPropagation();
                onTogglePin(tb.id);
              }
            }}
          >
            <svg viewBox="0 0 24 24" fill="currentColor">
              <path
                d="M12 2a1 1 0 0 1 1 1v6.6l3.3 2.2a1 1 0 0 1 .45.83V14a1 1 0 0 1-1 1H13v6a1 1 0 0 1-2 0v-6H7.25a1 1 0 0 1-1-1v-1.37a1 1 0 0 1 .45-.83L10 9.6V3a1 1 0 0 1 1-1z"
              />
            </svg>
          </i>
        {:else}
          <!-- unpinned tab 的 pin 入口：v6 稿只画了 pin 后的形态，这里补入口 -->
          <!-- 低对比度常驻，hover / 聚焦时变清楚：不抢眼但找得到 -->
          <i
            class="pin ghost"
            role="button"
            tabindex="0"
            title={t().workbench.pin}
            data-testid="pin-tab"
            onclick={(e) => {
              e.stopPropagation();
              onTogglePin(tb.id);
            }}
            onkeydown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                e.stopPropagation();
                onTogglePin(tb.id);
              }
            }}
          >
            <svg viewBox="0 0 24 24" fill="currentColor">
              <path
                d="M12 2a1 1 0 0 1 1 1v6.6l3.3 2.2a1 1 0 0 1 .45.83V14a1 1 0 0 1-1 1H13v6a1 1 0 0 1-2 0v-6H7.25a1 1 0 0 1-1-1v-1.37a1 1 0 0 1 .45-.83L10 9.6V3a1 1 0 0 1 1-1z"
              />
            </svg>
          </i>
          <i
            class="tx"
            role="button"
            tabindex="0"
            title={t().workbench.close}
            data-testid="close-tab"
            onclick={(e) => {
              e.stopPropagation();
              onCloseTab(tb.id);
            }}
            onkeydown={(e) => {
              if (e.key === "Enter" || e.key === " ") {
                e.preventDefault();
                e.stopPropagation();
                onCloseTab(tb.id);
              }
            }}
          >
            ✕
          </i>
        {/if}
      </button>
    {/each}

    {#if !blank}
      <button
        class="tab-add"
        class:on={picking}
        data-testid="tab-add"
        title={t().workbench.openOne}
        onclick={() => (picking = !picking)}
      >
        ＋
      </button>
      <span class="tab-hint">{t().workbench.tabHint}</span>
    {/if}

    <!-- ⭐ **抽屉形态的返回/关闭按钮**（v18）——
         小档抽屉是**全宽**（堆叠界面），没有缝可以点遮罩，
         所以必须有可见的退出按钮。中档抽屉也一起给（90% 那条缝不好点）。
         ⚠️ 类名带 `wb-` 前缀（本文件第 907 行那个 `.overlay` 撞车就是没加前缀害的）。
         ⚠️ Esc 也能关（`modalTrap` 的 onEscape），但**键鼠用户两条路都得有**。 -->
    {#if overlay && onCloseOverlay}
      <button
        class="wb-close"
        data-testid="wb-close"
        title={t().workbench.closeOverlay}
        aria-label={t().workbench.closeOverlay}
        onclick={onCloseOverlay}
      >
        ✕
      </button>
    {/if}
  </div>

  <!-- 「打开一个工作台」候选（从 ＋ 展开） -->
  {#if picking}
    <div class="pick-row" data-testid="pick-row">
      {#each candidates as c (c.id)}
        <button class="pick-card" data-pick={c.id} onclick={() => open(c.id)}>
          <span class="pick-ico">{c.badge}</span>
          <span class="pick-nm">{c.name}</span>
          <span class="pick-sub">{t().workbench.openRegister}</span>
        </button>
      {/each}
      {#if candidates.length === 0}
        <span class="pick-empty">{t().workbench.allOpen}</span>
      {/if}
    </div>
  {/if}

  <div class="wb-body scroll" data-testid="wb-body">
    {#if blank}
      <!-- ⭐ blank 欢迎页（空会话）—— 像浏览器的新标签页 -->
      <div class="blank" data-testid="wb-blank">
        <div class="bl-ring">
          <svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            stroke-linejoin="round"
          >
            <rect width="7" height="7" x="3" y="3" rx="1" /><rect
              width="7"
              height="7"
              x="14"
              y="3"
              rx="1"
            /><rect width="7" height="7" x="14" y="14" rx="1" /><rect
              width="7"
              height="7"
              x="3"
              y="14"
              rx="1"
            />
          </svg>
        </div>
        <div class="bl-title">{t().workbench.blankTitle}</div>
        <!-- i18n-exempt-start: 这里要 <b> 分段强调，拆成消息表会丢排版 -->
        <div class="bl-desc">
          工作台是这个会话的「店」——<b>打开它，它就注册给这个会话</b>，
          agent 下一轮就有这些工具。<br />
          <b>关掉 = 卸载</b>（历史留着）。就像 mcp manager 里的 enable / disable。
        </div>
        <!-- i18n-exempt-end -->
        <div class="bl-grid">
          {#each candidates as c (c.id)}
            <button class="bl-card" data-blank-pick={c.id} onclick={() => open(c.id)}>
              <span class="bl-ico">{c.badge}</span>
              <span class="bl-nm">{c.name}</span>
              <span class="bl-sub">{c.src.split(" · ")[0]}</span>
            </button>
          {/each}
        </div>
      </div>
    {:else if active}
      {#if isMcp}
        <!-- 真 MCP App：由宿主（lib/workbench）连接 + 握手 + 喂数据 -->
        {#key active.id}
          <iframe
            bind:this={frameEl}
            class="frame"
            title={active.name}
            sandbox={SANDBOX}
          ></iframe>
        {/key}
        {#if sessions.get(agentId, active.id).status === "error"}
          <div class="overlay">
            <p>{t().workbench.mountFailed}</p>
            <code>{sessions.get(agentId, active.id).message}</code>
            <small>{t().workbench.serverHint}</small>
          </div>
        {/if}
      {:else if active.demo}
        <!-- i18n-exempt-start: `.pg` 是「模拟第三方工作台页面」——照自媒体工作台的样子画的，
             不是我们的 UI（含其中的演示说明）。同判据：模拟别人的界面，不国际化 -->
        <div class="pg">
          <div class="pg-title">{active.name}</div>
          <div class="pg-sub">{active.src}</div>

          <div class="stat-row">
            {#each active.demo.stats as s (s.k)}
              <div class="stat">
                <div class="k">{s.k}</div>
                <div class="v">{s.v}</div>
              </div>
            {/each}
          </div>

          <div class="list-head">{active.demo.listHead}</div>
          {#each active.demo.rows as r, i (i)}
            <div class="row">
              <i class="dot" class:up={r.tone === "up"} class:down={r.tone === "down"}></i>
              <span class="rn">{r.text}</span>
              <span class="badge" class:up={r.tone === "up"} class:down={r.tone === "down"}>
                {r.badge}
              </span>
            </div>
          {/each}

          <button class="ask-btn" data-testid="ask" onclick={() => onAsk(active!.demo!.ask)}>
            <svg
              viewBox="0 0 24 24"
              fill="none"
              stroke="currentColor"
              stroke-width="2"
              stroke-linecap="round"
              stroke-linejoin="round"
            >
              <path d="m22 2-7 20-4-9-9-4Z" /><path d="M22 2 11 13" />
            </svg>
            <span>{active.demo.ask}</span>
          </button>
          <div class="ask-hint">
            点了它，这句话会<b>以「你」的身份</b>出现在左边对话里（<code>ui/message</code>
            → 落点 = 这个会话）
          </div>
        </div>
        <!-- i18n-exempt-end -->
      {/if}

      <!--
        ⚠️ **开发期调试输出**（连接/读资源/沙箱这一串）—— **生产不显示**（煊拍，2026-10-16）。

        ⭐ 边界（煊）：**工作台内部的日志是「工作台服务自己的功能」**，
        Host 不代管 ⇒ 别在这里长成"用户看的工作台审计日志"。
        将来真要做，走**接口约定**（要求 MCP App 提供 log 端点去抓）—— 那是标准的事，以后再说。

        ⚠️ 用 `import.meta.env.DEV`（构建期常量）而不是 `shell.isDev`
        —— 后者语义是「当前在开发面板这一页」，不是"这是调试输出"。
      -->
      {#if import.meta.env.DEV && isMcp && sessions.get(agentId, active.id).logs.length}
        <div class="logs" data-dev-panel>
          {#each sessions.get(agentId, active.id).logs as l, i (i)}
            <div class="log-line">{l}</div>
          {/each}
        </div>
      {/if}
    {/if}
  </div>
</section>

<style>
  /* ⚠️ 它是 stage（融合 card）的右半 —— 固定宽，底色**跟聊天栏一致** */
  .wb {
    /* ⭐ 宽度由 JS 传进来（右栏是唯一被拖的那一栏，issue 297） */
    flex: 0 0 auto;
    min-width: 0;
    display: flex;
    flex-direction: column;
    border-left: 1px solid var(--border-soft);
    background: var(--pane);
    overflow: hidden;
  }

  /**
   * 浮层形态（v17 / #321）—— 中档和小档，工作台不占栏位，盖在聊天区上。
   *
   * ⚠️ **为什么用「同一份 DOM 换定位」而不是「换个容器渲染」**：
   * 这个组件里有 `frameEl`（MCP App 的 iframe）。换个 iframe 的位置 =
   * 销毁重建 = **工作台里的临时输入全没了**（用户在工作台里打了一半的字）。
   * 煊 2026-11-10 拍板：*「抽屉是为了可以看一眼或者打开来后在里面临时操作一下」*
   * ⇒ 关掉浮层再打开，里面的东西必须还在。所以 **DOM 不能动，只能改定位**。
   *
   * 宽度走 CSS 变量 `--wb-overlay-w`，由 App 按档位给（中档 420px / 小档 100%）。
   */
  .wb.wb-as-overlay {
    position: absolute;
    top: 0;
    right: 0;
    bottom: 0;
    width: var(--wb-overlay-w, min(420px, 92%));
    z-index: 2;
    border-left: 1px solid var(--border-strong);
    /* ⚠️ 用现成的 `--shadow-side`，别自己写 rgba ——
       它的注释就写着「抽屉从**侧面**滑入，`--shadow-card` 是正下方投影，方向不对」。
       我第一版手写了一份 `light-dark(rgba(0,0,0,.16), rgba(0,0,0,.42))`，
       被 `check:tokens` 当场拦下（同一个语义在 app.css 里已有 token）。 */
    box-shadow: var(--shadow-side);
    animation: wb-slide-in 0.18s cubic-bezier(0.2, 0.8, 0.2, 1);
  }

  @keyframes wb-slide-in {
    from {
      transform: translateX(14px);
      opacity: 0.6;
    }
    to {
      transform: none;
      opacity: 1;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .wb.wb-as-overlay {
      animation: none;
    }
  }

  /* ---- tab 栏 ---- */
  .wb-tabs {
    height: var(--h-chathead);
    flex: 0 0 var(--h-chathead);
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 0 8px;
    border-bottom: 1px solid var(--border-soft);
    overflow: hidden;
  }

  /**
   * 抽屉形态的返回按钮（v18）。
   *
   * 小档抽屉是**全宽**的堆叠界面 —— 没有缝可以点遮罩关掉，
   * 所以必须有一个**看得见**的退出按钮。Esc 不够：鼠标用户也得能用。
   *
   * `margin-left: auto` 推到 tabs 行最右，不额外占一行高度。
   */
  .wb-close {
    flex: 0 0 auto;
    margin-left: auto;
    width: 24px;
    height: 24px;
    display: grid;
    place-items: center;
    padding: 0;
    border: none;
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--text-3);
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
  }

  .wb-close:hover {
    background: var(--hover);
    color: var(--text);
  }

  .tab {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 8px;
    max-width: 190px;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    background: transparent;
    cursor: pointer;
    font-family: inherit;
    color: var(--text-3);
    font-size: var(--fs-meta);
    transition:
      background 0.13s,
      color 0.13s,
      border-color 0.13s;
  }

  .tab:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .tab.active {
    background: var(--pane-2);
    color: var(--text-1);
    border-color: var(--border);
  }

  .tico {
    width: 16px;
    height: 16px;
    flex: 0 0 16px;
    border-radius: 4px;
    display: grid;
    place-items: center;
    font-size: var(--fs-label);
    font-weight: var(--fw-strong);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .tname {
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .tx {
    width: 14px;
    height: 14px;
    flex: 0 0 14px;
    border-radius: 4px;
    display: grid;
    place-items: center;
    font-size: 10px;
    font-style: normal;
    color: var(--text-5);
  }

  .tx:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  /* pin 的 tab：图钉代替 ✕ */
  .pin {
    width: 13px;
    height: 13px;
    flex: 0 0 13px;
    display: grid;
    place-items: center;
    color: var(--accent);
  }

  .pin :global(svg) {
    width: 13px;
    height: 13px;
  }

  /* 未 pin 的 tab 上那个「可以 pin」的入口：低对比度常驻，hover 时变清楚 */
  .pin.ghost {
    color: var(--text-5);
    opacity: 0.4;
    transition:
      opacity 0.13s,
      color 0.13s;
  }

  .tab:hover .pin.ghost {
    opacity: 1;
    color: var(--text-2);
  }

  .pin.ghost:hover {
    color: var(--accent);
  }

  .tab-add {
    width: 28px;
    height: 28px;
    flex: 0 0 28px;
    border: 0;
    background: transparent;
    border-radius: var(--r-sm);
    color: var(--text-4);
    cursor: pointer;
    display: grid;
    place-items: center;
    font-size: 16px;
    font-family: inherit;
  }

  .tab-add:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  .tab-add.on {
    background: var(--accent-soft);
    color: var(--accent);
  }

  .tab-hint {
    margin-left: auto;
    font-size: var(--fs-label);
    color: var(--text-5);
    white-space: nowrap;
    padding-right: 4px;
  }

  /* ---- 候选行（从 ＋ 展开）---- */
  .pick-row {
    flex: 0 0 auto;
    display: flex;
    gap: 6px;
    padding: 8px 10px;
    border-bottom: 1px solid var(--border-soft);
    background: var(--sunken);
    overflow-x: auto;
  }

  .pick-card {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 6px 10px;
    border-radius: var(--r-sm);
    border: 1px solid var(--border);
    background: var(--pane-2);
    color: var(--text-2);
    font-family: inherit;
    font-size: var(--fs-meta);
    cursor: pointer;
    white-space: nowrap;
  }

  .pick-card:hover {
    border-color: var(--accent-line);
    color: var(--text-1);
  }

  .pick-ico {
    width: 18px;
    height: 18px;
    border-radius: 5px;
    display: grid;
    place-items: center;
    font-size: var(--fs-label);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .pick-sub {
    color: var(--text-5);
    font-size: var(--fs-label);
  }

  .pick-empty {
    color: var(--text-5);
    font-size: var(--fs-meta);
    padding: 6px 4px;
  }

  /* ---- body ---- */
  .wb-body {
    flex: 1;
    min-height: 0;
    position: relative;
  }

  /* ---- blank 欢迎页 ---- */
  .blank {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding: 24px;
    /*
     * ⚠️ `min-width: 0` 不能省。`.wb` 是 flex 容器（column 方向），
     * `.blank` 是它的 flex item —— flex item 的默认 `min-width` 是 **auto**，
     * 意思是「不小于内容的固有宽度」。于是里面的卡片墙（3×140+gap=436）
     * 会把 `.blank` 撑到 484（436 + 24×2 padding），**超过工作台自己的 420**，
     * 超出的部分被 `.wb` 的 `overflow: hidden` 直接裁掉 —— 没有滚动条、不报错。
     *
     * 实测：浮层 420px 时 `.blank` 被撑到 484，卡片右侧 64px 看不见。
     * ⇒ 判据：**可压缩的 flex item 一律显式写 `min-width: 0`**，
     *   否则「内容宽度」会悄悄变成「布局下限」。
     */
    min-width: 0;
  }

  .bl-ring {
    width: 46px;
    height: 46px;
    border-radius: 14px;
    display: grid;
    place-items: center;
    margin-bottom: 6px;
    border: 1px dashed var(--border-hi);
    color: var(--text-4);
  }

  .bl-ring :global(svg) {
    width: 22px;
    height: 22px;
  }

  .bl-title {
    font-size: var(--fs-body);
    color: var(--text-2);
  }

  .bl-desc {
    font-size: var(--fs-meta);
    color: var(--text-5);
    text-align: center;
    line-height: var(--lh-loose);
    max-width: 420px;
  }

  .bl-desc b {
    color: var(--text-3);
  }

  .bl-grid {
    display: grid;
    /*
     * ⚠️ **不能写 `repeat(3, 1fr)`** —— 那是「永远三列」，容器窄了它不会折叠，
     * 只会把三列一起压扁（实测 167px 宽时列宽 60.86/63.36/60.85，卡片标题全被吃掉）。
     * 而且 `1fr` 是可压缩单位，压到 0 也不报错、没有滚动条，只有人眼看得出来。
     *
     * `auto-fill + minmax(140px, 1fr)` = 「每列至少 140，放得下几列放几列」：
     *   460px → 3 列（每列 148）· 395px → 2 列（每列 193）· 288px → 2 列（每列 140）
     *   280px → 1 列 · 再窄就靠父容器的滚动兜底
     *
     * 判据：**列数是容器的结果，不是设计稿上数出来的。**
     */
    grid-template-columns: repeat(auto-fill, minmax(140px, 1fr));
    gap: 8px;
    width: 100%;
    /* ⚠️ 用 `min(460px, 100%)` 而不是 `460px` —— 浮层只有 420 时，
       写死 460 会让列数按 460 算（3 列），然后整块被裁。 */
    max-width: min(460px, 100%);
    margin-top: 16px;
  }

  .bl-card {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    padding: 14px 8px;
    border-radius: var(--r-item);
    cursor: pointer;
    font-family: inherit;
    background: var(--pane-2);
    border: 1px solid var(--border-soft);
    transition:
      border-color 0.13s,
      transform 0.13s;
  }

  .bl-card:hover {
    border-color: var(--accent-line);
    transform: translateY(-2px);
  }

  .bl-ico {
    width: 32px;
    height: 32px;
    border-radius: 9px;
    display: grid;
    place-items: center;
    font-size: var(--fs-name);
    font-weight: var(--fw-strong);
    background: var(--accent-soft);
    color: var(--accent);
  }

  .bl-nm {
    font-size: var(--fs-meta);
    color: var(--text-2);
  }

  .bl-sub {
    font-size: var(--fs-label);
    color: var(--text-5);
  }

  /* ---- 工作台页面（模拟 MCP App）---- */
  .frame {
    width: 100%;
    height: 100%;
    border: 0;
    display: block;
    /* token-exempt: iframe 的**默认底**（web 白）—— 表达的不是我们的主题色，
     * 而是「外部页面加载前的底色」。改它会改变现有行为，不在 token 化范围内。 */
    background: #fff;
  }

  .pg {
    padding: 20px 22px;
  }

  .pg-title {
    font-size: 15px;
    color: var(--text-1);
    font-weight: var(--fw-strong);
  }

  .pg-sub {
    font-size: var(--fs-meta);
    color: var(--text-5);
    margin-top: 5px;
  }

  .stat-row {
    display: flex;
    gap: 10px;
    margin: 16px 0 18px;
  }

  .stat {
    flex: 1;
    background: var(--pane-2);
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    padding: 10px 12px;
  }

  .stat .k {
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .stat .v {
    font-size: 18px;
    color: var(--text-1);
    margin-top: 3px;
    font-weight: var(--fw-strong);
  }

  .list-head {
    font-size: var(--fs-name);
    color: var(--text-5);
    margin-bottom: 8px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 10px;
    background: var(--pane-2);
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    padding: 9px 11px;
    margin-bottom: 6px;
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-5);
    flex: 0 0 7px;
  }

  .dot.up {
    background: var(--ok);
  }

  .dot.down {
    background: var(--danger);
  }

  .rn {
    flex: 1;
  }

  .badge {
    font-size: var(--fs-label);
    color: var(--text-3);
    border: 1px solid var(--border);
    border-radius: 6px;
    padding: 2px 7px;
    white-space: nowrap;
    background: var(--sunken);
  }

  .badge.up {
    color: var(--ok);
    border-color: var(--ok-line);
  }

  .badge.down {
    color: var(--danger);
    border-color: var(--danger-line);
  }

  .ask-btn {
    width: 100%;
    margin-top: 16px;
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 8px;
    padding: 10px;
    border-radius: var(--r-item);
    cursor: pointer;
    font-family: inherit;
    background: var(--accent-soft);
    border: 1px solid var(--accent-line);
    color: var(--accent);
    font-size: var(--fs-meta);
  }

  .ask-btn :global(svg) {
    width: 15px;
    height: 15px;
  }

  .ask-btn:hover {
    background: var(--accent-hi);
  }

  .ask-hint {
    font-size: var(--fs-label);
    color: var(--text-5);
    text-align: center;
    margin-top: 8px;
  }

  .ask-hint code {
    color: var(--text-3);
  }

  /* ---- 真 MCP App 的失败态 + 宿主日志 ---- */
  .overlay {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 8px;
    background: var(--overlay);
    color: var(--danger);
    font-size: var(--fs-body);
    text-align: center;
    padding: 20px;
  }

  .overlay code {
    color: var(--text-3);
    font-size: var(--fs-meta);
    max-width: 100%;
    overflow-wrap: anywhere;
  }

  .overlay small {
    color: var(--text-4);
    font-size: var(--fs-meta);
  }

  .logs {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    max-height: 104px;
    border-top: 1px solid var(--border-soft);
    background: var(--overlay);
    padding: 6px 12px;
    font-family: var(--font-mono);
    font-size: var(--fs-meta);
    line-height: var(--lh-body);
    color: var(--ok);
    overflow: auto;
  }

  .log-line {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
