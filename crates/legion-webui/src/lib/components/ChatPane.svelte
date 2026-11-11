<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { getSubmitModeStore } from "$lib/editor/submit-mode.svelte";
  import { contentWidth } from "$lib/layout/columns";
  import { isStreaming, type ChatMessage } from "$lib/chat/reducer";
  import { createDraftStore, switchDraft } from "$lib/chat/drafts";
  import type { Agent } from "$lib/workbench/model";
  import ChatView from "./ChatView.svelte";
  import MarkdownInput, { type MarkdownInputApi } from "./MarkdownInput.svelte";
  import Menu, { type MenuItem } from "./Menu.svelte";
  import { fmtDay } from "$lib/records/date";
  import RecordsDialog from "$lib/records/RecordsDialog.svelte";
  import { hotkeyTip } from "$lib/hotkeys/hotkeyTip";
  import { onMount } from "svelte";
  import { probe, probeSwitch, preview, stackLines } from "$lib/dev/focus-probe";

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
    /** ⭐ 加载更老的聊天记录（虚拟列表滚到顶时调）—— 由 `App` 提供 */
    loadOlder,
    /** 还有没有更老的 */
    hasOlder = false,
    messages,
    onSend,
    onStop,
    onContinue,
    panelOpen,
    onTogglePanel,
    turnStartOf,
  }: {
    agent: Agent | null;
    /** ⭐ 加载更老的聊天记录 —— 返回插入了几条（位置补偿由 `ChatView` 自己做） */
    loadOlder?: () => Promise<{ inserted: number } | null>;
    /** 还有没有更老的 */
    hasOlder?: boolean;
    messages: ChatMessage[];
    onSend: (text: string) => void;
    /** 用户按 STOP —— 只是「请求打断」，状态由 `done` 事件改 */
    onStop: () => void;
    /**
     * 点「继续」—— 发一条 **system** 输入驱动新一轮（**不重发上一条**）。
     *
     * ⚠️ 由上层给（`ChatPane` 不知道 chat store 的内部形状），
     *    这样组件层完全不碰 IPC，好在浏览器里单独测。
     */
    onContinue?: () => boolean;
    /** 工作台栏是否展开（决定 `[|]` 按钮的高亮） */
    panelOpen: boolean;
    onTogglePanel: () => void;
    /**
     * 查「这一轮开始于什么时候」—— 一路传给 `<ElapsedTicker>` 算执行中耗时。
     * 由 `App` 提供（`chat.turnStartOf`）。
     */
    turnStartOf?: (turnId: string) => number | undefined;
  } = $props();

  /*
   * ⭐ 回车发送方式（issue 298）—— 用户可在「设置 → 快捷键」改。
   *
   * ⚠️ **只聊天读它** —— 待办那两处不该跟：
   *   · 快速添加是 `singleLine`：单行没有换行可插，Enter 必须是提交，
   *     否则 `newline` 档下用户**根本提交不了**。
   *   · 抽屉笔记刻意用 `cmd-enter`：写笔记时回车该换行（多行语义）。
   *   ⇒ 一个设置不该管到"结构上不成立"的地方。
   */
  const submitMode = getSubmitModeStore();

  /**
   * **记录查询弹窗**开着没。
   *
   * ⚠️ 状态住这里（不是住 `Menu` 里）—— 菜单关掉之后弹窗还得活着。
   * 菜单只是「入口」，它自己不拥有弹窗的生命周期。
   */
  let recordsOpen = $state(false);

  /** 滚动容器（虚拟列表要用） */
  let msgsEl = $state<HTMLElement | null>(null);

  /**
   * ⭐ 「回到最底」按钮的状态与动作 —— **由 `ChatView` 通过 `bindable` 提供**。
   *
   * ⚠️ 按钮在**这里**渲染，不在 `ChatView` 里。
   * 原因：`ChatView` 的内容在 `.msgs`（`overflow: auto`）**内部**，
   * `position: absolute` 会跟着内容一起滚走 —— 实测 DOM 里有、截图里看不见。
   * 判据：**浮层不能挂在会滚的容器里。**
   */
  let atBottom = $state(true);
  let jumpToBottom = $state<() => void>(() => {});




  /** 菜单项。
   *
   * ⚠️ 现在**只有一项** —— 不为了填满而塞空功能。
   * 项目里还没有「清空会话 / 重命名 / 删除 agent」这些能力（`contract.ts` 里都没有），
   * 所以菜单就一项。**菜单项随「能力」增加，不是为凑数。**
   * （硬塞空功能比只有一项更糟：用户点开发现是装饰，一样失去信任。）
   */
  const menuItems = $derived<MenuItem[]>([
    {
      id: "records",
      label: t().records.menuEntry,
      icon: "#i-log",
      onSelect: () => (recordsOpen = true),
    },
  ]);

  /**
   * 正在生成吗 —— **由最后一条消息的状态推**，不调 `agentIsBusy`。
   *
   * ⭐ 为什么不用 `agentIsBusy`：
   *   它是「内核忙不忙」的**另一个事实源**。前端已经有 `AssistantTurn.status`
   *   （事件驱动、跟渲染同一个源），再引一个就会「按钮说在跑，气泡说完了」。
   *   **一个值两个事实源就是错。**
   *
   * ⚠️ 只认**最后一条** assistant：中间那些 `done` 才是常态。
   */
  const streaming = $derived(isStreaming(messages));

  /**
   * ⚠️ 草稿的真相在 `MarkdownInput` 内部（ProseMirror 持有文档状态），
   * 这里只持有一个**命令式句柄**用来清空 —— 不做 `bind:value`。
   * 提交时拿到的已经是 md 字符串，`onSend(text)` 契约不变。
   */
  let inputApi: MarkdownInputApi | null = $state(null);

  /*
   * 🔬 **探针：ChatPane 的挂载 / 销毁**（2026-11-11，dev only）。
   *
   * 这是失焦的**第一嫌疑**：模板里 `{#if !view.agent} … {:else} <ChatPane/>`，
   * 只要 `view.agent` 闪一下 null，整个面板（含 `MarkdownInput`）就被销毁重建。
   * 新 DOM 节点 ⇒ **焦点必丢**，而且 `lastAgentId` 被重置 ⇒ 下一帧会把草稿
   * 当成「首次挂载」再 `take()` 一次（而 `take` 是取出即删）⇒ **输入框被清空**。
   *
   * ⇒ 这条日志只要出现一次，整个病因就钉死了。
   */
  onMount(() => {
    probe("ChatPane MOUNTED", { agentId: agent?.id ?? null });
    return () => {
      probe("ChatPane DESTROYED", {
        agentId: agent?.id ?? null,
        hadInputApi: !!inputApi,
        lastAgentId: lastAgentId ?? null,
      });
    };
  });

  /* ══════════════════════════════════════════════════════════
     ⭐ 每个 agent 各一份草稿（#348，煊 2026-11-10 拍板 B）
     ══════════════════════════════════════════════════════════

     症状：在 A 打字（没发送），切到 B —— 那段字跟着过去了。

     ⚠️ 根因**不是** `MarkdownInput` 的问题 —— 它的 `initialValue` 按设计
     **只在创建时读一次**（`untrack`），约定是「父组件在换目标时重建或清空」。
     而这里 `<MarkdownInput>` 是**常驻实例**，切 agent 只换 prop ⇒ 没人清。

     ✅ 修法：切走时把内容存进 `drafts`，切回时取回来。
        「各存一份」而不是「切走就清空」—— 后者打了一半切走看别人，
        回来字就没了（煊：「必然 B 用户体验至上」）。

     ⚠️ 判定逻辑在 `$lib/chat/drafts.ts` 的 `switchDraft`（纯函数、15 条测试）。
        组件这里只负责「什么时候调」。
     ══════════════════════════════════════════════════════════ */
  const drafts = createDraftStore();

  /**
   * 上一次生效的 agent id。
   *
   * ⚠️ **必须是普通变量，不能是 `$state`** —— 它只用来判断「变了没有」，
   * 做进响应式会把 effect 变成自触发循环。
   */
  let lastAgentId: string | undefined = undefined;

  $effect(() => {
    const id = agent?.id ?? "";
    if (id === lastAgentId) return; // 没变（effect 会因无关依赖重跑）

    // API 还没挂上（首帧）⇒ 先不动 lastAgentId，等 inputApi 就绪再处理
    if (!inputApi) {
      probe("switch effect: wait for api", { id, lastAgentId: lastAgentId ?? null });
      return;
    }

    const prev = lastAgentId;
    lastAgentId = id;

    /*
     * ⚠️ `getMarkdown()` 必须在这里读 —— 此刻 `MarkdownInput` 还是**旧内容**
     *    （它是常驻实例，不会被重建）。
     *    顺序：先 save 旧的、再 take 新的，**不能反**（见 `switchDraft` 注释）。
     */
    const before = prev === undefined ? "" : inputApi.getMarkdown();

    /* 🔬 时间基准：用户眼里「切 agent 了」的那一瞬（本轮复现的时间轴原点） */
    probeSwitch(id);

    const next = switchDraft(drafts, prev, id, before);

    /*
     * 🔬 **这条日志是整个探针最值钱的一行**。
     *
     * 它同时能否掉三个假设：
     *   `from === null`  ⇒ 是**首次挂载**（说明 ChatPane 重挂过），不是真切换
     *   `wiped: true`    ⇒ 本来有内容、切完变空 ⇒ **草稿被吞了**（`take` 取出即删）
     *   `next` 的 len   ⇒ 剩下的内容到底是多少字（对「只留了一半」直接量出来）
     */
    probe("switchDraft", {
      from: prev ?? null,
      to: id,
      before: preview(before),
      next: preview(next),
      /** ⭐ 本来有内容、切完变空 = 草稿丢了 */
      wiped: before.trim() !== "" && next.trim() === "",
      /** `take()` 会删键 —— 切完还剩几条草稿，能看出有没有被误删 */
      draftSizeAfter: drafts.size(),
      stack: stackLines(5),
    });

    /*
     * ⚠️ **内容一样就别替换**（2026-11-11）。
     *
     * `setMarkdown` 走的是 `replaceAll` 整篇换文档 —— 而整篇替换正是
     * 「有焦点样式、没光标」那个病的**制造者**（见 `MarkdownInput` 的
     * `repairCaretIfLost` 注释）。
     *
     * 切到「本来就没草稿的 agent」是常见路径：`next` 是 `""`，如果输入框
     * 本来就是空的，这一次 `replaceAll` **什么也没改变**，却白冒一次风险。
     * ⇒ 内容相同就跳过，不动文档就不会有选区悬空这回事。
     *
     * ⚠️ 判据用 `!==` 而不是 `trim()` 相等：两边都空但差一个尾部 `\n` 时
     * （md 序列化常态），也当作「不同」—— 多替换一次只是回归现状，
     * 而少替换一次可能让内容跟草稿对不上。宁多勿少。
     */
    if (next !== before) {
      inputApi.setMarkdown(next);
    } else {
      probe("switchDraft: skip setMarkdown (same content)", { text: preview(next) });
    }
  });

  function submit(md: string) {
    // ⭐⭐ **发送 = 强制回到底**（issue #130）
    //
    // # 为什么必须在这里做
    //
    // `ChatView` 有一份吸底状态 `pinnedToBottom`：用户一动手（wheel /
    // touchstart / pointerdown）就置 `false`，之后来新消息**不吸底**。
    // 那是对的 —— 用户在看历史，别打断他。
    //
    // ⚠️ 但「**发送消息**」和「**滚上去看历史**」是相反的用户意图：
    //    用户按下发送，意思就是「我要看这条消息」。
    //    原来 `onSend` 没碰 `pinnedToBottom` ⇒ 完整的 bug 链是：
    //
    // ```text
    // ① 用户往上滚看历史        → pinnedToBottom = false
    // ② 用户在输入框发消息      → 只发事件，pinnedToBottom 还是 false
    // ③ 消息 append 到 messages → effect 里 `if (pinnedToBottom) snapToBottom()`
    //                          → false ⇒ 不滚 ⇒ **看不见自己刚发的消息**
    // ④ agent 回复流式追加      → 同上，不跟 ⇒ 回复在下面长，视口不动
    // ```
    //
    // ⇒ 两个现象是同一个根因。这里先 `jumpToBottom()`（它同时做两件事：
    //   重置 `pinnedToBottom = true` + 瞬移到底），再发消息。
    //
    // ⚠️ **顺序不能反**：先回底再发，因为 `onSend` 会同步 append 用户气泡
    //    （`chatStore.send` 里第一件事就是 `appendUser`），
    //    那一刻 `pinnedToBottom` 必须已经是 `true`，effect 才会跟着滚。
    //
    // ⚠️ 用 `jumpToBottom()` 而不是自己写 `snapToBottom`：
    //    它是 `ChatView` 通过 `$bindable` 暴露的**唯一入口**，
    //    内部保证了「重置 pinned + 瞬移」两步都做。
    jumpToBottom();
    onSend(md);
    inputApi?.clear();
    /*
     * ⚠️ 发送后**必须**丢掉这个 agent 的草稿（#348）——
     *    否则切走再切回来，已发出去的内容会「复活」到输入框里，
     *    用户可能顺手又发一遍。
     */
    drafts.drop(agent?.id ?? "");
  }

  /* ══════════════════════════════════════════════════════════
     ⭐ 内容限宽（issue 297）—— 消息区 / 输入框 / 浮层**共用一个值**
  
     判据：三者的右边缘必须对齐，否则视线要从输入框横跨 400px 去找按钮。
     ⚠️ 所以不能各处写一份 `min(92%, 860px)` —— 那有三个事实源，
        而且 `.msgs` 有 padding、`.composer` 也有，各自的 box 基准还不一样。
     ⇒ 用 ResizeObserver 量一次面板宽，算好写成 CSS 变量，三处引用同一份。
     ══════════════════════════════════════════════════════════ */
  let chatEl = $state<HTMLElement | null>(null);
  let contentW = $state(0);
  
  $effect(() => {
    if (!chatEl) return;
    const ro = new ResizeObserver((entries) => {
      const w = entries[0]?.contentRect.width ?? 0;
      contentW = contentWidth(w);
    });
    ro.observe(chatEl);
    return () => ro.disconnect();
});
</script>

