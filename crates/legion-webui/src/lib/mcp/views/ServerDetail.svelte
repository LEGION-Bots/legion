<script lang="ts">
  /**
   * **产品页** —— 点发现页某张卡后进入的独立页面（app store 风格下钻）。
   *
   * ## 它回答什么
   *
   * 「这个 server 到底是什么、从哪来、我要不要装它」。发现页的一行卡片
   * 装不下这些，以前点卡片直接弹安装框 —— 用户连「它干嘛的」都没看清
   * 就被问「要填 token 吗」。这里补上中间那一层：先讲清楚，再决定装不装。
   *
   * ## 数据边界
   *
   * 只显示 `mcpStore.detailTarget`（一个 HubEntry）。Hub 的数据**不可信**
   * （开放投稿），所以：
   * - 外链在 `normalize.ts` 已挡成只认 `https://` —— 这里直接用，不再拼
   * - iframe 的 `src` 同样是那个已净化的 https URL
   * - 挂 iframe **之前**先经 `allowPreviewNav` 把 homeUrl 的 origin 注册进主窗口
   *   导航守卫（先验后挂）—— 不注册就是白板，见下方 `$effect`
   * - `description` / `title` 原样显示（svelte 默认转义，不注入）
   *
   * ## Install 复用
   *
   * 「安装」按钮调 `mcpStore.openInstall(entry)` —— 和以前点卡片是同一个
   * `installTarget` → `InstallDialog` 链路，没有第二份安装表单。
   *
   * ## 视觉（2026-12-12 精修）
   *
   * 从「Button/Badge 散在裸 flex 上」改成 shadcn 组件搭层次：
   * `Card` 做底、`Avatar` 带首字母兜底、`Separator` 分隔操作区、外链走
   * `Button` + 图标。hero 两栏：左信息、右操作（安装 + 官网 / 源码）。
   * 预览区不可内嵌 / 无链接时用 shadcn `Empty` 做空状态。
   */
  import { mcpStore } from "../store.svelte";
  import { ipc } from "$lib/ipc";
  import { t } from "$lib/i18n/index.svelte";
  import type { HubEntry } from "../hub/types";
  import { authBadgeLabel } from "../model";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import * as Card from "$lib/components/ui/card/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import { Separator } from "$lib/components/ui/separator/index.js";
  import * as Empty from "$lib/components/ui/empty/index.js";
  import ArrowLeftIcon from "@lucide/svelte/icons/arrow-left";
  import ExternalLinkIcon from "@lucide/svelte/icons/external-link";
  import CodeXmlIcon from "@lucide/svelte/icons/code-xml";
  import GlobeIcon from "@lucide/svelte/icons/globe";
  import LockIcon from "@lucide/svelte/icons/lock";
  import LoaderCircleIcon from "@lucide/svelte/icons/loader-circle";

  /** 进入时锁定这一条 —— 返回/搜索时组件会重建，不存在「半路换了 entry」 */
  const entry: HubEntry | undefined = $derived(mcpStore.detailTarget ?? undefined);

  /** 图标色 —— 跟发现页卡片同一条规则（同一个 server 每次同一个颜色） */
  function iconHue(e: HubEntry): number {
    let h = 0;
    for (const c of e.name) h = (h * 31 + c.charCodeAt(0)) % 360;
    return h;
  }
  function initial(e: HubEntry): string {
    return (e.title ?? e.name).slice(0, 1).toUpperCase();
  }

  /**
   * 这个外链能不能 iframe 内嵌 —— 只按 host 判，不猜。
   *
   * github.com 实测返回 `X-Frame-Options: deny` + `frame-ancestors 'none'`，
   * 嵌进去只会是空白页；直接给降级卡（原型真机验过）。其它 host 让 iframe
   * 自己尝试（多数站点能嵌），同时**始终**给「新窗口打开」逃生口 ——
   * 万一对方也 deny，用户有路可走。
   *
   * ⚠️ 这是「已知会 deny 的先挡」，不是「判得出所有能嵌的」。iframe 没有
   * JS 可读的信号：XFO 拒绝时 `load` 照样触发，跨域又读不到响应头/DOM，
   * 所以无法通用检测。登记成已知未结，不吹成通用检测。
   */
  function isGithub(url: string): boolean {
    try {
      return /(^|\.)github\.com$/i.test(new URL(url).hostname);
    } catch {
      return false;
    }
  }
  function hostOf(url: string): string {
    try {
      return new URL(url).hostname;
    } catch {
      return url;
    }
  }

  function needsCredential(e: HubEntry): boolean {
    return e.env.some((v) => v.required || v.secret);
  }

  /** registry 登记的认证方式（纯展示；未知值原文，没声明返回 undefined） */
  function authLabel(e: HubEntry): string | undefined {
    return authBadgeLabel(e.auth, t().mcp);
  }

  /**
   * 外链按钮统一走这里 —— 净化过的 https URL，交给**系统默认浏览器**。
   *
   * ⚠️ 不能用 `window.open(...,"_blank")`：Tauri WebView 里 `_blank` 不转给
   * 系统浏览器，点了没反应（真包两平台复现）。项目里打开外链的统一姿势是
   * `openWithDefault` —— Rust 侧对 http(s) 走 `tauri_plugin_opener::open_url`，
   * 跟 CastApp 地址栏「在系统浏览器打开」、OAuth 授权页是同一条链路。
   *
   * 失败要说原话 —— 静默失败时用户以为按钮坏了（这正是这次的病）。
   */
  let linkError = $state("");
  async function openExternal(url: string | undefined) {
    if (!url) return;
    linkError = "";
    try {
      await ipc.call("openWithDefault", { path: url });
    } catch (e) {
      linkError = t().mcp.detailOpenFailed(e instanceof Error ? e.message : String(e));
    }
  }

  /**
   * 导航守卫放行确认后的 iframe src。
   *
   * null = 尚未注册 / 已注销 / 注册失败 —— **一律不挂 iframe**。
   * 这是「先验后挂」的命门：iframe 一挂 src 就发起导航，守卫若还没收到注册
   * 就 Cancel ⇒ 白板。所以只有 allowPreviewNav 落地后才把值填进来。
   */
  let navUrl = $state<string | null>(null);
  /** 正在 await 注册 —— 这段显示 loading，不落进「无法内嵌」降级卡（那会闪一下错误文案）。 */
  let registering = $state(false);

  /** 预览区四态，模板分支和 data-preview-phase 钩子共用同一份判断（不写两遍）。 */
  let previewPhase = $derived(
    navUrl
      ? "iframe"
      : registering
        ? "pending"
        : entry?.homeUrl || entry?.repositoryUrl
          ? "fallback"
          : "none"
  );

  $effect(() => {
    const url = entry?.homeUrl;
    // 换 server / 离开：先撤掉上一份，杜绝 stale iframe 继续挂着
    navUrl = null;
    registering = false;
    // GitHub（已知 deny）和没有 homeUrl 的都不注册、不内嵌，走下面的降级卡
    if (!url || isGithub(url)) return;

    let cancelled = false;
    registering = true;
    // ⭐ 先验：await 注册落地。注意 .then/.catch 里再判断 cancelled —— 这是竞态护栏：
    //    若用户在这期间切了 server，清理函数已把 cancelled 置 true，旧的注册晚到
    //    也不能把 navUrl 填回去（否则会挂上上一个 server 的 iframe）。
    const allowP = ipc.call("allowPreviewNav", { url }).then(
      () => {
        if (cancelled) return;
        navUrl = url;
        registering = false;
      },
      () => {
        // 注册失败 ⇒ 保持 navUrl=null，退回降级卡（挂上去也只会白板）。不伪装成功。
        if (!cancelled) registering = false;
      }
    );

    return () => {
      cancelled = true;
      // ⭐ 等 allow 落地再 unallow，避免 IPC 乱序：allow 还没到 Rust、unallow
      //    先到了（集合里本没有，no-op），然后 allow 才到 ⇒ origin 白残留。
      void allowP.finally(() => {
        void ipc.call("unallowPreviewNav", { url }).catch(() => {});
      });
    };
  });

  /** 自定义源的显示名（订阅源列表里的 name；找不到就退回 id） */
  function sourceLabel(id: string): string {
    return mcpStore.registries.find((r) => r.id === id)?.name ?? id;
  }
