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
  import { Button } from "$lib/components/ui/button/index.js";
  import * as Dialog from "$lib/components/ui/dialog/index.js";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import MarkdownBody from "$lib/components/MarkdownBody.svelte";
  import MarkdownInput, { type MarkdownInputApi } from "$lib/components/MarkdownInput.svelte";
  import { getBus } from "$lib/events/bus.svelte";
  import { messagesStore, type DisplayMessage } from "./store.svelte";
  import type { UserInboxMessage, UserInboxDetail } from "./model";

  const bus = getBus();

  /**
   * ⭐ 打开面板：先 refresh（用旧水位算 isNew → 本次卡片仍显示 new），
   * 再 markRead（水位推到 now、侧栏数字清 0，但不重算 items.isNew）。
   *
   * ⚠️ 顺序不能反，也不能在 markRead 后再 refresh —— 那正是煊要的「不做同步刷新」：
   * 「每次打开界面才刷状态」在这里是功能不是 bug。
   */
  onMount(() => {
    void (async () => {
      await messagesStore.refresh();
      messagesStore.markRead();
    })();
  });

  /**
   * 「前往」：从 `from`（`t3@legion.local`）取本地部分当 agent id，
   * 抛事件让 App 侧做「选中 agent + 回聊天」。云端公告（非 legion）没有对应 agent。
   */
  function gotoChat(m: UserInboxMessage): void {
    if (!canGoto(m)) return;
    const agentId = m.from.split("@")[0] ?? "";
    bus.emit({ type: "messages/goto-agent", agentId });
  }

  function canGoto(m: UserInboxMessage): boolean {
    return m.channel === "legion" && Boolean(m.from.split("@")[0]);
  }

  /**
   * ⭐ 点开卡片 → 按 id 调 `userMessageDetail` 取全文 → 弹 dialog（煊 2026-12-15 拍板走 B）。
   *
   * 卡片只带 `snippet`（限长）；全文点开再取，不把正文塞进列表 payload。
   * 三态跟 `messagesStore.loadDetail` 对齐：loading / ready（含空正文）/ missing / error。
   * ⚠️ missing（后端 null：信不在收件箱里了）和 error（调用抛错）分开说，别合并。
   */
  let opened = $state<DisplayMessage | null>(null);
  let detail = $state<UserInboxDetail | null>(null);
  let detailPhase = $state<"loading" | "ready" | "missing" | "error">("loading");
  let detailError = $state("");
  /** 防竞态：快速连点两封，晚到的响应不能盖掉新的那一封（关了也要作废）。 */
  let detailSeq = 0;

  async function openDetail(m: DisplayMessage): Promise<void> {
    const seq = ++detailSeq;
    // ⭐ 换信：在飞的回复响应作废 + 回复框清场（旧信的「已发送」不能挂到新信上）
    resetReply();
    opened = m;
    detail = null;
    detailPhase = "loading";
    detailError = "";
    const out = await messagesStore.loadDetail(m.id);
    if (seq !== detailSeq) return; // 已关 / 已点开另一封
    if (out.kind === "ready") {
      detail = out.detail;
      detailPhase = "ready";
    } else if (out.kind === "missing") {
      detailPhase = "missing";
    } else {
      detailError = out.message;
      detailPhase = "error";
    }
  }

  function closeDetail(): void {
    detailSeq++; // 在飞的响应作废
    resetReply();
    opened = null;
    detail = null;
    detailPhase = "loading";
    detailError = "";
  }

  /*
   * ⭐ 回复框（2026-12-26 煊定）—— 全文弹窗底部原来有个「关闭」按钮（跟右上角 × 重复），
   * 现已去掉，换成**待办底部同款的单条 input**（InputGroup 壳 + MarkdownInput inline / send）。
   *
   * 发出去的信：以保留地址 `user@legion.local` 的名义、收件人 = 原信 `from`、
   * `in_reply_to` = 原信 id（归同一串）—— 口径全在后端（`legion_ides::user_mail::reply`），
   * 前端只能给 `messageId` + `body`（传不了别人）。
   */
  let replyApi = $state<MarkdownInputApi | null>(null);
  let replyPhase = $state<"idle" | "sending" | "sent" | "error">("idle");
  let replyError = $state("");
  /** 防竞态：换信 / 关窗 / 重开时，旧的在飞响应不能写回新的一封。 */
  let replySeq = 0;

  function resetReply(): void {
    replySeq++;
    replyPhase = "idle";
    replyError = "";
    replyApi = null;
  }

  async function sendReply(md: string): Promise<void> {
    if (!opened || replyPhase === "sending") return;
    const body = md.trim();
    if (!body) return;
    const target = opened.id;
    const seq = ++replySeq;
    replyPhase = "sending";
    replyError = "";
    const out = await messagesStore.reply(target, body);
    if (seq !== replySeq) return; // 已换信 / 已关窗
    if (out.kind === "sent") {
      // 成功后：清输入框 + 保留焦点（连着录两句是常见动作），再标 sent。
      // （`clear()` 会回触 onchange，此处 phase 还是 sending，所以不会被复位成 idle。）
      replyApi?.clear();
      replyApi?.focus();
      replyPhase = "sent";
    } else {
      replyPhase = "error";
      replyError = out.message;
    }
  }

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

