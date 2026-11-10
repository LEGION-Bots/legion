<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { navBottom, navMain, type NavItem } from "$lib/shell/nav";
  import { DEV_MODE } from "$lib/shell/shell.svelte";
  import type { Agent } from "$lib/workbench/model";
  import {
    formatCredits,
    quotaLevel,
    quotaRatio,
  } from "$lib/account/model";
  import { getAccountStore } from "$lib/account/store.svelte";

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
   * ⭐ **UI 文案叫「伙伴」，模型上是 `Agent`**（2026-10-24 煊改的，曾叫「会话」）。
   *
   * 为什么改：叫「会话」会让人以为一个 agent 能有多段会话（那是已否掉的误解：
   * 一个 profile = 一个 agent = 永远同一个会话）。
   * ⇒ **界面词和代码名不必一致**：界面说「伙伴」（人话），代码写 `Agent`（领域模型）。
   *
   * ⚠️ 这一列是**真扫 profiles 目录**来的（`store.loadAgents()`），
   * 不再是夹具里的假 agent。⇒ 它**可以是空的**，也可以扫失败。
   */
  let {
    agents,
    activeId,
    loaded,
    error,
    onSelect,
    badgesOf,
    activeNav,
    onSelectNav,
    onOpenAccount,
    onNewPartner,
    /**
     * **图标栏形态**（v17 / #321）—— 小档（stage ≤ 385）时收起成 56px，只留图标。
     *
     * ⚠️ 这是**纯呈现属性**：不改数据流、不改选中项、不卸载任何东西。
     *    收起再展开，列表滚动位置和选中都还在（同 AGENTS.md §2.4「刷新不许打断用户」）。
     *    文字靠 `title` 兜底（Windows 11 NavigationView 的 Minimal 档同样做法）。
     */
    rail = false,
  }: {
    agents: Agent[];
    /** null = 还没选中任何伙伴（列表为空时） */
    activeId: string | null;
    /** 扫完了没（区分「还在扫」和「扫出来是空的」） */
    loaded: boolean;
    /** 扫失败的原因（空 = 没失败） */
    error: string;
    onSelect: (id: string) => void;
    /** 会话行右侧的招牌：这个 agent **pin** 的工作台 badge */
    badgesOf: (a: Agent) => string[];
    activeNav: string;
    onSelectNav: (item: NavItem) => void;
    /** ⭐ 点账户条目 = **跳进设置的 account 节**（不是切视图） */
    onOpenAccount: () => void;
    /**
     * 点伙伴列表右上角的 `＋` —— **直接打开 settings/伙伴**（2026-10-25 煊定）。
     *
     * ⚠️ 不在这里弹简化版创建框：创建需要工牌实时预览 + 二次确认，那是一整块界面。
     * 弹两套 = 迟早漂移。⇒ 把用户送到**唯一的那一处**。
     */
    onNewPartner: () => void;
    /** 图标栏形态（v17 / #321）—— 小档时只留图标，见上面的注释 */
    rail?: boolean;
  } = $props();

  const isActive = (id: string) => activeNav === id;

  const account = getAccountStore();

  /**
   * 侧栏账户条目显示什么 —— **只读 store + 纯函数**，不做判断。
   *
   * ⚠️ 三态判定只走 `account/model.ts`（`quotaLevel`），这里只决定"取哪几个字"。
   */
  const acct = $derived(account.info);
  const level = $derived(quotaLevel(acct));
  /** 名字位：未登录显示「未登录」（**不编账号名**） */
  const acctName = $derived(
    acct.signedIn ? (acct.name ?? t().account.signedOut) : t().account.signedOut,
  );
  /** 数字位：**不知道时显示破折号，不显示 0**（0 和"不知道"是两件事） */
  const acctCredits = $derived(formatCredits(acct.balance, t().account.noData));
  /** 悬停浮层的开关（纯视图状态，留在组件里） */
  let tipOpen = $state(false);
</script>

