<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import type { ChatMessage } from "$lib/chat/reducer";
  import type { Agent } from "$lib/workbench/model";
  import ChatView from "./ChatView.svelte";
  import MarkdownInput, { type MarkdownInputApi } from "./MarkdownInput.svelte";

  /**
   * 聊天栏 —— ⭐ 2026-10-16 起它是**右侧那张融合 card 的左半**。
   *
   * 头部：`[ 阿呆 ⋯ [|] ]`
   *   - 右边那个 `[|]` 是**经典侧边栏图标**（PanelLeft），用来**展开 / 收起工作台栏**
   *   - 它开着时高亮（`on`）—— 一眼看出右边那半还在不在
   *
   * ⚠️ 原来是「挂一个工作台」入口（`wb-entry`）—— 那个没了：
   * 工作台入口现在在**会话内**（右边的工作台栏 / blank 欢迎页）。
   */
  let {
    agent,
    messages,
    onSend,
    panelOpen,
    onTogglePanel,
  }: {
    agent: Agent | null;
    messages: ChatMessage[];
    onSend: (text: string) => void;
    /** 工作台栏是否展开（决定 `[|]` 按钮的高亮） */
    panelOpen: boolean;
    onTogglePanel: () => void;
  } = $props();

  /**
   * ⚠️ 草稿的真相在 `MarkdownInput` 内部（ProseMirror 持有文档状态），
   * 这里只持有一个**命令式句柄**用来清空 —— 不做 `bind:value`。
   * 提交时拿到的已经是 md 字符串，`onSend(text)` 契约不变。
   */
  let inputApi: MarkdownInputApi | null = $state(null);

  function submit(md: string) {
    onSend(md);
    inputApi?.clear();
  }
</script>

<!--
  ⭐ `data-resize-host` —— 输入框拖拽调高度的**上限基准**（它高度的 1/3）。
  标在这一层（整个聊天面板）而不是 `.composer`：
  后者高度由内容决定，拿它算会形成循环（父高取决于子、子高取决于父）。
-->
<main class="chat" data-testid="chat" data-resize-host>
  <div class="chat-head">
    {#if agent}
      <span class="av-sm">{agent.avatar}</span>
      <span class="chat-title">{agent.name}</span>
      <!-- ⚠️ **三态**，不是二态（2026-10-24）：
           真扫 profile 拿到的 `online` 是 `undefined` —— **我们不知道它在线否**。
           这时**什么都不显示**，而不是显示"离线"。
           （编一个"离线"跟编一个"在线"一样是假的，而且更容易误导：
             用户会以为 agent 真的掉线了。） -->
      {#if agent.online !== undefined}
        <span class="chat-sub">{agent.online ? t().agent.online : t().agent.offline}</span>
      {/if}
    {:else}
      <span class="chat-title muted">{t().chat.noSelection}</span>
    {/if}

    <span class="head-spacer"></span>

    <button class="ch-btn" aria-label={t().chat.more}>
      <svg
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        stroke-linejoin="round"
      >
        <circle cx="5" cy="12" r="1" /><circle cx="12" cy="12" r="1" /><circle
          cx="19"
          cy="12"
          r="1"
        />
      </svg>
    </button>

    <!-- ⭐ [|] 工作台栏开合（经典侧边栏图标） -->
    <button
      class="ch-btn panel"
      class:on={panelOpen}
      data-testid="panel-toggle"
      title={panelOpen ? t().chat.collapseWorkbench : t().chat.expandWorkbench}
      onclick={onTogglePanel}
    >
      <svg
        viewBox="0 0 24 24"
        fill="none"
        stroke="currentColor"
        stroke-width="2"
        stroke-linecap="round"
        stroke-linejoin="round"
      >
        <rect width="18" height="18" x="3" y="3" rx="2" /><path d="M9 3v18" />
      </svg>
    </button>
  </div>

  <div class="msgs scroll" data-testid="msgs">
    {#if messages.length === 0}
      <p class="empty">{t().chat.empty}</p>
    {:else}
      <ChatView {messages} peerAvatar={agent?.avatar ?? "AI"} />
    {/if}
  </div>

  <!--
    ⭐ `data-resize-edge` —— 输入框的拖拽手柄要**贴在它的上边缘**上
    （跟那条 `border-top` 合为一条线，不再多出一条独立的条）。
    判据：一个边界只该有一个视觉表现 —— 两条平行的线会让人以为有俩抓手。
  -->
  <div class="composer" data-resize-edge>
    <!--
      ⭐ 通用 markdown 输入框（三处共用）—— 见 MarkdownInput.svelte 的头部注释。
      聊天这档：`stack`（工具栏在下）+ `send`（Enter 发送、Shift+Enter 换行）。
    -->
    <MarkdownInput
      placeholder={t().chat.placeholder}
      mode="rich"
      variant="chat"
      layout="stack"
      submitMode="send"
      resizable
      disabled={!agent}
      onsubmit={submit}
      onapi={(a) => (inputApi = a)}
    />
  </div>
</main>

<style>
  /* ⚠️ 它是 stage（融合 card）的左半 —— 所以**不要**自己的背景/边框，
     只负责占满剩余宽度（右边的工作台栏是固定宽）。 */
  .chat {
    flex: 1 1 0;
    min-width: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .chat-head {
    height: var(--h-chathead);
    flex: 0 0 var(--h-chathead);
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 0 8px 0 12px;
    border-bottom: 1px solid var(--border-soft);
  }

  .av-sm {
    width: var(--sz-avatar-sm);
    height: var(--sz-avatar-sm);
    flex: 0 0 var(--sz-avatar-sm);
    border-radius: 8px;
    background: var(--accent-hi);
    color: var(--accent);
    display: grid;
    place-items: center;
    font-size: var(--fs-name);
  }

  .chat-title {
    font-size: var(--fs-name);
    color: var(--text-1);
    font-weight: var(--fw-medium);
  }

  .chat-title.muted {
    color: var(--text-4);
    font-weight: var(--fw-normal);
  }

  .chat-sub {
    font-size: var(--fs-meta);
    color: var(--text-5);
  }

  .head-spacer {
    flex: 1;
  }

  .ch-btn {
    width: 28px;
    height: 28px;
    border: 0;
    background: transparent;
    cursor: pointer;
    border-radius: var(--r-sm);
    color: var(--text-3);
    display: grid;
    place-items: center;
    transition:
      background 0.13s,
      color 0.13s;
  }

  .ch-btn :global(svg) {
    width: 16px;
    height: 16px;
  }

  .ch-btn:hover {
    background: var(--hover);
    color: var(--text-1);
  }

  /* [|] 开着时 = 强调态 */
  .ch-btn.panel.on {
    color: var(--accent);
    background: var(--accent-soft);
  }

  .msgs {
    flex: 1;
    min-height: 0;
    padding: var(--sp-msgs);
    display: flex;
    flex-direction: column;
    gap: var(--gap-msgs);
  }

  .empty {
    color: var(--text-4);
    font-size: var(--fs-body);
    font-style: italic;
  }

  .composer {
    /* ⚠️ 必须 relative —— 输入框的拖拽手柄要绝对定位到这个容器的顶边上
       （跟 border-top 合为一条线）。去掉这行拖拽手柄会跑飞。 */
    position: relative;
    flex: 0 0 auto;
    padding: 10px 12px 12px;
    border-top: 1px solid var(--border-soft);
  }

  /* 输入框的样式（高度 / 圆按钮）搬进了 `MarkdownInput.svelte` ——
     三处共用一份，不再靠注释同步。这里只剩外壳的 padding 与分隔线。 */
</style>
