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
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import AgentAvatar from "./AgentAvatar.svelte";
  import { getAvatarPrefs } from "$lib/appearance/avatar-prefs.svelte";
  import { buttonVariants } from "$lib/components/ui/button/index.js";
  import { cn } from "$lib/utils.js";
  import { Plus, ArrowUp, ArrowDown, MoreHorizontal } from "@lucide/svelte";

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
   * ⭐ **背景水印**（煊 2026-11-12）。
   *
   * 三个开关都在**外观页**里（`avatar-prefs`），默认：显 / 动画开 / **不跟随**。
   * 我把「跟随」默认关掉的理由：520px 跟着鼠标转会带跑整个区域的视线。
   * 但那是口味问题 ⇒ 交给用户自己定。
   */
  const prefs = getAvatarPrefs();
  /** 水印边长（px）。**故意大于容器** —— 让它出界，只露一部分。 */
  const watermarkSize = 520;

  /**
   * ⭐ **实际绘制尺寸** —— 故意 < 128，让库走 30fps 那一档（2026-11-12）。
   *
   * ## 为什么（煊：「频率太高了吧」「阻塞了渲染」）
   *
   * 库按绘制尺寸分帧率：`< 128px` 走 30fps，`≥ 128px` 走满帧 60fps。
   * 水印原来 520px ⇒ **满帧重绘一张 828×828 的位图**（dpr 2 = 68 万像素）。
   *
   * 实测（2 秒主线程耗时）：
   *
   * | 配置 | 净开销 |
   * |---|---|
   * | canvas 520px | 103ms |
   * | scene 520px | 119ms |
   * | **120px 绘制 + CSS 放大** | **11ms** |
   *
   * ⇒ 便宜约 **10 倍**。
   *
   * ⚠️ 能这么干的前提是 `renderer="scene"` —— CSS 3D 是**矢量**的，
   *    放大不糊（截图对比看不出差别）。canvas 是位图，放大会糊。
   *
   * ⚠️ 别把水印的 `watermarkFollow` 和这个小 drawSize 一起用：
   *    指针坐标按绘制尺寸算，放大后会偏。水印默认不跟随，所以现在没事。
   */
  const watermarkDrawSize = 120;

  /**
   * ⭐ **头像的 mood —— 事件驱动，不是轮询**（煊 2026-11-12：
   *    「我们有 agent event 所以这些状态都可以事件驱动的获得 订阅就行了」）。
   *
   * | 时刻 | mood |
   * |---|---|
   * | 正在跑一轮（`status === "streaming"`） | `thinking` |
   * | 一轮结束（streaming → 非 streaming） | `happy`，亮 2.5 秒回 `idle` |
   * | 其它 | `idle` |
   *
   * ## ⭐ 不看「怎么结束的」（煊 2026-11-12 拍）
   *
   * > 「其实用 turn end 就行了 不管任何 reason。如果以后要做 reason 区分，
   * >   再 switch 分支判断就完事了。」
   *
   * 理由站得住：**mood 表达的是生命周期，不是成功/失败的评价。**
   *
   * ```
   *   thinking = 在处理    happy = 刚处理完    idle = 待命
   * ```
   *
   * 这是「它此刻在干什么」，不是「它干得好不好」。出错也是「这一轮结束了、
   * 我回到待命了」—— 那时候板着脸没有信息量。
   *
   * ⚠️ 我第一版反而写岔了方向：先写成「streaming 变 false 就 happy」
   *    （其实这就是对的），中间又「修」成要区分 done/error。
   *    现在按煊这条回到最简单的那个。
   *
   * ## 以后真要区分 reason，怎么加
   *
   * `reducer` 里三种终态是现成的：`status` 有
   * `"streaming" | "done" | "error"`，`iter.endReason` 有
   * `"aborted" | "max_iterations"`。真要做就是在这个 effect 里 switch，
   * **不需要新的数据源** —— 判据：能加分支解决的事，不要加订阅。
   *
   * ⚠️ **只有聊天头用它**，消息上的头像是历史记录 —— 让「几个月前那轮」
   *    现在还在 happy 是错的。头像是「它此刻什么样」，只有一处需要「此刻」。
   */
  let mood = $state<"idle" | "thinking" | "happy">("idle");
  /** 上一帧是不是在跑 —— 只为识别「刚结束」这个**边沿**（不是为看 reason） */
  let prevStreaming = false;
  let happyTimer: ReturnType<typeof setTimeout> | null = null;

  $effect(() => {
    const running = streaming;

    if (running) {
      // 开始跑了 ⇒ 清掉可能还挂着的 happy 计时器
      if (happyTimer) {
        clearTimeout(happyTimer);
        happyTimer = null;
      }
      mood = "thinking";
    } else if (prevStreaming) {
      // ⭐ turn end ⇒ happy（不管 reason，理由见上）
      mood = "happy";
      happyTimer = setTimeout(() => {
        happyTimer = null;
        // ⚠️ 2.5 秒内又开跑了就别覆盖回 idle（那时 effect 已经把它设成 thinking）
        if (!streaming) mood = "idle";
      }, 2500);
    } else {
      // 还没开始过 / 从来没有 assistant ⇒ 平静
      mood = "idle";
    }

    prevStreaming = running;
  });

  // ⚠️ 卸载时清掉计时器 —— 不清的话组件没了还在改 $state（Svelte 会警告/泄漏）
  $effect(() => {
    return () => {
      if (happyTimer) {
        clearTimeout(happyTimer);
        happyTimer = null;
      }
    };
  });

  /**
   * ⚠️ 草稿的真相在 `MarkdownInput` 内部（ProseMirror 持有文档状态），
   * 这里只持有一个**命令式句柄**用来清空 —— 不做 `bind:value`。
   * 提交时拿到的已经是 md 字符串，`onSend(text)` 契约不变。
   */
  let inputApi: MarkdownInputApi | null = $state(null);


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
    if (!inputApi) return;

    const prev = lastAgentId;
    lastAgentId = id;

    /*
     * ⚠️ `getMarkdown()` 必须在这里读 —— 此刻 `MarkdownInput` 还是**旧内容**
     *    （它是常驻实例，不会被重建）。
     *    顺序：先 save 旧的、再 take 新的，**不能反**（见 `switchDraft` 注释）。
     */
    const before = prev === undefined ? "" : inputApi.getMarkdown();

    const next = switchDraft(drafts, prev, id, before);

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
  <div
    class="flex h-[var(--h-chathead)] flex-[0_0_var(--h-chathead)] items-center gap-[9px]
           border-b border-[var(--border-soft)] pr-2 pl-3"
  >
    {#if agent}
      <!--
        ⭐ 头像换成 shadcn `Avatar`（2026-11-11）

        原来是手搓的 `.av-sm`（`--sz-avatar-sm` 方块 + 8px 圆角 + 暖橙底）。
        改成正圆 + `bg-muted` —— 跟 `ChatMessage` 里那个 `.av`（也改成圆了）
        和侧栏伙伴头像（`Avatar.Root`）**三处统一**。

        ⭐ **2026-11-12 统一到 32px**（煊：「聊天区的这个头像不是 32x32，
           其实可以扩大到一样，那么就都可以稳定显示这个 Avatar 了」）。

           原来这里刻意保持 26px（「标题栏比侧栏挤」），但那个理由在引入
           bot 头像之后不成立了 —— 这个库在 24px 是**下限**，16px 就糊了
           （实测 16/20/24/32/48/64 六档）。要显示头像就得到 32px。

           聊天头高 42px，32px 头像上下还剩 5px，不会撑破。
           三处（侧栏 / 聊天头 / 消息）现在**同一个组件、同一个尺寸**。
      -->
      <AgentAvatar avatar={agent.avatarSpec} fallback={agent.avatar} size={32} {mood} />
      <span class="text-[length:var(--fs-name)] font-[var(--fw-medium)] text-[color:var(--text-1)]"
        >{agent.name}</span
      >
      <!-- ⚠️ **三态**，不是二态（2026-10-24）：
           真扫 profile 拿到的 `online` 是 `undefined` —— **我们不知道它在线否**。
           这时**什么都不显示**，而不是显示"离线"。
           （编一个"离线"跟编一个"在线"一样是假的，而且更容易误导：
             用户会以为 agent 真的掉线了。） -->
      {#if agent.online !== undefined}
        <span class="text-[length:var(--fs-meta)] text-[color:var(--text-5)]"
          >{agent.online ? t().agent.online : t().agent.offline}</span
        >
      {/if}
    {:else}
      <!-- 没选中 agent 时的那句提示 —— 弱化成 text-4 / 正常字重（原来是 `.chat-title.muted` 两个类叠加） -->
      <span class="text-[length:var(--fs-name)] font-[var(--fw-normal)] text-[color:var(--text-4)]"
        >{t().chat.noSelection}</span
      >
    {/if}

    <span class="flex-1"></span>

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
          <!-- ⭐ lucide 的 `MoreHorizontal` —— 手写三个 circle 就是它的形状 -->
          <MoreHorizontal class="size-4" />
        </button>
      {/snippet}
    </Menu>

    <!--
      🗑️ 这里原来有个 `[|]`（工作台栏开合按钮）—— 2026-11-11 去掉

      煊：「右上角的那个 工作台 展开收起按钮 直接去掉。」

      它存在的前提是「右边有工作台栏可开合」。转正后的新壳**没接工作台**
      （煊：要重新设计，现在也没啥用），点它只是 emit 一个 `workbench/toggle`
      没人听 ⇒ 是个死按钮，留着反而误导。

      ⚠️ `panelOpen` / `onTogglePanel` 两个 prop 还在（`App.svelte` 仍在传），
         工作台接回来的那天直接用 —— 不用改签名。
    -->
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
    <!--
      ⭐ **背景水印头像**（煊 2026-11-12 的试验）

      > 这玩意儿能不能作为 chatpane 的背景存在的
      > 放个 大水印 Avatar 到这里 效果 不知道怎么样
      > 作为背景图片 而不是 元素 就算出界了也没关系 就是个背景

      ## 为什么挂在 `.msgs-wrap` 而不是 `.msgs`

      `.msgs` 是**滚动容器内部**，在里面 absolute 会跟着内容一起滚走。
      `.msgs-wrap` 是 `position: relative` 且**不滚动** ⇒ 水印钉在消息区，
      内容从它上面滚过去 —— 这才像「墙纸」，而不是「跟着你跑的一张图」。

      ## 为什么可以出界

      它是**背景**，不是元素：不占布局、不参与 flex、`pointer-events: none`。
      超出 `.msgs-wrap` 的部分被父级裁掉 —— 那是想要的效果（只露一角更有氛围）。

      ## ⚠️ 三条硬约束

      1. `pointer-events-none` —— 否则整个消息区点不动了
      2. `aria-hidden` —— 纯装饰，读屏不该念它
      3. `followPointer` **默认关**（可在外观页打开）—— 520px 跟着鼠标转
         会带跑整个区域的视线。idle 的轻微呼吸还留着，所以不是死图。
    -->
    {#if agent?.avatarSpec && prefs.value.watermarkOn}
      <div class="watermark" aria-hidden="true">
        <!--
          ⚠️ 水印的两个值**显式传**，不走 AgentAvatar 的全局默认 ——
             水印有自己的一套开关（外观页里是两个独立分组）。
             混用会让「头像跟随开到、水印跟随关掉」这个组合表达不出来。
        -->
        <!--
          ⚠️ **水印必须用 `renderer="scene"`**（2026-11-12，煊：「频率太高了吧」）。

          库按尺寸分帧率：< 128px 走 30fps，≥ 128px 走**满帧 60fps**。
          我们的头像全是 32px（30fps，不费电），但**水印 520px 是唯一一个满帧的**，
          而且每帧重绘一张 828×828 的位图（dpr 2 = 68 万像素）。

          `scene` 是 CSS 3D + `will-change: transform` ⇒ 动画在**合成器线程**跑，
          主线程只算姿态。库文档原话：「less video memory for a single avatar
          several hundred pixels wide」—— 大尺寸正是它的设计目标。
        -->
        <AgentAvatar
          avatar={agent.avatarSpec}
          fallback={agent.avatar}
          size={watermarkSize}
          followPointer={prefs.value.watermarkFollow}
          anim={prefs.value.watermarkAnim}
          renderer="scene"
          drawSize={watermarkDrawSize}
        />
      </div>
    {/if}

    <!-- ⚠️ `bind:this` 给虚拟列表用 —— 它要读 `scrollTop` / `clientHeight` 算渲染区间 -->
    <div class="msgs scroll" class:streaming data-testid="msgs" bind:this={msgsEl}>
      <div class="mx-auto w-[var(--content-w,min(92%,860px))]">
      <ChatView
        {messages}
        peerAvatar={agent?.avatar ?? "AI"}
        peerAvatarSpec={agent?.avatarSpec}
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
          <!--
            ⭐ 换成 shadcn `Button`（2026-11-11）

            原来是手搓的 `.stop-float`：`--pane-2` 底 + `--accent-line` 描边 +
            `--accent` 字 + 99px 圆角 + `--shadow-pop`。
            现在 `variant="outline"` + `rounded-full` —— 胶囊形状保留（那是它的语义：
            这是浮在消息上的胶囊，不是工具栏按钮）。

            ⚠️ `h-[var(--stop-float-h)]` 显式给高度 —— `.msgs.streaming` 的
               「给浮层让位」内边距靠 `--float-bar-h` 算，那个又依赖这个变量。
               让 Button 自己的 `h-8` 生效会把让位算错（28 vs 32）。
            ⚠️ 方块图标用 `<Square fill="currentColor">` —— 不用字符 ■
               （字符在不同字体下大小差很多，原来那条注释的理由仍然成立）。
          -->
          <!--
            ⚠️ **用原生 `<button>` + `buttonVariants` 的 class，不用 `<Button>` 组件**

            理由：`use:hotkeyTip` 的 `inline` 模式是 `node.appendChild()`
            ——它把键位文本塞进**宿主元素内部**。换成组件的话 action 会挂在
            组件上（Svelte 直接报错 `element.addAction is not a function`），
            包一层 span 又会把键位文本挤到按钮外面。

            ⇒ 只借 shadcn 的**样式**，不借它的 DOM 结构。这也正是煊说的
              「换 shadcn class 就可以了」。
          -->
          <button
            class={cn(
              buttonVariants({ variant: "outline", size: "sm" }),
              "h-[var(--stop-float-h)] gap-2 rounded-full px-3 text-xs shadow-md",
            )}
            onclick={onStop}
            use:hotkeyTip={{ command: "chat.abort", mode: "inline" }}
            title={t().chat.stop}
          >
            <!-- 方块用 CSS 画，不用字符 ■ —— 字符在不同字体下大小差很多 -->
            <!-- 方块用 span 画不用字符 ■ —— 字符在不同字体下大小差很多 -->
            <span
              class="size-[7px] flex-none rounded-[2px] bg-current"
              aria-hidden="true"
            ></span>
            <span class="whitespace-nowrap">{t().chat.stop}</span>
          </button>
        {/if}

        <!-- ⭐ 回到最底：**瞬移**，不做动画。 -->
        {#if !atBottom}
          <!--
            ⭐ 换成 shadcn `Button`（2026-11-11）

            原来是手搓的 `.jumpdown`：34px 正圆 + `--pane-2` 底 + `--shadow-pop`。
            现在 `variant="outline"` + `rounded-full` + `size="icon-sm"`（32px）。

            ⚠️ 顺带把内联 SVG 换成 lucide 的 `<ArrowDown>` —— 原来那手写 path
               是为了精确控制 1.7 的线宽，lucide 默认 2，在 16px 上差 0.3 看不出来。
          -->
          <button
            class={cn(
              buttonVariants({ variant: "outline", size: "icon-sm" }),
              "rounded-full shadow-md",
            )}
            onclick={() => jumpToBottom()}
            title={t().chat.jumpToLatest}
            aria-label={t().chat.jumpToLatest}
          >
            <ArrowDown />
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
    <!--
      ⭐ 外壳换成 shadcn `InputGroup.Root`（2026-11-11）

      ## 只换了「壳 + 两个按钮」，`MarkdownInput` 一行没改

      `MarkdownInput` 不是「输入框」，是**富文本编辑器**（Milkdown / ProseMirror，
      1656 行）。`InputGroup.Textarea` 是 `<textarea>`，换不掉它的核心。

      好在那组件早就留好了接缝：
        · 外壳 `.lg-md` 只有 `display:flex` —— **没有边框、没有背景**
        · 那个圆角框一直是父级（这里）给的
        · 还提供 `toolbar` snippet prop，换按钮不用改它一行

      ⇒ 搬壳 + 换按钮，Milkdown / 附件 / @提及 / Enter 四档语义 / 拖拽调高 全部原样活着。

      ## ⚠️ `data-resize-edge` 必须保留

      `MarkdownInput` 靠 `rootEl.closest("[data-resize-edge]")` 判断拖拽手柄
      该「贴到父容器边框上」（edge 模式）还是「内联」。
      丢了它 ⇒ 手柄退化成 inline，跑到输入框内部，多出一条平行的线。

      ## ⚠️ `h-auto` 必须显式给

      `InputGroup.Root` 自带 `h-8`（32px），会把 Milkdown 压死。
      它的 `has-[>textarea]:h-auto` 对我们不生效 —— 我们是 `<div>` 不是 textarea。
    -->
    <!--
      ⚠️ `w-[var(--content-w,min(92%,860px))] mx-auto` 不能丢（2026-11-11 踩到）

      输入区必须**跟消息流等宽并居中** —— `--content-w` 由 ChatPane 算好（
      跟随用户拖拽的宽度设置），消息区也读同一个变量。

      第一版换壳时漏了这两条 utility，结果输入框**撑满整个面板宽**，
      而消息还是窄的那一列 ⇒ 视觉上输入框比内容宽出一大截（煊截图打脸）。
    -->
    <!--
      ⚠️ **不给 `bg-card`**（2026-11-11 煊：「双底色…感觉怪怪的」）

      官方 `InputGroup.Root` 自带 `dark:bg-input/30` —— 暗色下是半透明底，
      能透出下面一层的底色。我又叠了一个 `bg-card`（不透明）⇒ 输入框变成
      一块跟背景脱节的深色板子。

      ⚠️ `h-auto` 必须给（`InputGroup.Root` 自带 `h-8` 会把 Milkdown 压死，
         而它的 `has-[>textarea]:h-auto` 对 `<div>` 不生效）。
      ⚠️ `w-[var(--content-w)]` + `mx-auto` 必须给（跟消息流等宽并居中）。
    -->
    <InputGroup.Root
      class="h-auto w-[var(--content-w,min(92%,860px))] mx-auto rounded-xl px-3 py-2"
      data-resize-edge
    >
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
      >
        {#snippet toolbar({ submit: doSubmit, pickFiles, hasContent })}
          <!--
            ⭐ 两个圆按钮换成 shadcn 的 `InputGroup.Button`（2026-11-11）

            原来是手搓的 `.lg-round`（26px 圆形 + `--border` / `--accent-soft`）。
            现在用 `InputGroup.Button size="icon-xs"`（24px）。视觉差异：24 vs 26px，
            圆角从「正圆」变成 `calc(--radius - 3px)`（≈ 7px）—— 跟 shadcn 其他按钮一致。

            ⚠️ `disabled` 由**这里**判（`!agent`），不是从 snippet 参数拿 ——
               snippet 只给 `submit` / `pickFiles` / `hasContent` 三样。
               `MarkdownInput` 内部的 `disabled` prop 它看不见。
          -->
          <InputGroup.Button
            variant="outline"
            size="icon-sm"
            class="rounded-full"
            aria-label={t().editor.attach}
            title={t().editor.attach}
            disabled={!agent}
            onclick={() => pickFiles()}
          >
            <Plus />
          </InputGroup.Button>

          <!-- 弹簧：把发送按钮推到最右（原来靠 .lg-sp 的 flex:1） -->
          <span class="flex-1"></span>

          <!--
            ⚠️ **必须 `variant="default"`**（实心主色）—— 官方 prompt-form 就是这样的：
                  <InputGroup.Button size="icon-sm" variant="default" class="rounded-4xl">

               `InputGroup.Button` 的默认 variant 是 `ghost`（透明底）。第一版没显式传，
               结果暗色下**几乎看不见**（透明底 + disabled 时再叠 50% 透明）。
               截图看着像「输入框右下角什么都没有」。
          -->
          <InputGroup.Button
            variant="default"
            size="icon-sm"
            class="rounded-full"
            aria-label={t().editor.submit}
            title={t().editor.submit}
            disabled={!agent || !hasContent}
            onclick={doSubmit}
          >
            <ArrowUp />
          </InputGroup.Button>
        {/snippet}
      </MarkdownInput>
    </InputGroup.Root>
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
  /* ══════════════════════════════════════════════════════════════
     ⚠️ `.chat-head` / `.chat-title` / `.chat-sub` / `.head-spacer` /
        `.msgs-inner` / `.stop-sq` 的样式 **2026-11-11 迁到 utilities 了**
        （模板里写）。

     下面留着的三类，都是**跟行为耦合**、不适合搬的：
       · `.chat` —— 一堆 CSS 自定义属性（`--stop-float-h` / `--jumpdown-size` /
         `--float-bar-h` / `--float-bar-offset`）的**定义点**，搬不走
       · `.msgs` —— `overflow-anchor: none` + `overscroll-behavior: contain`
         两条都是真机白屏的修复（判据见块内注释），不能随手换
       · `.ch-btn` / `.float-bar` / `.msgs.streaming` / `.composer` ——
         伪元素/状态/`calc()` 派生，见各自注释
     ══════════════════════════════════════════════════════════════ */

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

    /* 回到底圆钮的高度 —— 2026-11-11 改成 32px：换成 shadcn `Button size="icon-sm"`
       （`size-8`）之后实际高度是 32，原来手搓的 `.jumpdown` 是 34。
       ⚠️ 这个值参与 `--float-bar-h` 的计算（下面那行），改了它让位内边距跟着变。 */
    --jumpdown-size: 32px;

    /* ⭐ 浮层条的高度 = 里面**最高**那个（两件不要各写一个数）。
       `.msgs.streaming` 的让位内边距从这里派生 —— 否则浮条变高时又压住字，
       而且看起来只是「有时候会盖住」，最难查。 */
    --float-bar-h: max(var(--jumpdown-size), var(--stop-float-h));
    /* 浮条距消息区底边的距离 */
    --float-bar-offset: var(--sp-3);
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

  /* 按钮「开着」时的强调态（`…` 菜单弹出时用它） */
  .ch-btn.on {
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

  /*
   * ⭐ **背景水印**（煊 2026-11-12 的试验）
   *
   * ## 定位：居中偏下，**故意出界**
   *
   * `left: 50%` + `translateX(-50%)` 水平居中；
   * `bottom: -8%` 让它往下沉一点 —— 头像在「地面」下面露一角，
   * 比正中间摆一个更像背景。
   *
   * ⚠️ 尺寸 520px 明确**大于**聊天区高度（720 面板里消息区 ~560）——
   *    出界是**要的效果**，不是 bug。父级没有 `overflow: hidden` 的话
   *    它会露到面板外面，那也认了（用户原话：「就算出界了也没关系」）。
   *
   * ## 透明度
   *
   * 4.5% —— 能看出「那儿有个东西」，但读文字时不会分心。
   * 再高就开始像水印纸了。
   *
   * ## ⚠️ 三条硬约束
   *
   * 1. `pointer-events: none` —— 否则整个消息区点不动
   * 2. `z-index: 0` + `.msgs` 没背景色 ⇒ 内容能盖在它上面
   * 3. 不吃任何布局（absolute 不参与 flex）
   */
  .watermark {
    position: absolute;
    left: 50%;
    bottom: -8%;
    transform: translateX(-50%);
    opacity: 0.045;
    pointer-events: none;
    z-index: 0;
    /* 水印不该被选中/拖拽 */
    user-select: none;
  }

  /*
   * ⚠️ 深色主题下水印要更淡一点 —— 亮色在深底上对比更强，
   *    同样的 4.5% 会更扎眼。
   *
   * 判据：**同一个透明度在两种主题下的「视觉重量」不一样**，
   *      不能只调一个值两边共用。
   */
  :global([data-theme="dark"]) .watermark {
    opacity: 0.035;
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
/* 输入框的样式（高度 / 圆按钮）搬进了 `MarkdownInput.svelte` ——
     三处共用一份，不再靠注释同步。这里只剩外壳的 padding 与分隔线。 */
</style>