<aside class="sidebar" class:rail data-testid="sidebar" data-rail={rail}>
  <div class="side-scroll scroll">
    <!-- ① 上：系统功能入口（平台界面，不是工作台）-->
    <div class="sec">
      <div class="sec-label">{t().sidebar.system}</div>
      {#each navMain as item (item.id)}
        <button
          class="side-item"
          class:active={isActive(item.id)}
          data-nav={item.id}
          title={t().nav[item.id]}
          aria-label={t().nav[item.id]}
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

    <!-- ② 下：伙伴列表（真扫 profiles 目录） -->
    <div class="sec">
      <div class="sec-label">
        {t().partners.title}
        <button
          class="sec-add"
          data-testid="side-new-partner"
          aria-label={t().partners.newPartner}
          title={t().partners.newPartner}
          onclick={onNewPartner}
        >＋</button>
      </div>

      <!-- ⚠️ 三种状态分开显示，**不能都画成"空列表"**：
           还在扫 ≠ 扫出来是空的 ≠ 扫失败了。三者含义完全不同。 -->
      {#if !loaded}
        <p class="sec-note">{t().partners.loading}</p>
      {:else if error}
        <!-- ⚠️ 把错误原文显示出来（不是笼统的"加载失败"）—— 能直接看出哪里的问题 -->
        <p class="sec-note err" title={error}>{t().partners.loadFailed}：{error}</p>
      {:else if agents.length === 0}
        <p class="sec-note">
          {t().partners.empty}
          <br />
          <span class="hint">{t().partners.emptyHint}</span>
        </p>
      {/if}

      {#each agents as a (a.id)}
        <button
          class="agent"
          class:active={a.id === activeId}
          data-session={a.id}
          title={a.name}
          aria-label={a.name}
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
    <!-- ⭐ 账户条目（2026-10-18 煊拍）：**主形态就是一行** `[icon] 名字 …… 额度`。
         它不是 nav item（不切视图、不参与 active 高亮）—— 点它 = 跳进设置的 account 节。
         详细信息在**悬停浮层**里，不占常驻空间。 -->
    <!-- ⚠️⚠️ **图标栏形态下不弹悬浮面板**（煊 2026-11-10 验收时定）：
         56px 里塞「今日已用 / 本月已用 / 余额 / 登录后同步额度与设备」是
         纯溢出（实测文字竖排、跟图标重叠）。而且图标栏本来就没有横向空间，
         浮层只能盖住左树 —— 那不是「看一眼就走」，那是「打断」。
         ⇒ rail 下 `tipOpen` 恒为 false（连悬停都不开），要点就进设置看。 -->
    <div
      class="acct-wrap"
      role="button"
      tabindex="0"
      data-testid="side-account"
      aria-label={t().nav.account}
      onmouseenter={() => (tipOpen = !rail)}
      onmouseleave={() => (tipOpen = false)}
      onfocus={() => (tipOpen = !rail)}
      onblur={() => (tipOpen = false)}
      onclick={onOpenAccount}
      onkeydown={(e) => {
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          onOpenAccount();
        }
      }}
    >
      <span class="acct" class:is-hover={tipOpen}>
        <span class="ai">
          <svg
            viewBox="0 0 24 24"
            fill="none"
            stroke="currentColor"
            stroke-width="1.8"
            stroke-linecap="round"
            stroke-linejoin="round"
          ><circle cx="12" cy="8" r="4" /><path d="M4 21a8 8 0 0 1 16 0" /></svg>
        </span>
        <span class="nm">{acctName}</span>
        <span class="pts" class:warn={level === "low" || level === "out"}>{acctCredits}</span>
      </span>

      <!-- 悬停浮层：三个数看完就走。⚠️ 侧栏在底部 ⇒ 向上浮出。 -->
      {#if tipOpen}
        <div class="acct-tip" data-testid="acct-tip">
          {#if acct.signedIn}
            <div class="th">
              <div class="tv">{(acct.name ?? "?").slice(0, 1)}</div>
              <div>
                <div class="tn">{acct.name ?? t().account.signedOut}</div>
                {#if acct.email}<div class="tm">{acct.email}</div>{/if}
              </div>
            </div>
            <div class="tb">
              <div class="tr">
                <span class="k">{t().account.todayUsed}</span>
                <span class="v"
                  ><b>{formatCredits(acct.usedToday, t().account.noData)}</b>
                  {t().account.unitCredits}</span
                >
              </div>
              <div class="tr">
                <span class="k">{t().account.monthUsed}</span>
                <span class="v" class:warn={level === "low" || level === "out"}>
                  <b>{formatCredits(acct.usedThisMonth, t().account.noData)}</b>
                  {#if acct.monthlyQuota !== null}
                    / {formatCredits(acct.monthlyQuota)}
                  {/if}
                </span>
              </div>
              {#if quotaRatio(acct) !== null}
                <div class="bar">
                  <i
                    class:warn={level === "low" || level === "out"}
                    style="width:{(quotaRatio(acct) ?? 0) * 100}%"
                  ></i>
                </div>
              {/if}
              <div class="tr" style="padding-top:6px">
                <span class="k">{t().account.balance}</span>
                <span class="v" class:warn={level === "low" || level === "out"}>
                  <b>{formatCredits(acct.balance, t().account.noData)}</b>
                  {t().account.unitCredits}
                </span>
              </div>
            </div>
            <div class="tf" class:mute={level === "ok" || level === "unknown"}>
              {#if level === "out"}
                {t().account.outHint}
              {:else if level === "low"}
                {t().account.lowHint}
              {:else}
                {t().account.openSettings}
              {/if}
            </div>
          {:else}
            <div class="th">
              <div class="tv out">?</div>
              <div>
                <div class="tn">{t().account.signedOut}</div>
                <div class="tm">{t().account.gateNote}</div>
              </div>
            </div>
            <div class="tb">
              <div class="tr"
                ><span class="k">{t().account.todayUsed}</span><span class="v"
                  >{t().account.noData}</span
                ></div
              >
              <div class="tr"
                ><span class="k">{t().account.monthUsed}</span><span class="v"
                  >{t().account.noData}</span
                ></div
              >
              <div class="tr"
                ><span class="k">{t().account.balance}</span><span class="v"
                  >{t().account.noData}</span
                ></div
              >
            </div>
            <div class="tf mute">{t().account.signInToSync}</div>
          {/if}
        </div>
      {/if}
    </div>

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
    transition: flex-basis 0.18s ease, width 0.18s ease;
  }

  /**
   * 图标栏形态（v17 / #321）—— 小档（stage ≤ 385 ≈ 窗口 ≤ 641）时收起。
   *
   * 判据同 Windows 11 NavigationView 的 `Minimal` 档：**只留图标，文字走 tooltip**。
   * ⚠️ 用 `width` + `flex-basis` 一起改（只改一个在 flex 容器里不生效）。
   * ⚠️ 收起状态**不卸载任何东西** —— 只是把文字 span 藏起来，
   *    展开回来时列表位置、选中项、滚动都还在。
   */
  .sidebar.rail {
    width: 56px;
    flex: 0 0 56px;
    overflow: hidden;
  }

  /* ⚠️ 不用 `:global` —— 这些类都是本组件模板里的元素，
     Svelte 的 scoped 样式本来就够；`:global` 会绕过作用域，
     万一别处也有 `.side-item` 就被误伤（AGENTS.md 踩过的「通用类名撞车」）。 */
  .sidebar.rail .sec-label {
    /* 分组标题在 56px 里放不下 —— 用一条细线代替，保住「有分组」这个信息 */
    height: 1px;
    padding: 0;
    /* 走间距 token（--sp-2=8 / --sp-3=12）—— 字面量会被 check:tokens 拦 */
    margin: var(--sp-2) var(--sp-3);
    overflow: hidden;
    background: var(--border-soft);
    font-size: 0;
  }

  .sidebar.rail .side-item,
  .sidebar.rail .agent {
    justify-content: center;
    padding-left: 0;
    padding-right: 0;
    gap: 0;
  }

  /* 只留图标 / 头像，其余文字全藏 */
  .sidebar.rail .side-item > span,
  .sidebar.rail .agent .meta {
    display: none;
  }

  /**
   * ⚠️ **图标栏里 account 只留图标**（煊 2026-11-10 定）。
   *
   * 56px 宽减去 padding 只剩 ~38px，`.nm`（名字）和 `.pts`（积分）塞进去
   * 就是**竖排溢出**（实测逐字换行、跟图标重叠，见验收截图）。
   * 而且图标栏本来就没有横向空间 —— 这两个信息只能进设置看。
   *
   * ⚠️ 不能只靠「不弹浮层」：`.nm` / `.pts` 是**常驻**在条目里的，不是浮层内容。
   */
  .sidebar.rail .acct .nm,
  .sidebar.rail .acct .pts {
    display: none;
  }

  .sidebar.rail .acct-wrap,
  .sidebar.rail .acct {
    justify-content: center;
    padding-left: 0;
    padding-right: 0;
  }

  .sidebar.rail .agent .av {
    /* 头像稍微放大一点 —— 56px 里它是唯一的识别特征 */
    width: 26px;
    height: 26px;
    flex-basis: 26px;
  }

  .sidebar.rail .agent .wbs {
    /* 招牌（pin 的工作台）在 rail 里没地方放 */
    display: none;
  }

  .sidebar.rail .sec-add {
    display: none;
  }

  @media (prefers-reduced-motion: reduce) {
    .sidebar {
      transition: none;
    }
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

  /**
   * ⚠️ 列表的三种非正常态（还在扫 / 扫失败 / 扫出来是空的）。
   * 用**同一套样式**但内容不同 —— 因为它们的共同点是「这一列现在没有可点的行」，
   * 区别在文字里说清。错误态额外上警告色（只有它需要人动手）。
   */
  .sec-note {
    margin: 0;
    padding: 8px 10px 10px;
    font-size: var(--fs-meta);
    line-height: 1.5;
    color: var(--text-5);
  }

  .sec-note .hint {
    font-size: var(--fs-meta);
    opacity: 0.75;
  }

  .sec-note.err {
    color: var(--warn, var(--text-4));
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

  /* ---- ⭐ 账户条目（2026-10-18）：一行 + 悬停浮层 ---- */

  .acct-wrap {
    position: relative;
  }

  /* 主形态：跟 .side-item 同密度 —— 它是侧栏里的一个条目，不是一块卡片 */
  .acct {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 6px 9px;
    border: 1px solid transparent;
    border-radius: var(--r-sm);
    background: transparent;
    cursor: pointer;
    text-align: left;
  }

  .acct:hover,
  .acct.is-hover {
    background: var(--hover);
    border-color: var(--border);
  }

  .acct .ai {
    width: 16px;
    height: 16px;
    flex: 0 0 16px;
    display: grid;
    place-items: center;
    color: var(--text-3);
  }

  .acct .ai :global(svg) {
    width: 15px;
    height: 15px;
    display: block;
  }

  .acct .nm {
    flex: 1;
    min-width: 0;
    font-size: var(--fs-body);
    color: var(--text-1);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .acct .pts {
    flex: 0 0 auto;
    font-size: var(--fs-meta);
    font-variant-numeric: tabular-nums;
    color: var(--text-4);
  }

  .acct .pts.warn {
    color: var(--accent);
  }

  /* 悬停浮层：⚠️ 侧栏在底部 ⇒ **向上**浮出 */
  .acct-tip {
    position: absolute;
    left: 2px;
    right: 2px;
    bottom: calc(100% + 8px);
    z-index: 30;
    padding: 12px 14px;
    border-radius: var(--r-pane);
    border: 1px solid var(--border-strong);
    background: var(--pane-2);
    box-shadow: 0 16px 40px var(--shadow-card);
    pointer-events: none;
  }

  .acct-tip .th {
    display: flex;
    align-items: center;
    gap: 9px;
  }

  .acct-tip .tv {
    width: 26px;
    height: 26px;
    flex: 0 0 26px;
    border-radius: 8px;
    display: grid;
    place-items: center;
    font-size: var(--fs-body);
    font-weight: 600;
    background: var(--accent-soft);
    color: var(--accent);
  }

  .acct-tip .tv.out {
    background: transparent;
    border: 1px dashed var(--border-hi);
    color: var(--text-5);
  }

  .acct-tip .tn {
    font-size: var(--fs-body);
    font-weight: 600;
    color: var(--text-1);
  }

  .acct-tip .tm {
    margin-top: 1px;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }

  .acct-tip .tb {
    margin-top: 11px;
    padding-top: 9px;
    border-top: 1px solid var(--border-soft);
  }

  .acct-tip .tr {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    padding: 3px 0;
    font-size: var(--fs-meta);
  }

  .acct-tip .k {
    color: var(--text-4);
  }

  .acct-tip .v {
    color: var(--text-1);
    font-variant-numeric: tabular-nums;
  }

  .acct-tip .v b {
    font-weight: 600;
  }

  .acct-tip .v.warn {
    color: var(--accent);
  }

  .acct-tip .bar {
    height: 4px;
    margin: 7px 0 1px;
    border-radius: var(--r-sm);
    background: var(--sunken-2);
    overflow: hidden;
  }

  .acct-tip .bar i {
    display: block;
    height: 100%;
    border-radius: var(--r-sm);
    background: var(--accent);
  }

  .acct-tip .bar i.warn {
    background: var(--danger);
  }

  .acct-tip .tf {
    margin-top: 10px;
    padding-top: 9px;
    border-top: 1px solid var(--border-soft);
    font-size: var(--fs-meta);
    color: var(--accent);
  }

  .acct-tip .tf.mute {
    color: var(--text-4);
  }
</style>