{#snippet card(m: DisplayMessage)}
  <!--
    ⭐ 点整张卡 = 看全文（#1467 后续）。
    ⚠️ #1793 nested-interactive：卡片本身不再挂 role="button" + tabindex —— 每张卡里还有一颗
       「前往 →」Button，套进去就是 nested-interactive（axe 实测 5 张卡全中）。
       整卡可点改成**一颗盖满卡片的 ghost Button**（`.cfoot` 里的「前往」是它的**兄弟**不是子孙）：
       `.card` pointer-events:none 让点击落到 overlay 上；「前往」自己 pointer-events:auto + relative
       才能压在 overlay 上面接住点击。
  -->
  <div class="card" class:fresh={m.isNew}>
    <Button
      variant="ghost"
      class="pointer-events-auto absolute inset-0 h-auto w-auto rounded-[var(--r-sm)] p-0 hover:bg-transparent"
      aria-label={m.subject}
      title={t().messages.viewFull}
      data-testid="message-card-open"
      onclick={(e) => {
        e.currentTarget.focus();
        void openDetail(m);
      }}
    ></Button>
    <div class="chead">
      <span class="dot" style={`background: hsl(${hue(m)} 55% 55%)`}></span>
      <span class="who" title={m.from}>{sender(m)}</span>
      {#if m.isNew}<span class="new" aria-label={t().messages.newBadge}>{t().messages.newBadge}</span>{/if}
      <span class="when">{fmtTime(m.createdAt)}</span>
    </div>
    <div class="subject" title={m.subject}>{m.subject}</div>
    {#if m.snippet}<div class="snippet">{m.snippet}</div>{/if}
    <div class="cfoot">
      <span class="tag" class:wait={m.expectsReply}>
        {m.expectsReply ? t().messages.needsReply : t().messages.fyi}
      </span>
      {#if canGoto(m)}
        <Button
          variant="ghost"
          size="sm"
          class="pointer-events-auto relative"
          title={t().messages.gotoChat}
          onclick={(e) => {
            e.stopPropagation();
            gotoChat(m);
          }}
        >
          {t().messages.gotoChat} →
        </Button>
      {/if}
    </div>
  </div>
{/snippet}

<PlatformPanel title={t().messages.title}>
  {#snippet actions()}
    <Button
      variant="ghost"
      size="icon-xs"
      class="refresh"
      title={t().messages.refresh}
      aria-label={t().messages.refresh}
      disabled={messagesStore.state === "loading"}
      onclick={() => messagesStore.refresh()}
    >
      ↻
    </Button>
  {/snippet}

  <div class="mlist">
    <!-- 跟聊天消息流等宽并居中（ChatPane 的 --content-w；平台面板里走 fallback 860px） -->
    <div class="col">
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
  </div>
</PlatformPanel>

<!--
  ⭐ 全文弹窗（#1467 后续，煊 2026-12-15 拍板走 B）。
  头部直接用列表那一份（opened），正文是点开后才取回来的 detail.bodyText。
  ⚠️ 正文走 `MarkdownBody`（全仓唯一的 md 出口）—— 消息正文本来就是 markdown（带换行 / 列表 / 加粗），
    塞进纯文本会文形支离破碎。
-->
<Dialog.Root open={opened !== null} onOpenChange={(v) => !v && closeDetail()}>
  <Dialog.Content class="max-h-[90vh] overflow-y-auto sm:max-w-2xl" data-testid="message-detail-dialog">
    <Dialog.Header>
      <Dialog.Title class="pr-8">{opened?.subject ?? ""}</Dialog.Title>
      <Dialog.Description>
        {#if opened}
          <span class="dmeta">
            <span class="who">{sender(opened)}</span>
            <span class="when">{fmtTime(opened.createdAt)}</span>
            <span class="tag" class:wait={opened.expectsReply}>
              {opened.expectsReply ? t().messages.needsReply : t().messages.fyi}
            </span>
          </span>
        {/if}
      </Dialog.Description>
    </Dialog.Header>

    <div class="dbody" data-testid="message-detail-body">
      {#if detailPhase === "loading"}
        <div class="hint">{t().messages.detailLoading}</div>
      {:else if detailPhase === "missing"}
        <div class="hint" role="status">{t().messages.detailMissing}</div>
      {:else if detailPhase === "error"}
        <div class="hint err" role="status">{t().messages.detailError(detailError)}</div>
      {:else if detail && detail.bodyText}
        <MarkdownBody source={detail.bodyText} />
      {:else}
        <div class="hint">{t().messages.detailEmptyBody}</div>
      {/if}
    </div>

    <!--
      ⭐ 回复框（2026-12-26 煊定）—— 原来这里是一个「关闭」按钮（跟右上角 × 重复），
      现已去掉，换成待办底部同款的单条 input（InputGroup 壳 + MarkdownInput inline / send）。
      ⚠️ 只在 detailPhase === "ready" 时画：loading / missing / error 阶段没有可回的信，
         也不该留一条空底栏。
      ⚠️ 发件人是 user@legion.local（后端常量），收件人是原信的 from（前端传不了）。
    -->
    {#if detailPhase === "ready"}
      <Dialog.Footer class="flex-col items-stretch gap-2 sm:flex-col sm:justify-start">
        {#if replyPhase === "error"}
          <div class="reply-err" role="alert">{t().messages.replyError(replyError)}</div>
        {/if}
        <InputGroup.Root class="h-auto rounded-xl px-3 py-2 composer-shell has-disabled:opacity-100">
          <MarkdownInput
            placeholder={t().messages.replyPlaceholder}
            mode="plain"
            singleLine
            variant="todo"
            layout="inline"
            submitMode="send"
            focusRing="host"
            onsubmit={(md) => void sendReply(md)}
            onchange={() => {
              // 开始敲下一句 / 改稿重试 → 「已发送」/ 错误提示自然消失
              if (replyPhase === "sent" || replyPhase === "error") {
                replyPhase = "idle";
                replyError = "";
              }
            }}
            onapi={(a) => (replyApi = a)}
          />
        </InputGroup.Root>
        {#if replyPhase === "sent"}
          <div class="reply-ok" role="status">{t().messages.replySent}</div>
        {/if}
      </Dialog.Footer>
    {/if}
  </Dialog.Content>
</Dialog.Root>

<style>
  .refresh {
    /* 圆角由 Button 基元 icon-xs 提供（实测 8px），这里不再设 */
    color: var(--text-2);
    font-size: 15px;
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
    /* token-exempt: 18px 左内边距是 PlatformPanel 对齐硬约束，无精确 token */
    padding: var(--sp-3) 18px var(--sp-5);
  }

  /* 跟聊天消息流等宽并居中：ChatPane 用 --content-w，平台面板没设它 → fallback */
  .col {
    width: var(--content-w, min(92%, 860px));
    margin-inline: auto;
  }

  .hint {
    color: var(--text-2);
    font-size: var(--fs-body);
    /* token-exempt: 18px 空态上下留白，无精确 token */
    padding: 18px 0;
  }
  .hint.err {
    color: var(--danger);
  }

  .cards {
    display: flex;
    flex-direction: column;
    gap: var(--sp-2);
  }

  .card {
    border: 1px solid var(--border-soft);
    border-radius: var(--r-sm);
    /* token-exempt: 10px 内边距无精确 token（sp-2=8 / sp-3=12 都会改外观） */
    padding: 10px var(--sp-3);
    background: var(--sunken, transparent);
    position: relative; /* 盖满卡的 overlay Button 的锚点（#1793 nested-interactive） */
    /* ⚠️ 卡片自己不吃指针事件（#1793 nested-interactive）：点击落到那块 overlay Button；
       「前往」按钮 pointer-events:auto + relative 压在上面；.card:hover 仍生效（hover 的是后代） */
    pointer-events: none;
  }
  /* 新消息卡片左侧竖条（纯展示只读标记，见 platform-module-dev §1.6） */
  .card.fresh {
    border-left: 3px solid var(--attention);
  }

  .chead {
    display: flex;
    align-items: center;
    gap: var(--sp-2);
    /* token-exempt: 6px 无精确 token，保留原值 */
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
  /* ⭐ 新消息红点徽标：标题左边，打开面板时不刷掉、下次打开才消失（见 store 头注释） */
  .new {
    flex: 0 0 auto;
    /* token-exempt: 徽标内边距 1px/6px 与圆角无精确 token，保留原值 */
    padding: 1px 6px;
    border-radius: 999px;
    font-size: var(--fs-meta);
    font-weight: var(--fw-medium);
    color: var(--danger);
    background: color-mix(in srgb, var(--danger) 12%, transparent);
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
    margin-top: var(--sp-1);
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
    margin-top: var(--sp-2);
    /* token-exempt: 1px/7px 徽标内边距无精确 token，保留原值 */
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

  .cfoot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--sp-2);
    margin-top: var(--sp-2);
  }

  /* ⭐ 卡片可点（看全文）—— 鼠标手感 */
  .card {
    cursor: pointer;
  }
  .card:hover {
    border-color: var(--border);
  }
  /* ⚠️ 这里原来有一条 `.card:focus-visible { outline: 2px solid var(--ring) }`（#1793 ⑤ 改的）。
     #1793 nested-interactive 之后卡本身不再可聚焦（focus 落在那颗盖满卡的 Button 上）——
     焦点环改由 Button 自己的 `focus-visible:ring-ring`（2px）画，那条规则已死，删。 */

  /* 全文弹窗：头部那一行元信息 + 正文容器 */
  .dmeta {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--sp-2);
  }
  .dmeta .tag {
    margin-top: 0;
  }
  .dbody {
    /* token-exempt: 60px 最小高度只是为了 loading 不抽动，无精确 token */
    min-height: 60px;
    font-size: var(--fs-body);
    color: var(--text-1);
  }

  /* 回复发送失败 —— 红字，跟详情区的「读失败」同一档字号 */
  .reply-err {
    font-size: var(--fs-label);
    color: var(--danger);
    line-height: 1.4;
    word-break: break-word;
  }
  /* 回复发送成功 —— 输入框下方一行小字（输入框已清空） */
  .reply-ok {
    font-size: var(--fs-label);
    color: var(--text-2);
    line-height: 1.4;
  }
</style>
