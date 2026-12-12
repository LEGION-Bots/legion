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
   * - `description` / `title` 原样显示（svelte 默认转义，不注入）
   *
   * ## Install 复用
   *
   * 「安装」按钮调 `mcpStore.openInstall(entry)` —— 和以前点卡片是同一个
   * `installTarget` → `InstallDialog` 链路，没有第二份安装表单。
   */
  import { mcpStore } from "../store.svelte";
  import { t } from "$lib/i18n/index.svelte";
  import type { HubEntry } from "../hub/types";
  import { Button } from "$lib/components/ui/button/index.js";
  import { Badge } from "$lib/components/ui/badge/index.js";
  import ArrowLeftIcon from "@lucide/svelte/icons/arrow-left";
  import ExternalLinkIcon from "@lucide/svelte/icons/external-link";
  import CodeXmlIcon from "@lucide/svelte/icons/code-xml";
  import GlobeIcon from "@lucide/svelte/icons/globe";
  import LockIcon from "@lucide/svelte/icons/lock";

  /** 进入时锁定这一条 —— 返回}/搜索时组件会重建，不存在「半路换了 entry」 */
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
  function hideBrokenIcon(ev: Event & { currentTarget: Element }) {
    (ev.currentTarget as HTMLElement).style.display = "none";
  }

  /**
   * 这个外链能不能 iframe 内嵌 —— 只按 host 判，不猜。
   *
   * github.com 实测返回 `X-Frame-Options: deny` + `frame-ancestors 'none'`，
   * 嵌进去只会是空白页；直接给降级卡（原型真机验过）。其它 host 让 iframe
   * 自己尝试（多数站点能嵌），同时**始终**给「新窗口打开」逃生口 ——
   * 万一对方也 deny，用户有路可走。
   *
   * ⚠️ 这是「已知会 deny 的先挡」，不是「判得出所有能嵌的」。iframe
   * 没有 JS 可读的信号，猜不出全部 —— 登记成已知未结，不吹成通用检测。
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
      <Badge variant="outline">{entry.source}</Badge>
    </div>

    <!-- Hero：图标 + 名字 + id + 描述 + 安装 -->
    <header class="hero">
      <span class="hero-ico" style="background:hsl({iconHue(entry)} 32% 38%)">
        <span class="hero-ini">{initial(entry)}</span>
        {#if entry.icon}
          <img
            class="hero-logo"
            src={entry.icon}
            alt=""
            referrerpolicy="no-referrer"
            onerror={hideBrokenIcon}
          />
        {/if}
      </span>
      <div class="hero-body">
        <h1>{entry.title ?? entry.name}</h1>
        {#if (entry.title ?? entry.name) !== entry.name}
          <p class="id">{entry.name}</p>
        {/if}
        <p class="desc">{entry.description || "—"}</p>
        <div class="hero-actions">
          <Button onclick={() => mcpStore.openInstall(entry)}>{t().mcp.add}</Button>
          {#if needsCredential(entry)}
            <span class="cred">
              <LockIcon data-icon="inline-start" />
              {t().mcp.needsCredential}
            </span>
          {/if}
        </div>
      </div>
    </header>

    <!-- 预览区：主页 iframe / GitHub 降级卡 / 没有链接 -->
    <section class="preview">
      <h2>{t().mcp.detailPreview}</h2>
      {#if entry.homeUrl && !isGithub(entry.homeUrl)}
        <!-- 主页不是 GitHub ⇒ 让 iframe 自己尝试，同时始终给新窗口逃生口 -->
        <div class="frame-wrap">
          <iframe
            class="frame"
            src={entry.homeUrl}
            title={t().mcp.detailPreview}
            referrerpolicy="no-referrer"
            loading="lazy"
          ></iframe>
          <div class="frame-escape">
            <Button variant="outline" size="sm" onclick={() => window.open(entry.homeUrl!, "_blank", "noopener,noreferrer")}>
              <ExternalLinkIcon data-icon="inline-start" />
              {t().mcp.detailOpenExternal}
            </Button>
          </div>
        </div>
      {:else if entry.homeUrl || entry.repositoryUrl}
        <!-- GitHub（已知 deny）或只有源码链接 ⇒ 降级卡，不嵌空白 -->
        {@const link = (entry.homeUrl ?? entry.repositoryUrl)!}
        <div class="fallback">
          <CodeXmlIcon class="fb-ico" />
          <p>{t().mcp.detailNotEmbeddable(hostOf(link))}</p>
          <Button variant="outline" size="sm" onclick={() => window.open(link, "_blank", "noopener,noreferrer")}>
            <ExternalLinkIcon data-icon="inline-start" />
            {t().mcp.detailOpenExternal}
          </Button>
        </div>
      {:else}
        <p class="no-links">{t().mcp.detailNoLinks}</p>
      {/if}
    </section>

    <!-- 信息栏：两个外链 -->
    {#if entry.homeUrl || entry.repositoryUrl}
      <section class="links">
        {#if entry.homeUrl}
          <Button variant="ghost" size="sm" onclick={() => window.open(entry.homeUrl!, "_blank", "noopener,noreferrer")}>
            <GlobeIcon data-icon="inline-start" />
            {t().mcp.detailHome}
            <ExternalLinkIcon data-icon="inline-end" />
          </Button>
        {/if}
        {#if entry.repositoryUrl}
          <Button variant="ghost" size="sm" onclick={() => window.open(entry.repositoryUrl!, "_blank", "noopener,noreferrer")}>
            <CodeXmlIcon data-icon="inline-start" />
            {t().mcp.detailSource}
            <ExternalLinkIcon data-icon="inline-end" />
          </Button>
        {/if}
      </section>
    {/if}
  </div>
{/if}

<style>
  /* 产品页自己滚（外层 cbody 已经是 overflow:auto，这里只管内部节奏） */
  .detail {
    display: flex;
    flex-direction: column;
    gap: var(--sp-4);
    padding-bottom: var(--sp-6);
  }

  .topbar {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
  }
  .topbar .spacer { flex: 1; }

  .hero {
    display: flex;
    align-items: flex-start;
    gap: var(--sp-4);
  }
  .hero-ico {
    position: relative;
    flex: 0 0 auto;
    width: 72px;
    height: 72px;
    border-radius: var(--r-md);
    display: flex;
    align-items: center;
    justify-content: center;
    overflow: hidden;
  }
  .hero-ini {
    color: #fff;
    font-size: 30px;
    font-weight: 600;
  }
  .hero-logo {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .hero-body { flex: 1; min-width: 0; }
  .hero h1 {
    margin: 0;
    font-size: 22px;
    line-height: 1.25;
    font-weight: 650;
    color: var(--text-1);
  }
  .id {
    margin: 2px 0 0;
    font-size: var(--fs-meta);
    color: var(--text-4);
  }
  .desc {
    margin: var(--sp-2) 0 0;
    font-size: var(--fs-body);
    line-height: 1.55;
    color: var(--text-2);
    max-width: 62ch;
  }
  .hero-actions {
    display: flex;
    align-items: center;
    gap: var(--sp-3);
    margin-top: var(--sp-3);
  }
  .cred {
    display: inline-flex;
    align-items: center;
    gap: var(--sp-1);
    font-size: var(--fs-meta);
    color: var(--text-3);
  }

  h2 {
    margin: 0 0 var(--sp-2);
    font-size: var(--fs-body);
    font-weight: 600;
    color: var(--text-2);
  }

  .frame-wrap {
    position: relative;
    border: 1px solid var(--border-soft);
    border-radius: var(--r-md);
    overflow: hidden;
    background: var(--pane);
  }
  .frame {
    display: block;
    width: 100%;
    height: 340px;
    border: 0;
    background: #fff;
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

  .fallback {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: var(--sp-2);
    padding: var(--sp-6);
    border: 1px dashed var(--border-strong);
    border-radius: var(--r-md);
    text-align: center;
  }
  .fallback .fb-ico { width: 28px; height: 28px; color: var(--text-3); }
  .fallback p {
    margin: 0;
    font-size: var(--fs-body);
    color: var(--text-2);
  }
  .no-links {
    margin: 0;
    padding: var(--sp-4);
    font-size: var(--fs-body);
    color: var(--text-3);
  }

  .links {
    display: flex;
    gap: var(--sp-2);
    flex-wrap: wrap;
  }
</style>