<!--
  ⭐ `data-resize-host` —— 输入框拖拽调高度的**上限基准**（它高度的 1/3）。
  标在这一层（整个聊天面板）而不是 `.composer`：
  后者高度由内容决定，拿它算会形成循环（父高取决于子、子高取决于父）。
-->
<main
  class="chat"
  data-testid="chat"
  data-resize-host
  bind:this={chatEl}
  style="--content-w: {contentW}px"
>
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

    <!-- ⭐ 2026-10-28：这个 `…` 之前是**假按钮**（有 aria-label 但没 onclick，
         点了没反应）。现在接上「记录查询」—— 从死按钮变成真入口。 -->
    <Menu items={menuItems}>
      {#snippet trigger(open, toggle)}
        <button
          class="ch-btn"
          class:on={open}
          aria-label={t().chat.more}
          aria-haspopup="menu"
          aria-expanded={open}
          data-testid="chat-more"
          onclick={toggle}
        >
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
      {/snippet}
    </Menu>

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

  <!-- ⚠️ 生成中多留一段底部内边距 —— 给浮着的 STOP 让位（否则它压住最后一行字）。
       判据：**浮层遮挡的问题用「给被遮的东西让位」解，不靠挪浮层**（挪走了就不就近了）。 -->
  <!--
    ⭐⭐⭐ **消息区包一层 wrapper** —— 唯一的用途是给「回到最底」按钮一个
    **跟消息区同尺寸**的定位上下文。

    ⚠️ 踩过的两层坑：
      ① 按钮放 `.msgs`（`overflow: auto`）**里面** ⇒ `position: absolute`
         跟着内容一起滚走，滚到中间就消失（DOM 里有、看不见）。
      ② 修完①之后放 `.chat` 上 ⇒ 定位上下文是**整个聊天面板**（含标题栏 +
         输入框），`bottom: 74px` 得硬凑输入框高度 —— 窗口一变高就漂到
         输入框里去了（煊截图打脸）。

    ⇒ 判据：**浮层要贴谁，就 relative 到谁。** 按钮贴的是「消息区」，
      那就让它 relative 到消息区，别 relative 到聊天面板再拿数字去凑。

    这一层不改变任何布局：wrapper `flex: 1` 顶替原来 `.msgs` 的位置，
    `.msgs` 在里面继续 `flex: 1`。
  -->
  <div class="msgs-wrap">
    <!-- ⚠️ `bind:this` 给虚拟列表用 —— 它要读 `scrollTop` / `clientHeight` 算渲染区间 -->
    <div class="msgs scroll" class:streaming data-testid="msgs" bind:this={msgsEl}>
      <div class="msgs-inner">
      <ChatView
        {messages}
        peerAvatar={agent?.avatar ?? "AI"}
        scrollEl={msgsEl}
        resetKey={agent?.id ?? ""}
        bind:atBottom
        bind:jumpToBottom
        onLoadOlder={loadOlder}
        hasOlder={hasOlder}
        dayLabel={(key) => fmtDay(key, t().records.dateFull)}
        {turnStartOf}
        {onContinue}
      />
      </div>
    </div>

    <!--
      ⭐⭐ 浮层条 —— 所有「浮在消息上的操作」收在这一个 flex 容器里（issue 294）。

      ## 为什么不是各写各的 `position: absolute`

      原来 `.jumpdown` 挂在 `.msgs-wrap`、`.stop-float` 挂在 `.composer`，
      两个元素各自绝对定位到「右下角」—— **没有任何机制让它们知道彼此存在**。
      生成中 + 滚上去时两者同时出现 ⇒ 圆钮整宽压在胶囊右端，盖掉「生成」两字。

      收进同一个 flex 流之后，**重叠从「要算」变成「不可能发生」**。
      以后加第三个浮层（比如「跳到上一条用户消息」）零成本，不用再算坐标。

      ⚠️ `pointer-events: none` 在容器上、`auto` 在子元素上（见 CSS）——
         容器是个盖在消息上的透明盒子，不这样做会挡住下方文字的选中和点击。
    -->
    {#if streaming || !atBottom}
      <div class="float-bar">
        <!-- STOP 在前、回到底部在后 ⇒ flex row 下 STOP 在左、圆钮贴右（issue 294 定的顺序）。
             判据：终止是「重」动作放内侧，导航贴边。 -->
        {#if streaming}
          <!--
            ⭐ `use:hotkeyTip` 真实用例（#304 按需引入的第一个点）。
            形态 = 设计稿 A「文字按钮 + 右侧弱化 hint」。
            ⚠️ 键位**从注册表实时读**，用户改了键这里自动跟着变 —— 不需要任何通知。
          -->
          <button
            class="stop-float"
            onclick={onStop}
            use:hotkeyTip={{ command: "chat.abort", mode: "inline" }}
            title={t().chat.stop}
          >
            <!-- 方块用 CSS 画，不用字符 ■ —— 字符在不同字体下大小差很多 -->
            <span class="stop-sq" aria-hidden="true"></span>
            <span class="stop-text">{t().chat.stop}</span>
          </button>
        {/if}

        <!-- ⭐ 回到最底：**瞬移**，不做动画。 -->
        {#if !atBottom}
          <button
            class="jumpdown"
            onclick={() => jumpToBottom()}
            title={t().chat.jumpToLatest}
            aria-label={t().chat.jumpToLatest}
          >
            <svg viewBox="0 0 16 16" aria-hidden="true">
              <path
                d="M8 3.2 V12.4 M3.8 8.2 L8 12.4 L12.2 8.2"
                fill="none"
                stroke="currentColor"
                stroke-width="1.7"
                stroke-linecap="round"
                stroke-linejoin="round"
              />
            </svg>
          </button>
        {/if}
      </div>
    {/if}
  </div>

  <!--
    ⭐ `data-resize-edge` —— 输入框的拖拽手柄要**贴在它的上边缘**上
    （跟那条 `border-top` 合为一条线，不再多出一条独立的条）。
    判据：一个边界只该有一个视觉表现 —— 两条平行的线会让人以为有俩抓手。
  -->
  <div class="composer">
    <!--
      ⭐ 通用 markdown 输入框（三处共用）—— 见 MarkdownInput.svelte 的头部注释。
      聊天这档：`stack`（工具栏在下）+ `send`（Enter 发送、Shift+Enter 换行）。
    -->
    <!-- 输入框跟消息同宽（issue 297）—— 加剧本不该比内容区宽出一截 -->
    <div class="composer-inner" data-resize-edge>
    <MarkdownInput
      placeholder={t().chat.placeholder}
      mode="rich"
      variant="chat"
      layout="stack"
      submitMode={submitMode.value}
      resizable
      disabled={!agent}
      acceptDrop
      onsubmit={submit}
      onapi={(a) => (inputApi = a)}
    />
    </div>
  </div>

  <!-- ⭐ 记录查询弹窗（状态住这里：菜单关掉它还得活着） -->
  {#if recordsOpen && agent}
    <RecordsDialog
      agentId={agent.id}
      agentName={agent.name}
      onClose={() => (recordsOpen = false)}
    />
  {/if}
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
    /* ⭐ 回底按钮的定位上下文（它挂在面板上，不在滚动容器里） */
    position: relative;

    /* STOP 浮条的**唯一高度来源** —— `.stop-float` 的 height 和
       `.msgs.streaming` 的让位内边距都从这里读，不许各写一个。
       28 = --fs-meta(11) × 1.6 行高 ≈ 17.6 + --sp-1×2 上下内边距 8 + 边框 2。 */
    --stop-float-h: 28px;

    /* 回到底圆钮的尺寸（`width` / `height` 两处都读它）。 */
    --jumpdown-size: 34px;

    /* ⭐ 浮层条的高度 = 里面**最高**那个（两件不要各写一个数）。
       `.msgs.streaming` 的让位内边距从这里派生 —— 否则浮条变高时又压住字，
       而且看起来只是「有时候会盖住」，最难查。 */
    --float-bar-h: max(var(--jumpdown-size), var(--stop-float-h));
    /* 浮条距消息区底边的距离 */
    --float-bar-offset: var(--sp-3);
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

  /* 按钮「开着」时的强调态（`[|]` 展开 / `…` 菜单弹出都用它） */
  .ch-btn.on,
  .ch-btn.panel.on {
    color: var(--accent);
    background: var(--accent-soft);
  }

  /* 消息区 wrapper —— 只提供定位上下文，不改布局 */
  .msgs-wrap {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    /* ⭐ 按钮 relative 到这一层 = 相对**消息区**，不是整个聊天面板 */
    position: relative;
  }

  .msgs {
    flex: 1;
    min-height: 0;
    /* ⚠️ padding 移到 `.msgs-inner` —— 让 `.msgs` 成为纯滚动容器，
       这样 `--content-w` 的基准和面板宽度一致（不再被 padding 干扰） */
    padding: var(--sp-msgs) 0;
    display: flex;
    flex-direction: column;
    /* ⚠️ 不要 `gap` —— 间距写在每条 `.row` 上，一处调就够了 */
    /*
     * ⭐⭐ **必须显式关掉滚动锚定**（2026-11-08，砍掉虚拟列表时定的）
     *
     * Chromium 默认开着 scroll anchoring（`overflow-anchor: auto`）：
     * 上方插入内容时它会**自动**调 `scrollTop` 保持视觉位置。
     *
     * 而「加载更老」我们自己也在补（`scrollTop += 新增高度`）——
     * 两个都生效 = **双重补偿** ⇒ 视口往下多跳一整段。
     *
     * ⚠️ 更麻烦的是它**只在 Chromium 有、WebKit 没有**（`overflow-anchor` 是 Blink 的特性）
     *    ⇒ 不关掉的话，快通道和真机行为**不一样**，测了也不算数。
     *
     * ⇒ 关掉，让我们自己的补偿成为唯一事实源，两个引擎行为一致。
     */
    overflow-anchor: none;

    /*
     * ⭐ 惯性冲到边界时**别把整页一起弹**（煊 2026-11-08 指出「冲出去就白屏」）
     *
     * macOS 的弹性回弹：滚到顶还继续往下拖/甩，容器会越过边界回弹，
     * 露出容器背后的空白 —— 看起来就是「白屏」。
     *
     * `contain` = 到此为止，不把滚动链传给外层。
     * ⚠️ 这不是「禁止滚到底」——容器内部照常能滚到头，只是不再往外弹。
     */
    overscroll-behavior: contain;
  }

  /**
   * ⭐ 内容限宽（issue 297）—— `min(92%, 860px)` 居中。
   *
   * 窄屏 92% 跟着走（几乎不留白），宽屏封顶 860（约 66 字/行 @13px）。
   * **一个公式兜住两头**，不需要 media query。
   *
   * ⚠️ 它在 `.msgs`（滚动容器）**内部** ——
   *    滚动条仍贴面板右边，不跟着内容一起缩进来。
   */
  .msgs-inner {
    width: var(--content-w, min(92%, 860px));
    margin: 0 auto;
  }

  /* ── 浮层条：所有「浮在消息上的操作」的**唯一布局者**（issue 294）──

     ## 为什么要有这一层

     原来两个浮层各自 `position: absolute` 到同一个角：
     `.jumpdown` 挂 `.msgs-wrap`、`.stop-float` 挂 `.composer`。
     它们之间**没有任何机制知道彼此存在** ⇒ 同时出现就重叠。

     收进同一个 flex 流后，**重叠从「要算」变成「不可能发生」**。

     ⚠️ **定位这一件事只在这里做一次**。子元素不许再写 `position: absolute`
        —— 那就是原来出 bug 的形态。加第三个浮层也不用再算坐标。

     ⚠️ 定位上下文是 `.msgs-wrap`（跟消息区同尺寸）。
        不要写死 `bottom: 74px` 去凑输入框高度 —— 窗口一变高就漂了。 */
  .float-bar {
    position: absolute;
    /*
     * ⭐ 贴**内容宽**右边（issue 297 / 294）。
     * `(100% - 内容宽) / 2` = 内容区左侧留白 ⇒ 右边对齐内容右边缘。
     * ⚠️ 跟输入框用**同一个** `--content-w`，
     *    否则按钮会跟它右边缘错开（视线要横跨找）。
     */
    right: calc((100% - var(--content-w, 860px)) / 2 + var(--sp-3));
    bottom: var(--float-bar-offset);
    z-index: 20;

    display: flex;
    align-items: center;
    gap: var(--sp-2);

    /* ⚠️ 容器是个盖在消息上的透明盒子 —— 不写 `none`
       会把下方文字挡住（无法选中、无法点击）。
       子元素各自写 `auto`（见下）。 */
    pointer-events: none;
  }
  .float-bar > * {
    pointer-events: auto;
  }

  /* ── 回到最底（`.float-bar` 里的 flex item；尺寸见 `--jumpdown-size`）── */
  .jumpdown {
    /* ⚠️ 不写 `position` / `right` / `bottom` —— 布局由 `.float-bar` 管。
       再写 absolute 就等于恢复「各自算同一个角」那个 bug 的形状。 */
    width: var(--jumpdown-size);
    height: var(--jumpdown-size);
    border-radius: 50%;
    border: 1px solid var(--border);
    background: var(--pane-2);
    color: var(--text-2);
    box-shadow: var(--shadow-pop);
    cursor: pointer;
    display: grid;
    place-items: center;
  }
  .jumpdown:hover {
    background: var(--hover);
    color: var(--text-1);
  }
  .jumpdown svg {
    width: 15px;
    height: 15px;
  }

  /* ⚠️ 生成中给浮层条让位 —— 否则它压住最后一行字。
     判据：**浮层遮挡的问题用「给被遮的东西让位」解，不靠挪浮层**（挪走了就不就近了）。

     ⭐ 让位高度**从浮条高度派生**，不写死：
        写死等于同一个值有两个事实源 —— 哪天浮条变高（换字号 / 加图标 / 多一个按钮），
        这里不会跟着变，又压住字了，而且**看起来只是「有时候会盖住」**，最难查。

     ⚠️ 从 `--stop-float-h` 改成 `--float-bar-h`（issue 294）：
        现在浮条里最高的可能是回到底圆钮（34px），不是 STOP（28px）。 */
  .msgs.streaming {
    padding-bottom: calc(
      var(--sp-msgs) + var(--float-bar-h) + var(--float-bar-offset) + var(--sp-2)
    );
  }

  .empty {
    color: var(--text-4);
    font-size: var(--fs-body);
    font-style: italic;
  }

  .composer {
    /* ⚠️ 必须 relative —— STOP 浮条绝对定位到这个容器（见 .stop-float）。
       拖拽手柄的定位基准已挪到 `.composer-inner`（圆角框自己）。 */
    position: relative;
    flex: 0 0 auto;

    /*
     * ⭐ 圆角框改造（issue 297）—— 墙拆了。
     *
     * 原来这里是**一体式页脚条**：`border-top` 一条横线贯穿整个面板，
     * 输入框跟面板糊在一起，看不出"这是个可以打字的地方"。
     *
     * 现在：`.composer` 只负责上下留白，**框在 `.composer-inner` 里**
     *       ⇒ 输入框成为一个悬在面板下方的圆角盒子。
     *
     * ⚠️ 横向 padding 归 0：`--content-w` 是相对 `.composer` 算的，
     *    留 12px 横向 padding 会把可用的居中空间压窄，跟消息区错开。
     */
    padding: var(--sp-3) 0 var(--sp-4);
  }

  /**
   * ⭐ 输入框本体（issue 297）—— 圆角框 + 跟消息区**同宽**。
   *
   * 两件事合在一处：
   *   · **圆角框**：`--sunken` 底 + `--border` 描边 + `--r-bubble` 圆角
   *     ⇒ 从"面板的一部分"变成"一个可以打字的地方"
   *   · **同宽**：用同一个 `--content-w` ⇒ 跟消息区左右边缘严格重合
   *
   * ⚠️ token 名是 grep 确认过的（`--r-3` / `--accent-dim` 这些**不存在**，
   *    设计稿是独立 HTML 自己定义的变量，跟 `app.css` 不是一套 —— 踩过）。
   */
  .composer-inner {
    /* 拖拽手柄要绝对定位到这个盒子的顶边（跟它的 border 合成一条线） */
    position: relative;

    width: var(--content-w, min(92%, 860px));
    margin: 0 auto;

    background: var(--sunken);
    border: 1px solid var(--border);
    border-radius: var(--r-bubble);
    padding: 10px 12px 8px;
    transition: border-color 120ms;
  }

  /* 聚焦时描边亮起来 —— 让人知道"现在在往里打字" */
  .composer-inner:focus-within {
    border-color: var(--accent-line);
  }

  /* ── STOP 浮条（C′）────────────────────────────────────────────
     位置：贴在输入框**上沿**，靠右对齐（跟发送键同侧，视线不用横跳）。
     ⚠️ `bottom: 100%` = 贴到 `.composer` 的上边界之上 ——
        所以它浮在**聊天区**里，而不是压在输入框内部。
        `+ 8px` 是跟那条 border-top 留的呼吸。 */
  .stop-float {
    /* ⚠️ 不写 `position` / `right` / `bottom` —— 布局由 `.float-bar` 管。
       原来它自己 `absolute` 到 `.composer` 的上边界，而 `.jumpdown` 绝对定位到
       `.msgs-wrap` 的下边界，两个角其实是同一条线 ⇒ 同时出现就重叠（issue 294）。 */

    /* 高度走单一来源（见 `.chat` 的 --stop-float-h）——
       `.msgs.streaming` 的让位内边距靠它算，改这里两处一起变 */
    height: var(--stop-float-h);
    box-sizing: border-box;

    display: inline-flex;
    align-items: center;
    /* ⚠️ 间距一律走 `var(--sp-N)` —— 设计稿写的 7px / 5px 是独立 HTML 的自定值，
       落地时归到最近的阶梯（8 / 4），别把新字面量带进代码
       （`check:tokens` 会拦住增长，而且这个债会一直涨）。 */
    gap: var(--sp-2);
    padding: var(--sp-1) var(--sp-3);
    border-radius: 99px;

    /* 用 --pane-2（面板内浮起）而不是透明：它浮在消息上，要有底挡住字 */
    background: var(--pane-2);
    border: 1px solid var(--accent-line);
    color: var(--accent);
    box-shadow: var(--shadow-pop);

    font: inherit;
    font-size: var(--fs-meta);
    white-space: nowrap;
    cursor: pointer;
  }

  .stop-float:hover {
    background: var(--accent-soft);
  }

  .stop-sq {
    width: 7px;
    height: 7px;
    border-radius: 2px;
    background: currentColor;
    flex: none;
  }

  /* 输入框的样式（高度 / 圆按钮）搬进了 `MarkdownInput.svelte` ——
     三处共用一份，不再靠注释同步。这里只剩外壳的 padding 与分隔线。 */
</style>
