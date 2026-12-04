<script lang="ts">
  import { t } from "$lib/i18n/index.svelte";
  import { getSubmitModeStore } from "$lib/editor/submit-mode.svelte";
  import { contentWidth } from "$lib/layout/columns";
  import { isStreaming, type ChatMessage } from "$lib/chat/reducer";
  import {
    abortGateArmed,
    abortGateArmSeq,
    gateMs,
    setAbortGateEnabled,
    triggerAbortGate,
  } from "$lib/chat/abort-gate.svelte";
  import { switchDraft, type DraftStore } from "$lib/chat/drafts";
  import type { Agent } from "$lib/workbench/model";
  import type { GrowthInfo } from "$lib/ipc/contract";
  import ChatView from "./ChatView.svelte";
  import SelectionToolbar from "./SelectionToolbar.svelte";
  import { quoteIntoInput, setChatInput } from "$lib/chat/insert";
  import { copyText } from "$lib/ui/clipboard";
  import MarkdownInput, { type MarkdownInputApi } from "./MarkdownInput.svelte";
import SkillPinBar from "./palette/SkillPinBar.svelte";
  import { getPinnedSkills } from "$lib/palette/pinned-skills.svelte";
  import Menu, { type MenuItem } from "./Menu.svelte";
  import { fmtDay } from "$lib/records/date";
  import RecordsDialog from "$lib/records/RecordsDialog.svelte";
  import { hotkeyTip } from "$lib/hotkeys/hotkeyTip";
  import * as InputGroup from "$lib/components/ui/input-group/index.js";
  import AgentAvatar from "./AgentAvatar.svelte";
  import AgentName from "./AgentName.svelte";
  import { getAvatarPrefs } from "$lib/appearance/avatar-prefs.svelte";
  import { Button, buttonVariants } from "$lib/components/ui/button/index.js";
  import ModelPicker from "$lib/models/ModelPicker.svelte";
  import CapabilityChip from "$lib/editor/CapabilityChip.svelte";
  import { cn } from "$lib/utils.js";
  import { Plus, ArrowUp, ArrowDown, MoreHorizontal, Terminal, PanelRight } from "@lucide/svelte";
  import { createProcessesStore } from "$lib/processes/store.svelte";
  import { isCompactFloatBar, processActivitySignal } from "$lib/processes/model";
  import ProcessPanel from "$lib/processes/ProcessPanel.svelte";

  /**
   * 聊天栏 —— ⭐ 2026-10-16 起它是**右侧那张融合 card 的左半**。
   *
   * 头部（从左到右）：名字（`AgentName`）·（中间弹簧）· `…`（更多）· **右栏开合**（最右）
   *   - 右栏开合按钮是 **`PanelRight`**（lucide）—— 方向跟它控制的栏一致（右侧）
   *   - 它开着时高亮（`on`）—— 一眼看出右边那半还在不在
   *
   * ⚠️ 更早的版本这里写的是字符 `[|]` + **`PanelLeft`** —— 两处都错：
   *    · 拿字符当图标（该用 lucide；ASCII 图案 `check:icons` 现在也管，见 #841）
   *    · 方向反了：它控制的是**右边**那半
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
    growth,
    drafts,
    liveElsewhere = false,
  }: {
    agent: Agent | null;
    /**
     * ⭐ 当前 agent 的成长状态（issue #443 开、#528 改成 `GrowthInfo`）——
     * 标题栏名字后面的 `Lv.N`。
     *
     * ⚠️ **由上层给**（`ChatPane` 不碰 workbench store），
     *    跟 `agent` / `onSend` 同一个纪律：组件层不知道数据从哪来。
     *
     * `undefined` / `null` = 不知道 ⇒ **不显示 Lv**（不编 Lv.0）。
     * ⚠️ 等级是 Rust 算好的（#528），这里只传不计算。
     */
    growth?: GrowthInfo | null;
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
    /**
     * ⭐ **草稿存储 —— 由上层（`App`）持有，本组件不自己造**（issue #809）。
     *
     * ## 为什么不能长在这里
     *
     * 原来它是 `const drafts = createDraftStore()`，组件实例级。
     * 而 `App.svelte` 的 `{#if platformModule}` 会在切到「我的待办 / MCP」时
     * **把整个 `ChatPane` 销毁** ⇒ Map 跟着死 ⇒ 打了一半的字没人记过，切回来是空的。
     *
     * 提到 `App` 里建一份传进来，Map 就活过组件重建。
     * ⚠️ 仍然是**工厂造实例**（不是模块级单例）—— `drafts.ts` 头部那条
     * 「单测之间不能共享状态」的设计保持不变，只是把实例的**位置**换了。
     */
    drafts: DraftStore;
    /**
     * ⭐ **「它在跑，但这一轮的内容我拿不到」**（2026-12-04）—— 浮条里一条状态胶囊。
     *
     * ## 为什么这个判据由上层给
     *
     * 它需要两个值：`liveAgents.isBusy(id)`（侧栏那路订阅，跨 agent 全收）
     * 和 `chat.hasLiveStream(id)`（当前会话的内存态）。**两个都不在组件层**
     * —— 跟 `growth` / `onContinue` 同一个纪律：组件只画，不自己查数据。
     *
     * 判据本体是纯函数 `$lib/chat/live-elsewhere.ts::showsLiveElsewhere`
     * （四格真值表已穷举）。
     *
     * ## ⚠️ 它**不是** `streaming`
     *
     * `streaming` = 内存里有一条正在吐的 assistant 气泡（看得见正文）。
     * 本 prop = 在跑但**看不见正文**（被传呼唤醒的那一轮，事件从没进过内存）。
     * 两者互斥：`streaming` 为真时上层判据已经返回 false。
     */
    liveElsewhere?: boolean;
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
   * ⭐ **技能快捷入口是 per-agent 的**（2026-12-03）—— 切 agent 就换一套。
   *
   * ## 为什么载入放在这里，不在 `App`
   *
   * `pinnedSkills` 的格子是「某个 agent 钉了哪几本」。`App` 启动时
   * 还不知道要看谁（`loadAgents()` 之后才定），在那里 `load()` 等于
   * 用一个错的 agent 读了一次盘。`agent` 是本组件的 prop ——
   * **它变了就该重读**，这是唯一能保证「切换时跟得上」的位置。
   *
   * ⚠️ 单例（`getPinnedSkills()`）：跟 `MarkdownInput` 里的 palette、
   *    输入框上方的 `SkillPinBar` 必须是同一份 state，否则 Tab 钉住
   *    改动不会传到 chip 条上。
   * ⚠️ `load` 内部带 `loadSeq` 竞态号：连续切 agent 时迟到的读盘结果
   *    不会把新 agent 的格子盖掉。
   */
  const pinnedSkills = getPinnedSkills();
  $effect(() => {
    void pinnedSkills.load(agent?.id ?? null);
  });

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
  /**
   * ⭐ **聊天头的图标按钮（`…` 和右栏开合）—— 一份样式，两个按钮**。
   *
   * ## ⚠️ 为什么不再用 `.ch-btn` 那套 scoped CSS（2026-11-22 实测定的）
   *
   * 改成 shadcn `<Button>` 之后，`class` 是**表达式传进去的**，Svelte 不给它加
   * 作用域哈希；而 scoped 规则是 `.ch-btn.s-QHbu2MIpPPER` ⇒ **规则压根不命中**，
   * 只剩基元的 utility 生效。实测到的差异（同一个按钮，两种长相）：
   *
   * | 属性 | `…`（旧） | 开合（新，错） |
   * |---|---|---|
   * | border-width | 0 | **1px** |
   * | background | transparent | **不透明浅色** |
   * | color | 灰 | **深黑** |
   *
   * ⚠️ 也不能改成 `:global(.ch-btn)`：那让 specificity 退化成 (0,1,0)，跟 tailwind
   * 单类**打平**，谁后加载谁赢 —— 又变成顺序依赖，今天对明天就可能不对。
   *
   * ⇒ 用 tailwind class + `cn()`（clsx + **tailwind-merge**）：同组属性**后写的赢**，
   *  不依赖 CSS 顺序。这才是 shadcn 的正统用法。
   *
   * ## ⚠️ 为什么是 `variant="link"`
   *
   * 其它 variant 都带 `aria-expanded:bg-*`（ghost → `aria-expanded:bg-muted`），
   * 而这两个按钮**都有** `aria-expanded` ⇒ 开着的时候那层底色会赢过下面定义的
   * `bg-transparent` / `bg-brand-soft`，颜色错。`link` 是唯一不带背景 variant 的，
   * 它只有 `underline` —— 用 `no-underline` 拭掉。
   */
  const HEAD_BTN =
    "size-7 grid place-items-center no-underline border-0 bg-transparent cursor-pointer " +
    "rounded-[var(--r-sm)] text-[color:var(--text-3)] transition-[background,color] duration-[130ms] " +
    "hover:bg-[var(--accent)] hover:text-[color:var(--text-1)]";
  /** 按钮「开着」时的强调态（`…` 菜单弹出 / 右栏展开） */
  const HEAD_BTN_ON = "text-[color:var(--primary)] bg-[var(--brand-soft)]";

  /** 把聊天头图标按钮的统一 class 拼出来 —— 两个按钮都走这里，不许各写一份。 */
  const headBtnClass = (on: boolean) => cn(HEAD_BTN, on && HEAD_BTN_ON);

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

  /*
   * ⭐ **把「有东西可停」告诉中断闸**（issue #739）
   *
   * 闸是模块级单例（鼠标和键盘共用一份 state），但它自己不知道有没有在跑。
   * 这件事给 `ChatPane` 写 —— 因为「用户看得见的 streaming」就是它这里的这个 `$derived`。
   *
   * ## ⚠️ 为什么 cleanup 里要传 `false`
   *
   * 这一个 `$effect` 覆盖了 #739 列的四个复位时机里的三个：
   *
   * | 时机 | 怎么盖住 |
   * |---|---|
   * | streaming 结束 | 依赖变化 ⇒ 重新跑，传 false |
   * | 切 agent | 新 agent 没在跑 ⇒ `streaming` 是 false |
   * | 组件销毁 | cleanup 传 false |
   * | fire 之后 | 不靠这里（纯函数自己清） |
   *
   * 不传的话，退出登录后 `enabled` 会永远是 true —— 登录页上按 `Ctrl+.`
   * 就会去 arm，而那边根本没有消息可停。
   */
  $effect(() => {
    setAbortGateEnabled(streaming);
    return () => setAbortGateEnabled(false);
  });

  /**
   * 用户按了停止按钮 —— **过闸**（issue #739）。
   *
   * ⚠️ 不是直接 `onStop()`：要 1s 内点两下才算数，第一下只转一圈。
   * 键盘那条路（`chat.abort` 命令）走的是同一个闸 —— 见 `abort-gate.svelte.ts`。
   */
  function handleStopClick() {
    if (triggerAbortGate() === "fired") onStop();
  }

  /**
   * ⭐ **后台任务的 store**（issue #571）。
   *
   * ## ⚠️ 为什么建在 `ChatPane` 里而不是 `App`
   *
   * 它只服务这一个组件的浮条。建在上层要加 4 个 prop 往下传，
   * 而它需要的东西这里**全都有**（`agent` 的 id）。
   *
   * ## ⚠️ 为什么不内置到 store 自己里
   *
   * store 不碰组件生命周期（谁 `resume()` 谁 `pause()`）——
   * 那是「使用方式」，不是「数据」。它保持可被单测直接调用。
   */
  const procs = createProcessesStore();

  /** 面板开着没 —— 开合状态住这里（`store.open` 只管轮询频率）。 */
  let processPanelOpen = $state(false);

  /** 面板的 DOM（判断「点的是不是外面」用）。 */
  let processPanelEl = $state<HTMLElement | null>(null);

  /** 任务胶囊按钮的 DOM（同样要排除 —— 否则点按钮会「先关再开」）。 */
  let processBtnEl = $state<HTMLElement | null>(null);

  /**
   * agent 变了就换数据源。
   *
   * ⚠️ **必须监听 `agent.id`**，不能只在创建时读一次：
   * `App.svelte` 里 `<ChatPane agent={view.agent}>` 不按 id 加 key，
   * 切 agent 时**组件是复用的** ⇒ 不换数据源就会把上一个 agent 的
   * 后台任务显示在这个聊天里（而且它们可能长得一样，用户根本看不出是错的）。
   */
  $effect(() => {
    procs.setAgent(agent?.id ?? null);
  });

  /**
   * 轮询的生命周期跟着组件走。
   *
   * ⚠️ 浮条上的数字**关着面板也要是对**（那正是「有几个任务」的唯一入口）
   * ⇒ 不能等面板打开才开始轮询。
   */
  $effect(() => {
    procs.resume();
    return () => procs.pause();
  });

  /** 面板开合 → store 的轮询频率跟着变（开着 1 秒、关着 5 秒）。 */
  $effect(() => {
    procs.setOpen(processPanelOpen);
  });

  /**
   * ⭐ **聊天流一变就补刷一次进程表**（issue #636）。
   *
   * ## 为什么光靠轮询不够
   *
   * 面板关着时 5 秒才一轮 ⇒ agent 起了后台任务，胶囊**最坏要等 5 秒才出现**，
   * 而这段时间里它已经在跑了。用户看到的是「明明起了任务，界面却毫无反应」。
   *
   * ## ⚠️ 为什么用 `processActivitySignal` 而不是直接看 `messages`
   *
   * 流式回复时 `messages` 每帧都在变（同一个 part 越来越长）——
   * 照着它刷就等于**每个字都刷一次**。那个信号只数两个**离散量**
   * （工具调用数 / 消息条数），恰好对应「任务起了」和「任务结束了」
   * 两个提交点，流式对它无影响。细节见 `model.ts` 里那个函数的注释。
   *
   * ⚠️ 它只是**一次提示**：到底有哪些任务，永远由 `listProcesses` 说了算。
   */
  const activity = $derived(processActivitySignal(messages));
  $effect(() => {
    // ⚠️ 这一行是**建立依赖**：不读 `activity`，这个 effect 就永远不会因聊天流变化重跑
    void activity;
    // 并发保护在 store 里（`inflight`）—— 这里可以放心连着调
    void procs.refresh();
  });

  /**
   * 浮条要不要出现。
   *
   * ## ⚠️ 原来是 `{#if streaming || !atBottom}`
   *
   * 任务按钮要「有任务就在」—— 不在生成、也没滚上去时它也得在，
   * 否则用户看不到「agent 还挂着 3 个后台任务」。
   */
  const floatBarVisible = $derived(streaming || !atBottom || procs.hasAny || liveElsewhere);

  /**
   * 关面板：点外面 / Esc。
   *
   * ⚠️ **不用 `Dialog` 那套**（它带遮罩、会夺焦点）——
   * 这个面板是非模态的，点外面关就够了。
   */
  function closePanel() {
    processPanelOpen = false;
  }

  /**
   * 「点外面关掉」+ Esc。
   *
   * ## ⚠️ 为什么不用 `Dialog` / `Popover` 组件的那套
   *
   * 它们会 `Portal` 到 body、加遮罩、抢焦点。这个面板要的是相反的东西 ——
   * 它得**贴着浮条待着**，让人能一边看聊天一边对。
   *
   * ## ⚠️ 按钮自己必须排除
   *
   * `click` 会冒泡到 document。不排除的话，点按钮的同一帧里
   * 「开」和「关」都会跑 —— 表现是「点了没反应」。
   */
  $effect(() => {
    if (!processPanelOpen) return;

    const onDocClick = (e: MouseEvent) => {
      const target = e.target as Node | null;
      if (!target) return;
      if (processPanelEl?.contains(target)) return;
      if (processBtnEl?.contains(target)) return;
      closePanel();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") closePanel();
    };

    document.addEventListener("click", onDocClick);
    document.addEventListener("keydown", onKey);
    return () => {
      document.removeEventListener("click", onDocClick);
      document.removeEventListener("keydown", onKey);
    };
  });

  /**
   * ⭐ **背景水印**（煊 2026-11-12）。
   *
   * 三个开关都在**外观页**里（`avatar-prefs`），默认：显 / 动画开 / **不跟随**。
   * 我把「跟随」默认关掉的理由：520px 跟着鼠标转会带跑整个区域的视线。
   * 但那是口味问题 ⇒ 交给用户自己定。
   */
  const prefs = getAvatarPrefs();
  /**
   * 水印边长（px）。**故意大于容器** —— 让它出界，只露一部分。
   *
   * ## ⚠️ 从 520 降到 380（2026-11-12 晚，根据真机 Timeline 数据）
   *
   * 实测（煊录的 6.34 秒）：
   *
   * ```
   * 40 帧 / 6.34s = 6.3 fps        每帧 150ms
   * composite 累计 795ms / 40 次 = 19.9ms/次   ← 瓶颈在这
   * script + style + layout + paint ≈ 3ms/帧
   * ```
   *
   * ⇒ **JS 不是瓶颈，慢在 GPU 合成。**
   *
   * 而 `renderer="scene"` 的成本是「每个可见切片一个合成层」——
   * 尺寸越大，切片越多，合成越贵。降到 380 直接减少切片数。
   *
   * ⚠️ 别再往上调。好看是次要的，它只是个装饰性水印。
   */
  const watermarkSize = 380;



  /**
   * ⚠️ 草稿的真相在 `MarkdownInput` 内部（ProseMirror 持有文档状态），
   * 这里只持有一个**命令式句柄**用来清空 —— 不做 `bind:value`。
   * 提交时拿到的已经是 md 字符串，`onSend(text)` 契约不变。
   */
  let inputApi: MarkdownInputApi | null = $state(null);

  /**
   * 技能快捷入口需要的清单 —— **跟 `/` 面板同一份**（从 `MarkdownInput` 拿）。
   *
   * 为何不在这里自己 `ipc.call("listSkills")`：见 `MarkdownInputApi.getSkillEntries`
   * 的注释 —— 两个消费者各存一份就会“面板里有、chip 那边以为没有”。
   *
   * ⚠️ 用 `$derived.by` 而不是 `$derived(...)`：后者会把
   * `$state(null)` 的 `inputApi` 窄化成 `never`（svelte-check 报
   * `Property 'getSkillEntries' does not exist on type 'never'`）——
   * `$derived` 的表达式在类型推断时按**初始值**看。包成一个函数就正常了。
   */
  const skillEntries = $derived.by(() => inputApi?.getSkillEntries() ?? []);

  /**
   * ⚠️ 卸载时**必须**注销共享句柄（`chat/insert.ts`）。
   *
   * 不注销的话那边留着一个指向死编辑器的引用：右栏文档里点「引用」会
   * **静默插进一个没人看的 ProseMirror 视图**（`insertText` 不抛错，
   * 因为它操作的是对象本身）。这是那种「界面没反应、日志也没东西」的 bug。
   */
  $effect(() => () => setChatInput(null));

  /* ══════════════════════════════════════════════════════════
     ⭐ 划词工具栏（#716）—— 选中消息文本 ⇒ 浮出「引用 / 复制」
     ══════════════════════════════════════════════════════════

     ## 为什么层在这里，而不是 `ChatView` / `ChatMessage`

     两个东西都在这层：
     · 工具栏要贴 `.msgs-wrap`（**定位上下文**，`position: relative` 且不滚动）
     · 引用要 `inputApi`（`MarkdownInput` 的句柄）

     放到 `ChatView` 里就得穿一条 prop 链把这两个**已经在同一层**的东西
     递下去 —— 绕远了，而且「我排第几」的知识本来就不该在列表层之外重复。

     ⚠️ 也**不往每条 `ChatMessage` 挂监听器** —— 一屏几十条各挂一个
     `pointerup` 是白花的开销。选区在 DOM 上是连续的，容器层接一次就够。

     ## ⚠️ 引用**不承诺**渲染成引用框

     输入框的原则是「md 语法一概不转」，`> xxx` 进去就是字面字符，
     发出去 agent 收到的也是字面量（还带反斜杠转义）。
     它的价值是**帮用户省掉逐行手敲** —— 煊 2026-11-20 明确过。
     想要「消息气泡正确渲染 md」另开 issue，**别在这里加隐形变换**。
     ══════════════════════════════════════════════════════════ */

  /** `.msgs-wrap` —— 工具栏的定位上下文（工具栏自己 `position: absolute`） */
  let msgsWrapEl = $state<HTMLElement | null>(null);

  /**
   * 非空 = 工具栏显示中。
   *
   * `text` 是 **`pointerup` 那一刻缓存的**选区文本 —— 不是动作发生时现取：
   * 点按钮会让焦点移走，`getSelection()` 当场被清空 ⇒ 现取只能拿到空串。
   */
  let selBar = $state<{
    text: string;
    /** 相对 `.msgs-wrap` 的横坐标（工具栏**水平中心**） */
    x: number;
    /** 相对 `.msgs-wrap` 的纵坐标（`below` = 选区底边，否则 = 选区顶边） */
    y: number;
    /** 上方放不下 ⇒ 翻到选区下方 */
    below: boolean;
  } | null>(null);

  /** 复制结果反馈 —— 跟 `selBar` **分开存**：一个是「在哪干什么」，一个是「上次干成没」 */
  let copyFeedback = $state<"copied" | "copyFailed" | null>(null);
  let copyFeedbackTimer: ReturnType<typeof setTimeout> | undefined;

  /**
   * 工具栏宽度的一半（**估的**）。
   *
   * 只用于「贴边时别出界」的钳制 —— 不参与精确定位（横向中心锚在 `x` 上，
   * 由 CSS 的 `translate(-50%)` 负责）。真量一次再修正值得吗？不值得：
   * 估偏了只是贴着边缘多/少留几像素，不会错位。
   */
  const SEL_BAR_HALF = 72;

  /** 收起工具栏 + 退回所有瞬时态。**不读 `selBar`** —— 给滚动监听用，避免建依赖 */
  function resetSelBar() {
    selBar = null;
    copyFeedback = null;
    clearTimeout(copyFeedbackTimer);
  }

  /**
   * 消息区 `pointerup` ⇒ 判定这次松手是不是「选了一段消息文本」。
   *
   * ⚠️ 用 `pointerup` 不用 `click`：拖选结束时事件目标常常是文字节点 / 内层
   * span，`click` 在拖选后不一定派发。
   */
  function onMsgsPointerUp() {
    const sel = window.getSelection();
    if (!sel || sel.isCollapsed || sel.rangeCount === 0) {
      resetSelBar();
      return;
    }
    const wrap = msgsWrapEl;
    if (!wrap) return;

    const range = sel.getRangeAt(0);
    /*
     * ⚠️ 判据用 `commonAncestorContainer` **整个落在**消息区里：
     * 跨到头部 / 输入框的选区直接不管（跨气泡选择本来就不在范围内）。
     */
    if (!wrap.contains(range.commonAncestorContainer)) {
      resetSelBar();
      return;
    }

    const text = sel.toString();
    // 纯空白选区（比如不小心拖过一段空白）⇒ 不弹
    if (!text.trim()) {
      resetSelBar();
      return;
    }

    const rect = range.getBoundingClientRect();
    const wrapRect = wrap.getBoundingClientRect();

    /*
     * ⚠️ 选区跟消息区**没有交集** ⇒ 不弹。
     *
     * 人会拖选的只能是看得见的字，所以这条几乎不会命中。它防的是
     * 「选区被程序 / 键盘全选扩大到视口外」那种情况 —— 那时工具栏会被推到
     * `.msgs-wrap` 边界外裁掉（实测截到过：只剩一条被刀刃切断的边）。
     * 宁可不弹，也不浮一个半截的。
     */
    if (rect.bottom < wrapRect.top || rect.top > wrapRect.bottom) {
      resetSelBar();
      return;
    }

    const rawX = rect.left + rect.width / 2 - wrapRect.left;
    const maxX = Math.max(SEL_BAR_HALF, wrapRect.width - SEL_BAR_HALF);
    const x = Math.min(Math.max(rawX, SEL_BAR_HALF), maxX);

    /*
     * 上方空间不够就翻到下方 —— 阈值 = 工具栏高（~32）+ 间距（8）+ 余量。
     * 写死可行：工具栏高度不随内容变（两个短按钮），不需要 ResizeObserver。
     */
    const topSpace = rect.top - wrapRect.top;
    const below = topSpace < 44;
    const y = below ? rect.bottom - wrapRect.top : topSpace;

    copyFeedback = null;
    selBar = { text, x, y, below };
  }

  /**
   * 引用：插进输入框 → **另起一个空段落**（光标落那里）。
   *
   * ⚠️ 「怎么插」的判据**不在这里**了（2026-11-23）—— 收进
   * `$lib/chat/insert.ts`。理由很实在：右栏文档 app 也要干同一件事，
   * 两处各写一份的话，那个 `insertParagraph` 的坑（换行会变成 `&#xA;`）
   * 迟早只在一处被记住。
   */
  function quoteSelection() {
    const bar = selBar;
    if (!bar) return;
    quoteIntoInput(bar.text);
    resetSelBar();
  }

  /** 复制：走 `clipboard.ts` 的三层兜底，**成功才说成功** */
  async function copySelection() {
    const bar = selBar;
    if (!bar) return;
    const r = await copyText(bar.text);
    copyFeedback = r.ok ? "copied" : "copyFailed";
    clearTimeout(copyFeedbackTimer);
    copyFeedbackTimer = setTimeout(() => (copyFeedback = null), 1500);
  }

  /** 点工具栏以外的地方 ⇒ 收起（工具栏自己靠 `closest` 排除） */
  function onWindowPointerDown(e: PointerEvent) {
    if (!selBar) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest?.('[data-testid="selection-toolbar"]')) return;
    resetSelBar();
  }

  /**
   * 消息区上的两个监听器（#716）：
   * · `pointerup` ⇒ 松手时判一次「选了一段消息文本吗」
   * · `scroll`    ⇒ 选区在屏幕上的位置变了 ⇒ 收起
   *
   * ⚠️ 走 `addEventListener` 而不是模板上的 `onpointerup` —— 容器在这里
   * 只是**监听者**（看孩子被选中），不是交互控件；写成模板属性会招一条
   * a11y 警告（“div with a handler must have a role”），而给它捏一个
   * `role` 反而是骗屏幕阅读器。
   */
  $effect(() => {
    const el = msgsEl;
    if (!el) return;
    const onScroll = () => resetSelBar();
    el.addEventListener("pointerup", onMsgsPointerUp);
    el.addEventListener("scroll", onScroll, { passive: true });
    return () => {
      el.removeEventListener("pointerup", onMsgsPointerUp);
      el.removeEventListener("scroll", onScroll);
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
  /*
   * ⚠️ `drafts` 是 **prop**，不是这里 `createDraftStore()`（issue #809）——
   *    它必须活过本组件的销毁重建，见 props 那段注释。
   */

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
<!--
  ⭐ 划词工具栏的两个全局键（#716）：
  · `Escape` ⇒ 收起
  · 点别处 ⇒ 收起（工具栏自己靠 `data-testid` 排除）
-->
<svelte:window onkeydown={(e) => { if (e.key === "Escape") resetSelBar(); }} onpointerdown={onWindowPointerDown} />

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
        ⚠️ **这里原本有个头像，2026-11-12 撤掉了**（煊：

        > 顶栏我打算去掉了 没意义 整个屏幕 有3个头像了 太多了。
        > 顶栏 其实不需要头像。

        ## 为什么它对

        一屏三个头像（侧栏 / 顶栏 / 每条消息）本来就是重复信息：
        顶栏旁边**已经有名字**了，而消息旁那个才是「这是谁说的话」的锚点。
        装饰性重复 = 噪音。

        ## ⚠️ mood 也跟着挪走了

        thinking / happy 原来挂在这里。现在靠**消息旁那个头像**表达 ——
        它的语义还更准（见 `ChatMessage` 的 `mood` prop 注释）：

        | 头像 | 语义 |
        |---|---|
        | 顶栏（已删） | 「此刻」 |
        | **消息旁** | 「**这条**是怎么结束的」 |

        跑起来之后，最新那条消息的头像会 thinking → happy，
        比盯一个顶栏小图标直观得多。
      -->
      <!--
        ⭐ **名字走 `AgentName`**（issue #443）—— 全应用唯一的名字出口。
        等级跟着名字走，所以聊天标题栏也自动有了。
      -->
      <AgentName
        name={agent.name}
        growth={growth}
        class="text-[length:var(--fs-name)] font-[var(--fw-medium)] text-[color:var(--text-1)]"
      />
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
        <Button
          variant="link"
          size="icon-sm"
          class={headBtnClass(open)}
          aria-label={t().chat.more}
          aria-haspopup="menu"
          aria-expanded={open}
          data-testid="chat-more"
          onclick={toggle}
        >
          <!-- ⭐ lucide 的 `MoreHorizontal` —— 手写三个 circle 就是它的形状 -->
          <MoreHorizontal class="size-4" />
        </Button>
      {/snippet}
    </Menu>

    <!--
      ⭐ **右栏（dock）开合 —— 2026-11-22 装回（issue #836）**

      ## 它为什么被删过，又为什么该回来

      2026-11-11 煊：「右上角的那个 工作台 展开收起按钮 直接去掉。」——
      当时它对的原因是「右边没有栏」，点了**画面上没有任何变化**，是个死按钮。

      现在前提反了：右栏容器在 #239 第二步做回来，而 `wire.ts` 一直在听
      `workbench/toggle`（调 `wb.togglePane()`，翻 `wbOpen`）。管道 ②③④⑤
      全通，**缺的从来只是最上游这一个 button** —— 所以它是「装回」，不是「新增」。

      ## ⚠️ 位置：`…` 的**右边**（最右端）

      煊 2026-11-22 拍板。别照老布局放 `…` 左边 —— 右侧栏的开合贴在
      聊天头最右，跟它作用的对象（右栏）在同一条边上，视线不用横跳。

      ## ⚠️ 本步做完**点下去画面上仍然看不出变化**

      右栏的渲染端还没接（`App.svelte` 里 `dock` / `rightW` 零命中）。
      现在点它，`wb.view.collapsed` 会**真的翻转**（用 store 值验，别用眼睛），
      等 #239 第二步容器接上就一按见效。别以为这按钮是坏的。

      ## ⚠️ 为什么用 `<Button>` 基元而不是裸 `<button>`（2026-11-22 被闸门打回后改）

      第一版写的就是裸 `<button class="ch-btn">`（跟上面那个 `…` 同款），CI 直接红：

      ```
      ❌ 裸元素增长 —— 新代码必须用基元
        src/lib/components/ChatPane.svelte: 4 → 5（多了 1 个）
      ```

      **本地为什么是绿的：`check:tokens` 默认是报告模式，CI 里带 `GATES_BLOCKING=1`。**
      ⇒ 本地跑闸门**必须**带上这个开关，否则那道门永远绿（判据：测量开关本身就是变量）。

      这个按钮不需要 `hotkeyTip`（那才是上面 STOP 用裸 button 的理由 ——
      `node.appendChild()` 不认组件），所以没理由不借基元的 DOM。

      `size="icon-sm"` = `size-7` = 28px，跟 `.ch-btn` 的 28px 一致；
      外观仍由 `.ch-btn`（scoped，优先级更高）说了算 —— 实测过像素，跟 `…` 同款。

      ## 图标与文案

      · `PanelRight`（lucide）—— 不用字符 `[|]`。方向跟它控制的栏一致（右侧）。
      · aria-label 用**现成的** `chat.collapseWorkbench` / `expandWorkbench`
        （拆按钮那会儿文案留下了，一直零消费者 —— 正好接上，不必新造 key）。
    -->
    <Button
      variant="link"
      size="icon-sm"
      class={headBtnClass(panelOpen)}
      aria-label={panelOpen ? t().chat.collapseWorkbench : t().chat.expandWorkbench}
      aria-expanded={panelOpen}
      data-testid="chat-toggle-dock"
      onclick={onTogglePanel}
    >
      <PanelRight class="size-4" />
    </Button>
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
  <div class="msgs-wrap" bind:this={msgsWrapEl}>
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
          ⭐ **水印用默认的 `canvas` 渲染器**（2026-11-12 晚，根据真机 Timeline 改回）

          ## 我在这里错过两次，如实记下

          ### 第一次：换成 `scene`，理由看了一半

          库的注释写着「less video memory for a single avatar several hundred
          pixels wide」—— 我据此换了。**但同一段话的后半句是**：

          > `renderer: 'scene'` ... **it costs a compositor layer per visible slice**

          ### 第二次：用错了测量工具

          我在 Chromium 里量主线程耗时，看到 scene 119ms vs canvas 103ms，
          以为「差不多」。**但 `Performance.getMetrics` 的 `TaskDuration`
          只统计主线程 —— GPU 合成那部分它看不见。**

          ### 真机 Timeline 才看清

          ```
          6.34s → 40 帧 = 6.3 fps，每帧 150ms
          composite 累计 795ms / 40 次 = 19.9ms  ← 瓶颈
          script + style + layout + paint ≈ 3ms/帧
          ```

          ⇒ **慢在 GPU 合成，而 scene 是「每切片一个合成层」**。

          ## 现在

          `canvas` = **一张位图、一个合成层**，不管多大都只有一个层。
          配合把尺寸从 520 降到 380，切片/位图规模都下来了。

          ⚠️ 代价是显存（380px × dpr 2 = 760×760 的位图），
             但那比「几十个合成层每帧重估」便宜得多。
        -->
        <AgentAvatar
          avatar={agent.avatarSpec}
          fallback={agent.avatar}
          size={watermarkSize}
          followPointer={prefs.value.watermarkFollow}
          anim={prefs.value.watermarkAnim}
        />
      </div>
    {/if}

    <!-- ⚠️ `bind:this` 给虚拟列表用 —— 它要读 `scrollTop` / `clientHeight` 算渲染区间 -->
    <div
      class="msgs scroll"
      class:streaming
      class:has-tasks={procs.hasAny}
      data-testid="msgs"
      bind:this={msgsEl}
    >
      <div class="mx-auto w-[var(--content-w,min(92%,860px))]">
      <!--
        ⭐ 选项点击 ⇒ 当成一条用户消息发出去（#157）。

        ⚠️ 复用 `onSend`，**不开新的发消息通道** —— 见下方 `onAskChoice`。
      -->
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
        onAskChoice={onSend}
      />
      </div>
    </div>

    <!--
      ⭐ 划词工具栏（#716）—— 贴在消息区上方，定位上下文是 `.msgs-wrap`。

      为什么在这里而不在 `.msgs` 里：`.msgs` 是 `overflow: auto` 的滚动容器，
      放进去会跟着内容滚走（浮层要贴谁，就 relative 到谁）。
    -->
    {#if selBar}
      <SelectionToolbar
        x={selBar.x}
        y={selBar.y}
        below={selBar.below}
        onQuote={quoteSelection}
        onCopy={copySelection}
        feedback={copyFeedback}
      />
    {/if}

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
    <!--
      ⭐⭐ 后台任务面板（issue #571）—— **非模态**。

      ## ⚠️ 为什么不用 `Dialog`

      用户点开它是为了「对照着聊天内容核对」—— agent 说了「我起了 dev server」，
      然后要核对列表里真有这条。模态会把这个参照物盖黑。
      ⇒ 无遮罩、不夺焦点、点外面就关。

      ## 定位：跟浮条用**同一套公式**

      `right: calc((100% - var(--content-w)) / 2 + var(--sp-3))` ——
      跟输入框/浮条共用 `--content-w`，右边缘天然对齐。

      ⚠️ **不要写死 px**：窄屏时会出界（设计稿实测过 375px 聊天区里
      420px 的卡左边越界 2px）。宽度得算上 `right` 那段偏移。
    -->
    {#if processPanelOpen}
      <div class="task-popover" bind:this={processPanelEl}>
        <ProcessPanel
          store={procs}
          agentName={agent?.name ?? ""}
          onClose={closePanel}
        />
      </div>
    {/if}

    {#if floatBarVisible}
      <div class="float-bar">
        <!--
          ## ⭐ 浮条里的顺序（issue #637）：任务胶囊 → 停止生成 → 回到底部

          ## 为什么任务胶囊排**最左**

          因为它回答的是「**现在有几个任务在跑**」—— 一个**状态**，不是一个动作。
          状态放外侧、动作靠右，用户扫一眼就能从最左边读到「agent 还挂着东西」。
          夹在中间时它既不像状态也不像主操作，白白占了一个好位置。

          ## 停止生成为什么在中间

          判据没变：**导航贴边**（回到底永远是最后一个，贴着内容右边缘）。
          中间这一格本来就是「重动作」的位置 —— 现在它左边多了一个状态入口，
          正好把「状态 / 终止 / 导航」三类分开了。

          ⚠️ 改顺序要**连注释一起改** —— issue #637 就是上一版注释（「STOP 在前、
          回到底部在后」）没跟上顺序，下一个读代码的人会把旧顺序当回归修回去。
        -->
        <!--
          ⭐ **后台任务入口**（issue #571 / #637）—— 浮条**最左边**那个。

          ## 为什么比「停止生成」弱一档

          一个是**操作**（终止），一个是**查看**。两个都是白底 outline 会平掉层级
          ⇒ 任务胶囊用 `text-muted-foreground`，面板开着时抬到 `text-foreground`。

          ## ⚠️ 高度必须跟 `--stop-float-h`（28px）一致

          浮条的让位内边距靠 `--float-bar-h = max(--jumpdown-size, --stop-float-h)` 算。
          给 32px 会让让位算错 —— 表现是「有时候会盖住最后一行」。

          ## ⚠️ 窄屏退化（#637 换了顺序后重新想过）

          三个元素并排时，内容宽 < 300px 撑不下 ⇒ 任务胶囊只留数字
          （`buttonShort`）。判据看**内容宽**不看窗口宽 —— 浮条是贴内容右边缘的。

          ⚠️ **“它都在最左了，为什么不让它先保住文字？”** —— 因为退化后它还剩两样东西：
          位置（浮条起点，扫视的入口）+ `Terminal` 图标（有语义）。

          反观「停止生成」：它的图标就是一个**纯方块**，本身不表示任何意思，
          「停止生成」四个字是它唯一的语义载体 ⇒ **那一份文字不能先牺牲**。

          判据：谁退化之后**没人能认出来**，谁就最后退。
        -->
        <!--
          ⭐ **「它在跑，但这一轮的内容我拿不到」**（2026-12-04，煊真机报）

          ## 它填的是哪一格

          被传呼中心 / 后台任务唤醒的 agent 会在后台起一轮。用户点开它时：
          内存里没有骨架（`chatStore.route` 对没打开过的会话整批丢事件）、
          库里也没有这一轮（落库在 `Stage::TurnEnd` 才发生）
          ⇒ 消息区是空的，而它真在跑。

          这一格**不是加载中**：转圈等一会儿就有内容，这个要等**一整轮**跑完。
          所以文案写「正在运行中」+ `title` 里说清代价（见 `zh.ts` 的 `liveElsewhereHint`）。

          ## ⚠️ 位置：状态放最左（跟任务胶囊同一个理由）

          它回答的是「它现在在干什么」—— 一个**状态**，不是一个动作。
          动作靠右（停止生成 / 回到底部），状态放外侧。

          ## 高度必须跟 `--stop-float-h` 一致

          跟任务胶囊同一条：`.msgs.streaming` 的让位内边距靠 `--float-bar-h` 算。
          给高一点就会「有时候盖住最后一行」。
        -->
        {#if liveElsewhere}
          <div
            class="live-elsewhere"
            data-testid="live-elsewhere"
            title={t().chat.liveElsewhereHint}
            aria-label={t().chat.liveElsewhereHint}
            role="status"
          >
            <span class="live-elsewhere-dot" aria-hidden="true"></span>
            <span class="whitespace-nowrap">{t().chat.liveElsewhere}</span>
          </div>
        {/if}

        {#if procs.hasAny}
          <button
            bind:this={processBtnEl}
            class={cn(
              buttonVariants({ variant: "outline", size: "sm" }),
              "h-[var(--stop-float-h)] gap-1.5 rounded-full px-2.5 text-xs shadow-md",
              processPanelOpen ? "text-foreground" : "text-muted-foreground",
            )}
            onclick={() => {
              processPanelOpen = !processPanelOpen;
            }}
            title={t().processes.title}
            aria-label={t().processes.title}
            aria-expanded={processPanelOpen}
          >
            <Terminal class="size-3.5" />
            <span class="tabular-nums">
              {#if isCompactFloatBar(contentW)}
                {t().processes.buttonShort.replace("{n}", String(procs.count))}
              {:else}
                {t().processes.button.replace("{n}", String(procs.count))}
              {/if}
            </span>
          </button>
        {/if}

        <!-- STOP 在中间、回到底部在最后 ⇒ 圆钮贴右（issue 294 的「导航贴边」不变，
             顺序在 #637 里重排过 —— 见 float-bar 开头那段总述）。 -->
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
            onclick={handleStopClick}
            use:hotkeyTip={{ command: "chat.abort", mode: "inline" }}
            title={abortGateArmed() ? t().chat.stopConfirmTitle : t().chat.stop}
            aria-label={abortGateArmed() ? t().chat.stopConfirmTitle : t().chat.stop}
          >
            <!--
              ⭐ armed 时的「转一圈」（issue #739）

              方块外面套一个 270° 的弧，1s 内旋转一整圈后淡出。

              ⚠️ **用 CSS border 画，不用 `<svg>`**：图标闸门（`check-icons`）
              把手写 SVG 当债拦着（“要放 icons.ts，别写死在组件里”）。
              这里确实不需要 SVG —— 一个带缺口的圆框转一圈就是想要的视觉效果。

              `border-right-color: transparent` 制造 270° 缺口，
              没缺口就只会看到一圆不动的东西转 —— 看不出在转。

              ⚠️ **`{#key}` 必须有**：连续两次 arm（中间超时没 fire）时
              `armedAt` 一直是数字，不重建 DOM 的话跑完的 CSS 动画不会自己重播
              ⇒ 第二下的环不转，用户以为第一下没生效。

              ⚠️ **时长从 `gateMs()` 注入**，CSS 里不写时长字面量 ——
              否则改 `ABORT_GATE_MS` 会忘 CSS，环和闸对不上。
            -->
            <span class="relative grid size-4 flex-none place-items-center">
              <!-- 方块用 CSS 画，不用字符 ■ —— 字符在不同字体下大小差很多 -->
              <span
                class="size-[7px] flex-none rounded-[2px] bg-current transition-colors"
                class:abort-armed={abortGateArmed()}
                aria-hidden="true"
              ></span>
              {#if abortGateArmed()}
                {#key abortGateArmSeq()}
                  <span class="abort-gate-ring" style="--gate-ms: {gateMs()}" aria-hidden="true"
                  ></span>
                {/key}
              {/if}
            </span>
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
    <!--
      ⚠️⚠️ `has-disabled:opacity-100` 不能删（#619 实测出来的）

      shadcn 的 `InputGroup.Root` 自带 `has-disabled:opacity-50`：**组里任何一个
      后代 `:disabled`，整组变 50% 透明**。

      而它是按 `:has(:disabled)` 判的 —— 分不清「整组该禁」和「只是发送按钮还没内容可发」。
      输入框空着时发送按钮 disabled ⇒ 整个输入区 50% 透明，连带**弹出来的菜单也是半透明的**
      （后面消息的文字透上来叠字，像素采样 `(255,128,128)`）。

      设计稿那边（shadcn 官方 prompt-input 示例）的选择器就在这排里，所以不能靠「把它挪出去」绕。
      ⇒ 有 agent 时（= 这个组是真的能用的）把那个 opacity 覆盖回来；
         没 agent 时（真的不能用）保留 shadcn 的 0.5，那才是它本来要表达的意思。

      判据：**别让一个「顺手的状态样式」替我们决定「什么算不可用」。**
    -->
    <!--
      ⭐ 技能快捷入口（2026-11-30）—— 在输入框**上方**。

      ## 宽度：跟输入框同一个表达式，**不自己定**

      `w-[var(--content-w,min(92%,860px))]` 是从 `InputGroup.Root` 那一行原样抄的：
      `--content-w` 由本组件根据用户拖拽算好，消息区也读它。
      ⚠️ 写死成 `min(92%,860px)` 的话：用户拖宽输入框时 chip 条不跟，
         两条边错开 —— 而这正是「设计稿跟真落地差距很大」的典型长相。

      ## 只在有 agent 时渲染

      没有 agent = 发不了消息，快捷入口也没意义（跟下面两个按钮同一个门）。

      ## 点 chip 插入

      `inputApi.insertAttachment(...)` 跟 `/` 面板选技能走的是**同一条**
      （`onPalettePick` 里那个分支）。区别只在它不删触发符（没触发符）。

      ⚠️ **焦点前提**：`insertAttachment` 内部是 `tr.replaceSelectionWith(node)`，
      插在 ProseMirror **当前的 selection** 处。`SkillPinBar` 已经在
      mousedown 上 `preventDefault` 了，所以焦点不会跑到 chip 上、选区不会掉。
      真机验证见 PR 里的 CDP 会话（“光标在第 5 个字符处点 chip → 卡片插在那儿”）。
    -->
    {#if agent}
      <SkillPinBar
        class="mx-auto mb-1.5 w-[var(--content-w,min(92%,860px))]"
        entries={skillEntries}
        oninsert={(e) => inputApi?.insertAttachment({ name: e.name, href: e.path })}
      />
    {/if}

    <InputGroup.Root
      class={cn(
        "h-auto w-[var(--content-w,min(92%,860px))] mx-auto rounded-xl px-3 py-2 composer-shell",
        agent && "has-disabled:opacity-100",
      )}
      data-resize-edge
    >
      <MarkdownInput
        placeholder={t().chat.placeholder}
        mode="rich"
        variant="chat"
        /*
         * ⭐ 焦点环画在**壳**这一层（本组件的 `InputGroup.Root`），不在 `MarkdownInput` 里 ——
         * 环必须跟用户看见的那条框同一条边（见 MarkdownInput 的 `focusRing` prop）。
         * 壳有 `px-3 py-2` 内边距，环画在里层就会「框里套框」（煊 2026-11-28 报的）。
         */
        focusRing="host"
        layout="stack"
        submitMode={submitMode.value}
        resizable
        disabled={!agent}
        acceptDrop
        onsubmit={submit}
        onapi={(a) => {
          inputApi = a;
          // ⭐ 同时登记到共享句柄（右栏文档 app 的「引用」要用同一个编辑器）
          setChatInput(a);
        }}
        /*
         * ⭐ **切平台模块时的草稿存盘口**（issue #809）。
         *
         * 为什么不能用下面那个 `$effect`：它只在 `agent.id` **变了**时跑。
         * 切到「我的待办 / MCP」时 id 没变，effect 压根不进；而组件随后被销毁，
         * 那时父子 cleanup 是「**子先父后**」—— 父组件再调 `inputApi.getMarkdown()`
         * 只能拿到 `""`（2026-11-22 实测）。
         *
         * ⇒ 唯一确定的时机是 `MarkdownInput` 自己快要死的那一刻，由它把
         *   最后一帧内容递出来。本组件只管接着写进 `drafts`。
         *
         * ⚠️ 两条路径**不重叠**：切 agent（不销毁）只走下面那个 `$effect`；
         *    切平台模块（销毁）只走这里。
         */
        onlastcontent={(md) => drafts.save(agent?.id ?? "", md)}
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

          <!--
            ⭐ 付费能力开关（#855 联网 / #867 调研）—— 紧挨附件按钮。

            ⚠️ 它们**在弹簧左边**（也就是「左下角」这一组）：这一排的语义是
               「这一条消息怎么发出去的」——附件是、联网是、查专业数据集也是。
               右边的模型 / 强度 / 发送是「谁来答、什么时候发」，不同一类。

            ⚠️ 顺序有意义：**先找线索（联网），再取证（调研）** ——
               跟真实尽调的三步对应（见 chip 里那段注释）。

            ⚠️ `disabled={!agent}` 跟附件按钮同一个门：没有 agent 时
               没有「下一轮」可言，点了也白点。

            ⚠️ ⚠️ **两颗都靠 `CapabilityChip` 的一个实例渲染**，别在这里
               写 `{#if}` 区分能力 —— 区分逻辑在组件里（按 capability 查图标与文案）。
          -->
          <CapabilityChip
            capability="webSearch"
            agentId={agent?.id ?? null}
            disabled={!agent}
          />
          <CapabilityChip
            capability="dataPro"
            agentId={agent?.id ?? null}
            disabled={!agent}
          />

          <!-- 弹簧：把下面那三个推到最右（原来靠 .lg-sp 的 flex:1） -->
          <span class="flex-1"></span>

          <!--
            ⭐ 模型 / 思考强度（#619）—— 就在发送按钮左边，
               跟 shadcn 官方 prompt-input 示例同一排同一个位置。

               `[+]  …  [模型 ▾]  [强度 ▾]  [↑]`
          -->
          <ModelPicker {agent} />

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

  /* ⚠️ 聊天头图标按钮（`.ch-btn`）的 CSS **2026-11-22 退休了** ——
     两个按钮改成 shadcn `<Button>` 后，class 是表达式传的，Svelte 不加作用域哈希，
     这套 `.ch-btn.s-xxx` 规则根本命中不上（实测：border 1px、底不透明、字变深）。
     现在样式在 `HEAD_BTN` 那份 tailwind 常量里，两个按钮共用一份。
     详见脚本区那个常量的注释。 */

  /* ⭐ **中断闸的环**（issue #739）

     ## ⚠️ 时长只从 `--gate-ms` 来

     它在模板里由 `gateMs()` 注入（=`ABORT_GATE_MS`）。
     **这里绝不许写 `1s`** —— 写死的话改常量会忘 CSS，
     结果就是「环转完了闸还开着」或「环还没转完就能中断」。

     ## 为什么靠 CSS 动画而不是 JS timer 消失

     环的**消失**是表现层，不参与判定（判据是时间戳，见 `abort-gate.ts`）。
     所以让动画自己跑完最省事，也不会被后台 timer 节流坑到。

     ⚠️ 但后台窗口里 CSS 动画也会被拖慢/暂停 —— 切回来时可能看到半环。
     那是**方向安全**的不一致：闸已经过期，再点只会重新 arm，不会误中断。
     宁可不中断，不误中断。 */
  .abort-gate-ring {
    position: absolute;
    /* 方块 7px、容器 16px ⇒ 外扇 5px 让环直径 ≈ 17px，跟其他图标一个量级 */
    inset: -5px;
    border-radius: 50%;
    border: 2px solid var(--primary);
    /* ⚠️ 这个缺口是「在转」的**唯一视觉依据** ——
       没缺口的圆怎么转都看不出来 */
    border-right-color: transparent;
    pointer-events: none;
    animation: abort-gate-spin var(--gate-ms) linear forwards;
  }
  @keyframes abort-gate-spin {
    0% {
      transform: rotate(0deg);
      opacity: 1;
    }
    /* 最后一小段才开始淡出 —— 「转一圈」要看得完整 */
    88% {
      opacity: 1;
    }
    100% {
      transform: rotate(360deg);
      opacity: 0;
    }
  }

  /* armed 时方块换成强调色 —— 「这个按钮正在等确认」 */
  .abort-armed {
    color: var(--primary);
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

  /* ⭐ **「后台起的那一轮在跑」状态胶囊**（2026-12-04）

     为什么不用 shadcn 的 `Button`：它不是按钮，**点它没任何事发生**。
     长得像按钮会让人去点（点完什么都不发生 = #886 那类「看起来能做」的坑）。
     所以它是个 `role="status"` 的哑胶囊，`pointer-events: auto` 只为了让
     `title` 能弹出来（容器是 `pointer-events: none`）。

     ⚠️ 高度跟 `--stop-float-h` 一致 —— 同一排的元素高矮不一，让位就算错。 */
  .live-elsewhere {
    display: flex;
    align-items: center;
    /* ⚠️ 间距一律走令牌（`check:tokens` 会拦新写的 px） */
    gap: var(--sp-2);
    height: var(--stop-float-h);
    padding: 0 var(--sp-3);
    border-radius: 99px;
    background: var(--pane-2);
    border: 1px solid var(--border);
    color: var(--text-2);
    font-size: 12px;
    white-space: nowrap;
    box-shadow: var(--shadow-pop);
    /* 光标不动它 —— 它不可读也不可点 */
    cursor: default;
    user-select: none;
  }

  /* 呼吸的小圆点：唯一能表达「还活着」的动效。
     ⚠️ `animation` 而不是 `<svg>` —— 图标闸门（`check-icons`）把手写 SVG 当债拦。 */
  .live-elsewhere-dot {
    width: 7px;
    height: 7px;
    flex: none;
    border-radius: 50%;
    background: currentColor;
    animation: live-elsewhere-pulse 1.6s ease-in-out infinite;
  }

  @keyframes live-elsewhere-pulse {
    0%,
    100% {
      opacity: 0.25;
    }
    50% {
      opacity: 1;
    }
  }

  /* ⚠️ 系统设了「减少动态」就不呼吸（前庭敏感的人会被小东西闪到） */
  @media (prefers-reduced-motion: reduce) {
    .live-elsewhere-dot {
      animation: none;
      opacity: 0.7;
    }
  }

  /* ⭐ **后台任务面板**（issue #571）—— 非模态，不遮罩，不抢焦点。

     ## 定位：跟 `.float-bar` 用**同一套公式**

     贴着浮条往上弹（`bottom: calc(100% + 8px)` 不行 —— 它不在 float-bar 里），
     所以直接用浮条的坐标基准：`right` 对齐内容右边缘、`bottom` 比浮条高一档。

     ⚠️ 宽度得算上 `right` 那段偏移：`right = (100% - cw)/2 + 12px = 4% + 12px`，
        所以可用宽 = `96% - 24px`。
        设计稿实测过：写 `calc(100% - 24px)` 时，375px 聊天区里 420px 的卡
        **左边越界 2px**（差的就是那 4% 的一半）。

     ⚠️ `z-index` 要比 `.float-bar`（20）高：面板是从浮条**上方**弹的，
        但它自己的下边缘就在浮条上面，不重叠 —— 取 30 只是保险。 */
  .task-popover {
    position: absolute;
    z-index: 30;
    bottom: calc(var(--float-bar-offset) + var(--float-bar-h) + 8px);
    right: calc((100% - var(--content-w, 860px)) / 2 + var(--sp-3));
    width: min(420px, calc(96% - 24px));
    /*
     * ⚠️ **高度上限：不能跑出聊天区顶**
     *
     * 面板是 `bottom` 定位的 —— 内容长了就**向上长**。不加限制的话，
     * 展开两三个行之后它会顶出 `.msgs-wrap`，把聊天头部（头像+名字）盖掉，
     * 而那个是用户判断「我在哪个聊天」的唯一标识。
     *
     * 算式：可用高 = 容器高 - 浮条占的位置 - 上下各留 8px。
     * 剩下的交给 ProcessPanel 内部的列表去滚（`flex-1 min-h-0`）。
     */
    max-height: calc(100% - var(--float-bar-offset) - var(--float-bar-h) - 16px);
    display: flex;
    flex-direction: column;
    /* ⚠️ 展开动画省了 —— 面板是「瞬间出现的东西」，
       做一个 150ms 的淡入只会让「点开 - 看到」多等一拍。 */
  }
  /* ⚠️ 生成中给浮层条让位 —— 否则它压住最后一行字。
     判据：**浮层遮挡的问题用「给被遮的东西让位」解，不靠挪浮层**（挪走了就不就近了）。

     ⭐ 让位高度**从浮条高度派生**，不写死：
        写死等于同一个值有两个事实源 —— 哪天浮条变高（换字号 / 加图标 / 多一个按钮），
        这里不会跟着变，又压住字了，而且**看起来只是「有时候会盖住」**，最难查。

     ⚠️ 从 `--stop-float-h` 改成 `--float-bar-h`（issue 294）：
        现在浮条里最高的可能是回到底圆钮（34px），不是 STOP（28px）。

     ⭐⭐ `has-tasks` 是 issue #571 加的（另一个条件，同一个坑）：
        任务胶囊要「有任务就在」—— 而那是「没在生成、也不在上滚」的稳态。
        不把稳态也写进来的话，浮条会**静默压住最后一行字**，
        而且只在「有后台任务、但没在生成」时出现 —— 属于最难查的一类。

     ⚠️ 为什么不用 `:has(.float-bar)` 一次写完：
        `!atBottom` 时浮条也在，但那时**不该**加内边距 ——
        内容会跳动，正在看的位置会被推走。
        ⇒ 只对「持续存在」的两种状态（生成中 / 有任务）让位。 */
  .msgs.streaming,
  .msgs.has-tasks {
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

  /*
   * ⭐ 输入框焦点环（2026-11-28）—— 画在**壳**上，不在 `.lg-md` 上。
   *
   * `MarkdownInput` 那条环画的是 `.lg-md`（内层布局容器，无边框无背景），
   * 而聊天这档的外壳是 `InputGroup.Root`：14px 圆角 + `px-3 py-2` 内边距。
   * 环缩在里面（实测 452×78 @8px vs 壳 478×96 @14px，横内缩 13px、纵 9px），
   * 圆角也对不上 ⇒ 「框里套框」。煊 2026-11-28：「输入框 focus 有个不匹配大小的 outline」。
   *
   * 判据：**环必须跟用户看见的那条框同一条边。** ⇒ 本档传 `focusRing="host"`，
   * 环由这里画；待办 / 笔记那两档仍是 `MarkdownInput` 自己画（它们外面没有框）。
   *
   * ⚠️ 只认编辑区（`.lg-md-content`），不是 `:focus-within` —— 工具栏按钮 / 拖拽手柄
   *    聚焦时不该点亮整圈（两圈不同颜色的环，原因见 `MarkdownInput` 里那条规则的注释）。
   */
  .composer :global(.composer-shell:has(.lg-md-content:focus-within)) {
    outline: 2px solid var(--primary);
    outline-offset: -2px;
  }

/* 输入框的样式（高度 / 圆按钮）搬进了 `MarkdownInput.svelte` ——
     三处共用一份，不再靠注释同步。这里只剩外壳的 padding 与分隔线。 */
</style>