</script>

{#if entry}
  <div class="detail">
    <!-- 顶部：返回 + 来源徽章 -->
    <div class="topbar">
      <Button variant="ghost" size="sm" onclick={() => mcpStore.closeDetail()}>
        <ArrowLeftIcon data-icon="inline-start" />
        {t().mcp.detailBack}
      </Button>
      <span class="spacer"></span>
      {#if entry.version !== "unknown"}
        <Badge variant="secondary">{t().mcp.detailVersion} {entry.version}</Badge>
      {/if}
      {#if authLabel(entry)}
        <Badge variant="outline" title={t().mcp.authHint}>{authLabel(entry)}</Badge>
      {/if}
      <!--
        ⚠️ 内置源（`builtin` = 「精选」/ dgc 自营 registry）对用户隐藏（煊 2026-12-16）——
        这条不显示。自定义源显示它自己的名字（订阅源列表里找，找不到才退回 id）。
      -->
      {#if entry.source !== "builtin"}
        <Badge variant="outline">{sourceLabel(entry.source)}</Badge>
      {/if}
    </div>

    {#if linkError}
      <p class="link-error" role="alert">{linkError}</p>
    {/if}

    <!-- Hero：Card 承载，左信息 / 右操作 -->
    <Card.Root class="hero-card">
      <Card.Content class="hero">
        <div class="hero-grid">
        <div class="hero-main">
          <div class="hero-idrow">
            <Avatar.Root class="hero-avatar" style="background:hsl({iconHue(entry)} 32% 38%)">
              {#if entry.icon}
                <Avatar.Image src={entry.icon} alt="" referrerpolicy="no-referrer" />
              {/if}
              <Avatar.Fallback class="hero-fallback">{initial(entry)}</Avatar.Fallback>
            </Avatar.Root>
            <div class="hero-titles">
              <h1 class="hero-title">{entry.title ?? entry.name}</h1>
              {#if (entry.title ?? entry.name) !== entry.name}
                <p class="id">{entry.name}</p>
              {/if}
            </div>
          </div>
          <p class="desc">{entry.description || "—"}</p>
          {#if entry.tags && entry.tags.length > 0}
            <div class="hero-tags">
              {#each entry.tags as tag (tag)}
                <Badge variant="outline">{tag}</Badge>
              {/each}
            </div>
          {/if}
          {#if needsCredential(entry)}
            <span class="cred">
              <LockIcon data-icon="inline-start" />
              {t().mcp.needsCredential}
            </span>
          {/if}
        </div>

        <!-- 右操作区：安装主按钮 + 外链按钮。竖排分隔，窄屏换行到下方 -->
        <div class="hero-actions">
          <Button class="install-btn" onclick={() => mcpStore.openInstall(entry)}>
            {t().mcp.detailInstall}
          </Button>
          {#if entry.homeUrl || entry.repositoryUrl}
            <Separator class="act-sep" />
            <div class="link-btns">
              {#if entry.homeUrl}
                <Button variant="outline" size="sm" onclick={() => openExternal(entry.homeUrl)}>
                  <GlobeIcon data-icon="inline-start" />
                  {t().mcp.detailHome}
                  <ExternalLinkIcon data-icon="inline-end" />
                </Button>
              {/if}
              {#if entry.repositoryUrl}
                <Button variant="outline" size="sm" onclick={() => openExternal(entry.repositoryUrl)}>
                  <CodeXmlIcon data-icon="inline-start" />
                  {t().mcp.detailSource}
                  <ExternalLinkIcon data-icon="inline-end" />
                </Button>
              {/if}
            </div>
          {/if}
        </div>
        </div>
      </Card.Content>
    </Card.Root>

    <!-- 预览区：主页 iframe / GitHub 降级卡 / 没有链接 -->
    <section class="preview" data-preview-phase={previewPhase}>
      <h2>{t().mcp.detailPreview}</h2>
      <Card.Root class="preview-card flex-1 min-h-0 flex flex-col">
        <Card.Content class="preview-body flex-1 min-h-0 flex flex-col">
          {#if previewPhase === "iframe" && navUrl}
            <!-- 已通过导航守卫放行（先验后挂）⇒ 挂 iframe，同时始终给新窗口逃生口 -->
            <div class="frame-wrap flex-1 min-h-0">
              <iframe
                class="frame"
                src={navUrl}
                title={t().mcp.detailPreview}
                referrerpolicy="no-referrer"
                loading="lazy"
              ></iframe>
              <div class="frame-escape">
                <Button variant="outline" size="sm" onclick={() => openExternal(entry.homeUrl)}>
                  <ExternalLinkIcon data-icon="inline-start" />
                  {t().mcp.detailOpenExternal}
                </Button>
              </div>
            </div>
          {:else if previewPhase === "pending"}
            <div class="preview-pending">
              <LoaderCircleIcon class="size-5 animate-spin" />
              <span>{t().mcp.detailPreviewLoading}</span>
            </div>
          {:else if entry.homeUrl || entry.repositoryUrl}
            <!-- GitHub（已知 deny）或只有源码链接 ⇒ 空状态，不嵌空白 -->
            {@const link = (entry.homeUrl ?? entry.repositoryUrl)!}
            <Empty.Root>
              <Empty.Header>
                <Empty.Media variant="icon"><CodeXmlIcon /></Empty.Media>
                <Empty.Title>{t().mcp.detailCannotEmbed}</Empty.Title>
                <Empty.Description>{t().mcp.detailNotEmbeddable(hostOf(link))}</Empty.Description>
              </Empty.Header>
              <Empty.Content>
                <Button variant="outline" size="sm" onclick={() => openExternal(link)}>
                  <ExternalLinkIcon data-icon="inline-start" />
                  {t().mcp.detailOpenExternal}
                </Button>
              </Empty.Content>
            </Empty.Root>
          {:else}
            <Empty.Root>
              <Empty.Header>
                <Empty.Media variant="icon"><GlobeIcon /></Empty.Media>
                <Empty.Description>{t().mcp.detailNoLinks}</Empty.Description>
              </Empty.Header>
            </Empty.Root>
          {/if}
        </Card.Content>
      </Card.Root>
    </section>
  </div>
{/if}

<style>
  /* 产品页自己滚（外层 cbody 已经是 overflow:auto，这里只管内部节奏） */
  .detail {
    display: flex;
    flex-direction: column;
    gap: var(--sp-4);
    padding-bottom: var(--sp-6);
    /* 撑满 cbody 的确定高度，preview 才能把剩余空间分给 iframe。
       cbody 是 flex:1 + min-height:0 的定高滚动容器，这里 100% 有参照。 */
    min-height: 100%;
  }

  .topbar {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }
  .topbar .spacer { flex: 1; }

  /* 外链打开失败要说原话 —— 静默失败时用户以为按钮坏了 */
  .link-error {
    margin: 0;
    font-size: var(--fs-meta);
    color: var(--danger);
    white-space: pre-wrap;
  }

  /* ── Hero Card ── */
  /* 两栏：左信息 / 右操作。
     ⚠️ grid 挂自己的 .hero-grid，不挂 Card.Content 的 class ——
     `.hero-card :global(.hero)` 这种跨组件 class 穿透在 Svelte 5 里没命中
     （真机量到 display:block），改包一层自己的 div 最稳。 */
  .hero-grid {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: start;
    gap: var(--sp-5);
  }
  @media (max-width: 560px) {
    .hero-grid { grid-template-columns: 1fr; }
  }
  .hero-main {
    min-width: 0;
  }
  .hero-idrow {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
  }
  .hero-avatar {
    width: 64px;
    height: 64px;
    border-radius: var(--r-item);
  }
  .hero-avatar :global(.hero-fallback) {
    border-radius: var(--r-item);
    /* token-exempt: 头像首字母压在 hsl 实底上，需恒定白字；主题 foreground 会随深浅翻转，不能替代 */
    color: #fff;
    font-size: 26px;
    font-weight: 600;
  }
  .hero-titles { min-width: 0; }
  .hero-title {
    margin: 0;
    font-size: 22px;
    line-height: 1.25;
    font-weight: 650;
    color: var(--text-1);
    overflow-wrap: anywhere;
  }
  .id {
    margin: var(--sp-hair) 0 0;
    font-size: var(--fs-meta);
    color: var(--text-4);
    overflow-wrap: anywhere;
  }
  .desc {
    margin: var(--sp-3) 0 0;
    font-size: var(--fs-body);
    line-height: 1.6;
    color: var(--text-2);
    max-width: 62ch;
  }
  .cred {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
    margin-top: var(--sp-3);
    font-size: var(--fs-meta);
    color: var(--text-3);
  }
  .hero-tags {
    display: flex;
    flex-wrap: wrap;
    gap: var(--sp-1);
    margin-top: var(--sp-3);
  }

  /* 右操作区 —— 安装主按钮 + 分隔 + 外链按钮 */
  .hero-actions {
    display: flex;
    flex-direction: column;
    align-items: stretch;
    gap: var(--sp-2);
    min-width: 168px;
  }
  .hero-actions :global(.install-btn) {
    width: 100%;
  }
  .hero-actions :global(.act-sep) {
    margin: var(--sp-1) 0;
  }
  .link-btns {
    display: flex;
    flex-direction: column;
    gap: var(--sp-1);
  }
  .link-btns :global(button) {
    justify-content: flex-start;
  }

  h2 {
    margin: 0 0 var(--sp-2);
    font-size: var(--fs-body);
    font-weight: 600;
    color: var(--text-2);
  }

  /* 预览段吃掉 detail 的剩余高度，iframe 再填满它。
     flex/height 用 utility class 传进 Card（见模板），这里只管边框和兜底。 */
  .preview {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
  }

  /* ── 预览 Card ── */
  .preview-card :global(.preview-body) {
    padding: 0;
  }
  .frame-wrap {
    position: relative;
    display: flex;
    flex-direction: column;
    border-radius: var(--r-pane);
    overflow: hidden;
    background: var(--pane);
  }
  .frame {
    display: block;
    width: 100%;
    /* iframe 用 flex:1 吃满 frame-wrap —— height:100% 在 flex item 里会被当 auto，
       量到只停在 min-height（真机踩过）。面板太矮时保底 280px。 */
    flex: 1;
    min-height: 280px;
    border: 0;
    background: var(--pane-2);
  }
  .frame-escape {
    position: absolute;
    right: var(--sp-2);
    bottom: var(--sp-2);
  }
  .frame-escape :global(button) {
    background: var(--pane);
    box-shadow: var(--shadow-sm);
  }
  /* 注册放行中的过渡态 —— 撑满预览卡，避免落进「无法内嵌」闪错误文案 */
  .preview-pending {
    display: flex;
    flex: 1;
    min-height: 280px;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: var(--sp-3);
    color: var(--text-3);
    font-size: var(--fs-meta);
  }

</style>
