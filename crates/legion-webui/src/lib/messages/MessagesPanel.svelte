<script lang="ts">
  /**
   * ⭐ 「你的消息」—— #1467 用户通知中心面板。
   *
   * 轻量卡片列表：一条信一张卡，来源 + 主题（一行截断）+ 摘要 + 等我回标记。
   * ⚠️ 不做邮箱形态：没有文件夹 / 搜索 / 附件 / 已读未读（issue 明确排除）。
   * ⚠️ 自动推送尚无通道（见 change-wire.ts 的 messages handler 注释）——
   *    标题栏放一个手动刷新按钮兜底。
   */
  import { onMount } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import PlatformPanel from "$lib/components/PlatformPanel.svelte";
  import { messagesStore } from "./store.svelte";
  import type { UserInboxMessage } from "./model";

  onMount(() => {
    messagesStore.ensureLoaded();
  });

  /** RFC3339 UTC → 本地短日期时间。坏串不抛，原样显示（事实优先）。 */
  function fmtTime(raw: string): string {
    const d = new Date(raw);
    if (Number.isNaN(d.getTime())) return raw;
    return d.toLocaleString(undefined, {
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    });
  }

  /** 发件人显示名：自称优先（只给人看），否则取地址本地部分。 */
  function sender(m: UserInboxMessage): string {
    if (m.fromName && m.fromName.trim()) return m.fromName;
    return m.from.split("@")[0] ?? m.from;
  }

  /** 发件人头字母色点 —— 稳定 hash，同一个来源每次同色。 */
  function hue(m: UserInboxMessage): number {
    let h = 0;
    for (const c of sender(m)) h = (h * 31 + c.charCodeAt(0)) % 360;
    return h;
  }
</script>

{#snippet card(m: UserInboxMessage)}
  <article class="card">
    <div class="chead">
      <span class="dot" style={`background: hsl(${hue(m)} 55% 55%)`}></span>
      <span class="who" title={m.from}>{sender(m)}</span>
      <span class="when">{fmtTime(m.createdAt)}</span>
    </div>
    <div class="subject" title={m.subject}>{m.subject}</div>
    {#if m.snippet}<div class="snippet">{m.snippet}</div>{/if}
    <span class="tag" class:wait={m.expectsReply}>
      {m.expectsReply ? t().messages.needsReply : t().messages.fyi}
    </span>
  </article>
{/snippet}

<PlatformPanel title={t().messages.title}>
  {#snippet actions()}
    <button
      class="refresh"
      type="button"
      title={t().messages.refresh}
      aria-label={t().messages.refresh}
      disabled={messagesStore.state === "loading"}
      onclick={() => messagesStore.refresh()}
    >
      ↻
    </button>
  {/snippet}

  <div class="mlist">
    {#if messagesStore.state === "loading" || messagesStore.state === "idle"}
      <div class="hint">{t().messages.loading}</div>
    {:else if messagesStore.state === "error"}
      <div class="hint err" role="status">{t().messages.loadError(messagesStore.error ?? "")}</div>
      {#if messagesStore.items.length}
        <div class="cards">
          {#each messagesStore.items as m (m.id)}{@render card(m)}{/each}
        </div>
      {/if}
    {:else if messagesStore.items.length === 0}
      <div class="hint">{t().messages.empty}</div>
    {:else}
      <div class="cards">
        {#each messagesStore.items as m (m.id)}{@render card(m)}{/each}
      </div>
    {/if}
  </div>
</PlatformPanel>

<style>
  .refresh {
    border: 1px solid var(--border-soft);
    background: transparent;
    color: var(--text-2);
    border-radius: 6px;
    width: 26px;
    height: 26px;
    font-size: 15px;
    line-height: 1;
    cursor: pointer;
  }
  .refresh:hover:not(:disabled) {
    color: var(--accent);
    border-color: var(--accent-line, var(--border));
  }
  .refresh:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .mlist {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    /* 左内边距 18px —— PlatformPanel 硬约束（跟标题对齐） */
    padding: 12px 18px 24px;
  }

  .hint {
    color: var(--text-2);
    font-size: var(--fs-body);
    padding: 18px 0;
  }
  .hint.err {
    color: var(--danger);
  }

  .cards {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }

  .card {
    border: 1px solid var(--border-soft);
    border-radius: 8px;
    padding: 10px 12px;
    background: var(--sunken, transparent);
  }

  .chead {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-bottom: 6px;
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    flex: 0 0 auto;
  }
  .who {
    font-size: var(--fs-body);
    font-weight: var(--fw-medium);
    color: var(--text-1);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .when {
    margin-left: auto;
    font-size: var(--fs-meta);
    color: var(--text-2);
    flex: 0 0 auto;
  }

  .subject {
    font-size: var(--fs-body);
    color: var(--text-1);
    line-height: 1.4;
    /* 一行截断，hover 靠 title 看全文（issue：不做展开形态） */
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .snippet {
    margin-top: 4px;
    font-size: var(--fs-meta);
    color: var(--text-2);
    line-height: 1.4;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  .tag {
    display: inline-block;
    margin-top: 8px;
    padding: 1px 7px;
    border-radius: 999px;
    font-size: var(--fs-meta);
    color: var(--text-2);
    background: var(--border-soft);
  }
  .tag.wait {
    /* ⚠️ 不用 --accent：本亮色主题里它是近白（给深色底上的字用），
       配浅底就成了白底白字（实测 color=rgb(238,240,244) 看不见）。
       --attention 是紫色、深度够，在浅灰底上醒目且不刺眼。 */
    color: var(--attention);
    background: var(--border-soft);
    font-weight: var(--fw-medium);
  }
</style>
