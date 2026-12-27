<script lang="ts">
  /**
   * ⭐ App —— legion 主界面（2026-11-11 转正，按 shadcn `sidebar-07` 搭的三栏）
   *
   * ## 它是怎么来的
   *
   * 2026-11-11 之前这里是手搓的 AppShell + Sidebar（1162 行 + 462 行 scoped CSS
   * 管 rail 模式）。煊：
   *   > 我们主页骨架：1. 手搓的响应式 2. 手搓的三栏 3. 手搓的控件……总之……全手搓……
   *
   * 于是走「平行版」路线：先做一个零业务的 `App2.svelte` 骨架（`/app2` 路由），
   * 形状验收通过后一栏一栏接线，接完改名成 `App.svelte` 转正，删掉原版。
   *
   * ## 三处设计（骨架阶段定下的）
   *
   * ① rail 折叠用官方的 `collapsible="icon"`
   *    （手搓那 462 行 scoped CSS 退休；白拿动画 / cookie 持久化 / Cmd+B / tooltip）
   * ② 内容区**不浮起**，跟 `sidebar-07` 一样直角铺满（2026-11-25 改）
   * ③ 宽度用 shadcn 默认 16rem / 3rem
   *
   * ## ⚠️ ② 曾经是 `variant="inset"`，为什么撤了（2026-11-25）
   *
   * > 煊：main 区域 sidebar-07 其实没有 card 圆角，而是直接直的。
   * > 另外收起 rail 的时候左侧栏明显比 sidebar-07 要显得宽，尤其右边空隙更多。
   *
   * 抄 `sidebar-07` 时多了这一个 prop，代价是**两条同时偏掉**（真机量过）：
   *
   * | 量什么 | 官方（默认 variant） | 我们（inset） |
   * |---|---|---|
   * | 侧栏总占位（收起） | 48px | **66px** |
   * | 图标条净宽 | 48px | **50px** |
   * | 图标条 → main 空隙 | 0 | **14px** |
   * | main 圆角 / margin | 无 | **14px / 8px** |
   *
   * 根因不在我们的 CSS，在 `sidebar.svelte` 的公式：`floating` / `inset` 变体为了
   * 让浮起卡片对齐，收起宽度算成 `calc(--sidebar-width-icon + spacing(4) + 2px)`
   * ⇒ 48 + 16 + 2 = 66，且 container 还挂 `p-2`、main 又叠 `ml-2`。
   *
   * 而 `sidebar-07` 的 `AppSidebar` **从来没传 variant** —— `Sidebar.Inset` 上那串
   * `peer-data-[variant=inset]:m-2/rounded-xl/shadow-sm` 在官方那份里**永不触发**。
   * 我们等于照着文档抄了 prop，却没抄到「官方没抄这个」。
   *
   * ## 接线范围（煊 2026-11-11 定）
   *
   * | 区域 | 接了什么 |
   * |---|---|
   * | 系统导航 | 只留「我的待办」「MCP」（其余四项注释掉，将来要做） |
   * | 伙伴 | `wb.agents` 真实数据 + 三态（扫描中 / 空 / 失败） |
   * | 聊天 | **原版 `ChatPane`**（煊：差别只在气泡和头像，不值得为换而换） |
   * | 设置 | 点账户条目 / `＋` → `SettingsPanel` |
   * | 工作台 | ✅ 右栏 `DockPane`（2026-11-22 #843）：tab 容器 + 启动台 + 拖拽调宽；窄屏自动转抽屉 |
   *
   * ## ⚠️ 转正时丢掉的东西（一件件补回中）
   *
   * 原版 `App.svelte` 里有、转正时**没迁**的，现在的状态：
   *
   * | 东西 | 状态 |
   * |---|---|
   * | 工作台 | ✅ **已补回**（2026-11-22 #843）：`lib/components/dock/DockPane.svelte`（tab 容器 + 启动台 + 拖拽调宽），替掉原版 `WorkbenchPane` |
   * | 热键调度 | ✅ **已补回**（2026-11-20 #741）：`src/main.ts` 的 `wireHotkeys()` 调 `installHotkeyDispatcher()`，另挂 `<HotkeyHost>` |
   * | 响应式档位（窄屏抽屉） | ✅ **已接**（2026-11-22）：本文件顶部的 `winW` / `tier` / `activeTier`，大于 1008 内联一栏，小于则抽屉 |
   * | dev 面板（`StateWall` / `ManagersPanel`） | ❌ 仍未挂 |
   * | telemetry 打点 | ✅ **已接**（2026-11-30 #1292）：`installTelemetry()` 在下面那个独立的 `onMount` 里挂 —— 接上总线 + 报 `app_started` / `heartbeat` / `app_closed` |
   * | perf 打点 | ❌ 仍未挂 |
   *
   * ⚠️ 没接的那几个**代码还在仓库里**（组件没删），只是这个壳没挂它们。
   *
   * ## ⚠️ 三栏怎么塞进「两栏」的壳
   *
   * `sidebar-07` 是两栏（侧栏 + 内容区）。`Sidebar.Inset` 里只有一栏的位置，
   * 所以中间那层 `flex min-h-0 flex-1` 是我们自己补的。
   * **这一层是给右栏留的** —— 现在挂的是 `DockPane`（#843）；收起时它不渲染，聊天区撑满。
   */
  import { onMount, untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import { ipc } from "$lib/ipc";
  import type { AgentStreamEvent } from "$lib/ipc";

  // ---- store 装配 ----
  import { createShellStore } from "$lib/shell/shell.svelte";
  import { createChatStore } from "$lib/chat/chatStore.svelte";
  // ⭐ 侧栏「伙伴」第二行的数据源（issue #414）—— 跟 chatStore 是两个订阅者，
  //    它只记「最新一行 + 红点」，不建完整 chat state。见该文件头部的长注释。
  import { createMurmurStore } from "$lib/chat/murmur.svelte";
  import { turnsToChatMessages } from "$lib/chat/history";
import { createDraftStore } from "$lib/chat/drafts";
  import { createWorkbenchStore } from "$lib/workbench/store.svelte";
  import { initManagers } from "$lib/managers/managers.svelte";
  // ⭐ 平台模块的数据变更（Rust → 前端）—— 模型清单 / todo 都靠这条推
  import { registerDomainHandler, wireDomainChanges } from "$lib/platform/change-wire";
  // ⭐ `legion_show` 的最后一公里（2026-11-23）—— 后端说「展示这份」⇒ 右栏打开
  import { wireDocShow, DOC_APP_ID } from "$lib/document/wire";
  import { wireBrowserClosed, wireBrowserOpen } from "$lib/browser/wire";
  // ⭐ 对话里一次 App 入口工具调用（create_view）⇒ 带着真 elements 打开 MCP App（#1617 阶段 3）
  import { wireMcpAppSeed } from "$lib/workbench/wire";
  import { getPendingDocsStore } from "$lib/document/pending.svelte";
  import { documentStore } from "$lib/document/store.svelte";
  import { modelsStore } from "$lib/models/store.svelte";
  import { mcpStore } from "$lib/mcp/store.svelte";
  // ⭐ 侧栏底部用量摘要（2026-12-23）—— 不再露账号名/邮箱
  import UsageSummary from "$lib/usage/UsageSummary.svelte";
  import { getUsageStore } from "$lib/usage/store.svelte";
  import { usageTooltip } from "$lib/usage/model";
  import type { McpServerView } from "$lib/ipc/contract";
  import { parseDeepLink } from "$lib/deeplink/parse";
  import { getWorkbenchRuntimes } from "$lib/workbench/runtimes.svelte";
  import { getBus } from "$lib/events/bus.svelte";
  import { wireEvents } from "$lib/events/wire";
  // ⭐ 埋点接线（#1292）—— 一个入口装配 reporter + 生命周期 + 退出钩子
  import { installTelemetry } from "$lib/telemetry";
  // ⭐ 反馈待发队列的补发（#1557 → #1234）—— 上次没送出去的，这次开机补上
  import { flushFeedbackQueue } from "$lib/feedback/submit";
  import { agentToSyncChat } from "$lib/chat/follow-view-agent";
  import { getAuth } from "$lib/auth/state.svelte";
  import { getPinnedAgents, orderAgents } from "$lib/agent/pinned-agents.svelte";
  /*
   * ⭐ **总管**（issue #1111）：启动默认进他的会话 + 左栏给他一顶皇冠。
   * 三态判定全在 `chief.svelte.ts`，这里只消费 `id` / `stale`。
   */
  import { getChiefStore } from "$lib/agent/chief.svelte";
  import { getAvatarPrefs } from "$lib/appearance/avatar-prefs.svelte";
import { isRingBusy } from "$lib/avatar/phase";
import { createBackgroundRings } from "$lib/avatar/background-ring.svelte";
import { createLiveAgents } from "$lib/avatar/live-agents.svelte";
  /**
   * ⭐ 传呼飞行（好玩的表现层）：`send_msg` 工具调用时画一道光球弧线。
   * 只读 `agent:stream`，不改发信逻辑；语义边界见 `$lib/mail/flight.ts`。
   */
  import { createMailFlightStore } from "$lib/mail/flight.svelte";
  import MailFlightOverlay from "$lib/components/MailFlightOverlay.svelte";
import { cn } from "$lib/utils.js";
  /*
   * ⚠️ 为什么这里要自己造一个 `IsMobile`，而不是 `useSidebar()`：
   *
   * `useSidebar()` 是 `getContext()`，只能在 **Sidebar.Provider 的子孙组件**里调用。
   * 而 `App.svelte` 本身在 Provider **外面**（Provider 是它模板里的一层）
   * ⇒ 顶层调用拿不到 context。
   *
   * 这里只需要一个「是不是手机」的布尔（给 tooltip 的 `hidden` 用），
   * 所以直接用同一个 `IsMobile` 类 —— 跟 sidebar 内部那个是**同一个实现、
   * 同一个断点**（768px），只是各自的实例。
   */
  import { IsMobile } from "$lib/hooks/is-mobile.svelte";

  // ---- 组件 ----
  import * as Sidebar from "$lib/components/ui/sidebar/index.js";  import * as Collapsible from "$lib/components/ui/collapsible/index.js";
  import * as Avatar from "$lib/components/ui/avatar/index.js";
  import LiveAgentAvatar from "$lib/components/LiveAgentAvatar.svelte";
  import AgentName from "$lib/components/AgentName.svelte";
  import { LEGION_MARK } from "$lib/components/icons";
  import * as DropdownMenu from "$lib/components/ui/dropdown-menu/index.js";
  import ChatPane from "$lib/components/ChatPane.svelte";
  /**
   * ⭐ 聊天区「一个伙伴都没有」时的 empty 引导页（煊 2026-11-23）。
   * 判据（哪一档）在 `.ts` 里，组件只画 —— 跟 `follow-view-agent.ts` 一个套路。
   */
  import NoAgentGuide from "$lib/components/NoAgentGuide.svelte";
  import { guideVariant } from "$lib/chat/no-agent-guide";
  import DockPane from "$lib/components/dock/DockPane.svelte";
  import {
    dockPresentation,
    paneActionOnPrefLoaded,
    nextTierOfWindow,
    shouldCollapseOnTierChange,
    tierOfWindow,
    type Tier,
  } from "$lib/layout/columns";
  import HotkeyHost from "$lib/hotkeys/HotkeyHost.svelte";
  import { verifyHotkeyWiring } from "$lib/hotkeys/dispatcher";
  import SettingsPanel from "$lib/components/SettingsPanel.svelte";
  import { getUserPresenceStore } from "$lib/presence/user-presence.svelte";
  // ⭐ 工作签名（2026-12-26）—— 用户自己写的一句话，跟在场状态是两根轴
  import { getWorkSignatureStore } from "$lib/signature/work-signature.svelte";
  import WorkSignatureDialog from "$lib/signature/WorkSignatureDialog.svelte";
  import { formatDuration } from "$lib/presence/format";
  import { moduleFor } from "$lib/platform/registry";
  import { messagesStore } from "$lib/messages/store.svelte";
  // ⭐ 部门白板（#1749）—— 侧栏组 / 面板 / 新建部门对话框
  import { boardStore } from "$lib/board/store.svelte";
  import BoardPanel from "$lib/board/BoardPanel.svelte";
  import NewSectionDialog from "$lib/board/NewSectionDialog.svelte";
  import {
    ListChecks,
    Plug,
    // ⭐ 闹钟（定时任务）—— 2026-12-08 接上骨架，见 navMain 里那条注释
    Clock,
    // ⭐ 「你的消息」（#1467）—— 用户通知中心入口
    Mail,
    ChevronsUpDown,
    ChevronRight,
    ChartNoAxesColumn,
    Plus,
    Settings,
    Pin,
    Crown,
    LogOut,
    Check,
    ArrowDownToLine,
    PenLine,
  } from "@lucide/svelte";
  import { startupStep } from "$lib/startup-step";
  /**
   * ⭐ 自更新（#700 S4b）。
   *
   * ⚠️ 菜单项和弹窗必须用**同一份** store（`updater` 是单例）——
   * 否则「菜单里点了检查，弹窗不更新」。
   */
  import { updater } from "$lib/update/store.svelte";
  import UpdateDialog from "$lib/update/UpdateDialog.svelte";
  // ⭐ 全局 toast（svelte-sonner，shadcn-svelte 的 sonner 组件）—— 默认右下角
  //    （声频输入失败这种「用户面一句人话」的提示走它，不再贴输入框上方）
  import { Toaster } from "$lib/components/ui/sonner/index.js";
  // ⭐ 电脑操控活跃检测（#1688）—— 顶部那条指示条。⚠️ 全局只能一个实例
  //    （蓝↔绿的切换边沿靠它的 rAF 唯一一份，两个实例会发两遍消息）。
  import DesktopActivityIsland from "$lib/components/DesktopActivityIsland.svelte";

  /** 登录态（issue #552）—— 侧栏底部下拉里的「退出登录」要用 */
  const auth = getAuth();

  const shell = createShellStore();
  const chat = createChatStore();
/*
 * ⭐ **草稿存储提到这一层**（issue #809）。
 *
 * 它原来是 `ChatPane` 里的 `const`，组件实例级 —— 而下面 `{#if platformModule}`
 * 会在切到「我的待办 / MCP」时把 `ChatPane` **整个销毁**，Map 跟着死，
 * 打了一半的字就这样没了（切 agent 反而是好的，那是 #348 的另一条路径）。
 *
 * 放这里 ⇒ 活过组件重建 ⇒ 切回来能取回。
 * ⚠️ 仍然不落盘（重启就没了）—— `drafts.ts` 头部那条「别顺手加存储」保持不变。
 */
const drafts = createDraftStore();

  /**
   * ⭐ **主区要渲染哪个平台模块** —— 查 `platform/registry.ts` 那张表。
   *
   * 四种情况（顺序写在 `registry.ts` 文件头的注释里）：
   *
   * | `activeNav` | 渲染 |
   * |---|---|
   * | `""` | **stage**（聊天 + 工作台）—— 默认态 |
   * | `"settings"` | 覆盖层（不在这个分支里，见文件尾）|
   * | `"dev"` | 调试面板 |
   * | `"todo"` / `"mcp"` | 查表；**查不到就回 stage**（不是空白）|
   *
   * ⚠️ 以前这个函数**全仓零引用** —— 表建好了、没人查，所以左栏点什么都
   *    只会把 `activeNav` 改掉，主区永远还是聊天。这就是「入口断了」的第三处。
   */
  const platformModule = $derived(moduleFor(shell.activeNav));
  /** 手机/窄窗判断（只给伙伴项的 tooltip 用，见 import 处那段说明） */
  const isMobile = new IsMobile();
  /** 侧栏每项第二行：「它正在嘟囔什么」+ 跑完的红点 */
  const murmur = createMurmurStore();
  const wb = createWorkbenchStore();
  /**
   * managers 单例（`agents.labelOf` 等统一出口）。
   * ⚠️ 必须在 `wb` 之后（闭包读 `wb.profiles`）；原来在下面第 ~300 行，
   *    #1749 把它提到这里 —— `boardRoster` 的 `$derived` 要引它（存闭包，不快照）。
   */
  const managers = initManagers(wb);

  /**
   * ⭐ **当前对象 = 某个部门（#1749）** —— 跟 `view.agent` 并排的另一条「当前对象」。
   *
   * v4 定：**不碰 `activeNav` / `moduleFor` / `NavId`**。点部门项 = 像点 agent 一样
   * 「选当前对象 + `shell.selectNav("")`」，主区自己分派到 `BoardPanel`。
   * 点伙伴 / 其它导航时清掉（`agentRow` 的 onclick 里）。
   */
  let currentSectionId = $state<string | null>(null);
  let newSectionOpen = $state(false);
  const currentSection = $derived(
    boardStore.sections.find((s) => s.id === currentSectionId) ?? null,
  );
  /** 白板表单 / 成员选择用的 agent roster（显示名统一走 `labelOf`；头像给成员条/选择器用） */
  const boardRoster = $derived(
    wb.agents.map((a) => ({
      id: a.id,
      label: managers.agents.labelOf(a.id),
      avatar: a.avatar,
      avatarSpec: a.avatarSpec ?? null,
    })),
  );

  /*
   * ⭐ **agent 名单变了**（2026-12-07）—— agent 通过工具建 / 改 / 移了伙伴。
   *
   * 两件事一起做：重扫名单（左栏 / 伙伴页） + 预热（新人的 host 要建起来，
   * 不然发信给它会被泵报「没有这个 agent」）。
   *
   * ⚠️ 注册必须在 `wireDomainChanges()` **之前**（订阅之前表里就得有这一行）。
   * ⚠️ 这里不复用启动那条 `prewarmAll()` 的时机，而是**跟着事件走** ——
   * 启动只发生一次，而「agent 半路建了个人」是之后任何时候都会发生的。
   */
  registerDomainHandler("agents", () => {
    void wb.loadAgents().then(() => wb.prewarmAll());
  });
  /**
   * ⭐ **平台 managers 的唯一装配点**（#1366）—— 全 App 只调这一次。
   *
   * ## ⚠️ 这行从 2026-11-10 起一直是**缺的**
   *
   * `managers.svelte.ts` 的注释写着「在 `App.svelte` 里调一次」、
   * `ManagersPanel` 的注释写着「由 `App.svelte` 在根上创建一次」——
   * **两处都在描述一个从没发生过的调用**。全仓 `initManagers` 零调用点。
   *
   * 症状不是崩，是**静默变空**：`TodoDrawer` 拉候选时 `getManagers()` 抛，
   * `catch` 吞成 `console.error` ⇒ `realAgentIds` 永远是 `[]` ⇒ 归属下拉
   * 只剩「未指派 / 我」两项，选不到任何 agent。
   *
   * ## 为什么在**这里**（`const wb` 紧后面）
   *
   * ① 子组件（`TodoDrawer` 等）都在下面的模板里，**先 init 再渲染**，顺序天然对；
   * ② `buildManagers` 里存的是 `() => wb.profiles` 这种**闭包**，不是快照 ——
   *    所以此刻 `profiles` 还是空数组也没关系，之后 `loadAgents()` 填上就自动跟上。
   *
   * ⚠️ 调用已提到 `const wb` 紧后面（`const managers = initManagers(wb)`）—— #1749。
   */
  /*
   * ⭐ **把「摆到右栏」这件事交给 workbench**（2026-11-25）。
   *
   * `documentStore.show()`（工具卡「打开文档」、右栏「打开…」）拿到 core 给的
   * `original` / `editing` 后，需要有人开 tab —— 而 tab 属于 workbench 域。
   *
   * ⚠️ 为什么是注入而不是 `documentStore` 直接 import workbench store：
   *   `wb` 是这里 `createWorkbenchStore()` 造出来的实例（测试可造两份），
   *   模块级 import 拿不到“当前这一份”。见 `store.svelte.ts` 那段说明。
   */
  documentStore.bindDockOpener((path, editing) => wb.openDoc(path, editing));

  /*
   * ⭐ **右栏验收钩子**（2026-11-25）。
   *
   * ## 为什么需要
   *
   * 「多开 / 切 tab / 关 tab」只能**点着看**才验得到，而快通道（浏览器）里
   * 没有任何入口能触发 `legion_show` —— mock 的 agent 是假的，不会调工具。
   * 有这个钩子之后：`__legionOpenDoc("/tmp/a.pdf")` 就等于 agent 展了一份。
   *
   * ## ⚠️ `import.meta.env.DEV` 在这里的用途是**构建期裁剪**，不是判运行环境
   *
   * 项目纪律是「判是不是 dev 要问 Rust 的 `buildInfo`」（见 `main.ts` 那段）——
   * 那条针对的是**运行时行为分岔**（登录门、错误文案）。这里要的是
   * 「这行代码**要不要进打包产物**」，只有构建期能回答。
   * release 构建里 `import.meta.env.DEV` 是字面量 `false`，整个 `if` 被 tree-shake 掉。
   */
  if (import.meta.env.DEV) {
    (globalThis as unknown as Record<string, unknown>).__legionOpenDoc = (
      path: string,
      editing: string | null = null,
    ) => wb.openDoc(path, editing);
  }
  /**
   * ⭐ **伙伴置顶**（issue #527）—— 侧栏顺序的唯一来源。
   *
   * ⚠️ 排序只在这里做一次，**不在 `wb.agents` 上改**：
   * 设置里的「伙伴」列表要的仍然是字母序（那里是管理视图，不是常用列表）。
   * 两个消费者两个顺序 ⇒ 各取所需，源头只有一份数据。
   */
  const pinnedAgents = getPinnedAgents();
  /**
   * ⭐ **总管**（issue #1111）：左栏皇冠 + 启动默认选中。
   *
   * ⚠️ 它是**另一条异步源**（`orgGet`），跟 `loadAgents` 并发不串行 ——
   * 但「选谁」要在两者都到齐之后才能定，所以 onMount 里是先 `await chief.load()`
   * 再 `loadAgents(chief.id)`。理由见那段的注释。
   */
  const chief = getChiefStore();
  /**
   * 总管位指错人的提示（`null` = 没指错）。
   *
   * ⚠️ 只用 `stale`，**不用 `!chief.id`** —— 后者会把 `vacant`
   * （正常状态）当成「要报警」。理由见 `chief.svelte.ts` 的三态说明。
   */
  const chiefStale = $derived(chief.stale);

  /**
   * ⭐ **点皇冠 = 把总协调转给他**（issue #1111；**只能转移，不能取消** —— 煊 2026-11-28）
   *
   * > 这个 总协调 皇冠 我们改成 无法取消 只能转移。
   *
   * ## 「取消」这条路是结构性消失的，不是被 if 挡住的
   *
   * 因为 #1170 之后**总协调根本不在伙伴列表里** —— 他独占「总协调」那一组。
   * 于是伙伴列表里每一行的皇冠，点击对象的语义天然只有一种：**「换他当」**。
   * 没有一个「取消」按钮藏在某处，也没有一条 `setChief(null)` 的调用点。
   *
   * ⚠️ 这跟原来那个 `toggleChief` 的区别是本质的：
   * 旧版靠**判断**（`isChief(id) ? null : id`）决定这一下是设还是清，
   * 那么「点错一下就把组织搞成 vacant」永远是个可达状态。
   * 判据：**机制 > 纪律** —— 让那条路径不存在，比写个 if 拦住它可靠。
   *
   * ## ⚠️ 幂等保护不是功能，是兜底
   *
   * 万一两个 IPC 快照之间有窗口、总管那一刻还留在列表里（毫秒级），
   * 点他自己的皇冠 => `setChief(他自己)` —— 幂等，不会把组织清空。
   * 不靠它做正确性，只靠它**不制造错误状态**。
   *
   * ## 后端仍然能清（故意保留）
   *
   * `orgSetChief(null)` 和 `org.toml` 手改仍然是通的 —— 那是后端能力，
   * 也是出问题时唯一的人工逃生口。**界面不提供入口 ≠ 能力不存在**。
   * 新建 agent 时「没总管就顶上」那条钩子（阶段一）也照旧。
   *
   * ## ⚠️ 失败只能靠 `chief.error` 上屏
   *
   * 全仓没有 toast 机制（`AccountSection.svelte:75` 写着）。
   * 所以 store 里那个 `error` 必须被真的画出来，否则就是「点了没反应」。
   */
  async function transferChief(agentId: string): Promise<void> {
    try {
      await chief.setChief(agentId);
    } catch {
      /* 已经存进 `chief.error`，界面会显示 —— 这里不再重复处理 */
    }
  }
  /** 外观设置 —— 侧栏忙碌环要不要转，听这里那个「头像动画」开关（见「忙碌环」那段注释） */
  const prefs = getAvatarPrefs();
  /**
   * ⭐ **侧栏那道环的第二路输入**（issue #972）
   *
   * 「一轮跑完了，但 `background: true` 起的那个 bash 还活着」—— agent 其实
   * 还在干活，可 `isBusy(turn)` 已经是 false 了。这个 store 每 5 秒拉一次
   * **全部 agent** 的活任务（`agent: null`），喂给 `isRingBusy`。
   *
   * ⚠️ 为什么单独一条轮询、不动 `processes` 那个 store：
   *   那个的 `agentId` 绑在当前会话上，归 t2，且面板要 1 秒 + tail。
   *   完整理由见 `$lib/avatar/background-ring.svelte.ts` 的头注释。
   */
  const bgRings = createBackgroundRings();
  /**
   * ⭐ **不靠 chatStore 也知道谁在跑**（issue #1109）。
   *
   * 侧栏那道环的第三个输入：`chatStore` 对**从没打开过**的 agent 不收事件
   * （`chatStore.svelte.ts:305` 的早退），而传呼中心叫醒的正是这种 agent。
   * 这条路自己订 `agent:stream`、**只读类型不读正文**，给环一个「它在跑」。
   *
   * 完整理由见 `$lib/avatar/live-agents.ts` 的文件头。
   */
  const liveAgents = createLiveAgents();
  const mailFlight = createMailFlightStore();
  // 收件人映射要用当前 agent 列表：加载 / 增删都自动跟上（左栏行的 data 钩子同源）。
  $effect(() => {
    mailFlight.setKnownIds(wb.agents.map((a) => a.id));
  });
  /**
   * ⭐ **当前总协调这个人**（`null` = 没有 / 还没读到 / 指向一个已经不在了的人）。
   *
   * 只从 `wb.agents` 里取 —— `chief.id` 是后端**跟 `profiles/` 对过**之后的
   * 「有效 id」，但前端这份 `agents` 是另一次 IPC 的快照，两个快照之间有窗口。
   *
   * 取不到就当没有：让 `chiefAgent` 为 `null`、那个分组整体不渲染。
   * **不要** 拿一个可能不存在的 id 硬画一行 —— 那会是点了没反应的幽灵行（#527 同款）。
   */
  const chiefAgent = $derived(
    chief.id === null ? null : (wb.agents.find((a) => a.id === chief.id) ?? null),
  );

  /**
   * ⭐⭐ **伙伴列表 = 所有伙伴 − 总协调**（issue #1170，煊 2026-11-28）
   *
   * > 左侧伙伴上面再开一个分组…… 谁是总管谁进去，然后脱离伙伴列表，
   * > 就不用担心排序了。
   *
   * ## 这不是「多加一条判断」，是**把冲突从结构上消掉**
   *
   * #1150 落地时留过一条遗留：「置顶优先」和「默认选中」是两件事 ——
   * 因为总协调**站在列表里**，就必然要回答「他跟置顶谁先」。
   * 他不在列表里之后，这个问题不存在了：没有第一名，就没有争第一名。
   *
   * ## ⚠️ 这里动了 `orderAgents` 的一条旧基线，但不是坏事
   *
   * `orderAgents` 在「一个都没置顶」时原样返回**同一个数组引用**（#527 判据 3）。
   * 上游先 `filter` 过 ⇒ 引用一定变了。那条基线的用意是
   * 「不置顶时顺序跟原来完全一致」——**说的是顺序，不是引用**。顺序仍然一致。
   * `orderAgents` 自己的单测还在用引用相等做断言，别以为这边把它弄坏了。
   */
  const partnerAgents = $derived(
    chiefAgent ? wb.agents.filter((a) => a.id !== chiefAgent.id) : wb.agents,
  );
  const orderedAgents = $derived(orderAgents(partnerAgents, pinnedAgents.value));
  /**
   * 有置顶、且不是全部都置顶 ⇒ 才值得画那条分界。
   *
   * ⚠️ 前半句从 `pinnedAgents.value.length > 0` 改成「**列表里**真的有置顶项」：
   * 置顶记录可以有、列表里却没有 —— 两条途径都会造成这种局面：
   * ① 悬空 id（人删了，按 #527 方案 B 跳过不渲染）
   * ② 总协调被抽出去（#1170），而他还是置顶的
   * 拿「记录里有几条」判会在这两种情况下说「该画缝」，但缝根本画不出来。
   */
  const showPinDivider = $derived(
    orderedAgents.some((a) => pinnedAgents.isPinned(a.id)) &&
      orderedAgents.some((a) => !pinnedAgents.isPinned(a.id)),
  );
  const usage = getUsageStore();
  const bus = getBus();

  /** 当前会话（`agent` 可能为 null —— profiles 目录可以是空的） */
  const view = $derived(wb.view);

  /* ══════════════════════════════════════════
     ⭐⭐ 响应式档位（v18）—— 「窄屏降级」的唯一判据点

     ## 判据只能读 `window.innerWidth`

     `columns.ts` 里 `tierOfWindow` 上面那段写了为什么：拿 stage 宽判档会成环
     （stage 里含左栏，而左栏宽由档位决定）—— 实测 600px 窗口反复横跳。

     ## 为什么要「带记忆」而不是纯查表

     `nextTierOfWindow(prev, w)` 有 ±8px 死区。窗口停在门槛上时，
     纯查表会让右栏在「一栏 ↔ 抽屉」之间反复跳（浮层会闪）。

     ## 初值 `null` = 「还不知道」

     `0` = 还没量到（SSR / 首帧）。此时按「大档」画 —— 第一帧不会闪成窄屏。
     ⚠️ 但**不能据此替用户收起右栏**（`shouldCollapseOnTierChange(null, …)` = false）：
        还不知用户是怎么过来的。
     ══════════════════════════════════════════ */
  let winW = $state(0);
  let tier = $state<Tier | null>(null);
  let prevTier = $state<Tier | null>(null);

  $effect(() => {
    const update = () => {
      winW = window.innerWidth;
    };
    update();
    window.addEventListener("resize", update);
    return () => window.removeEventListener("resize", update);
  });

  $effect(() => {
    const w = winW;
    if (w <= 0) return; // 还没量到，别下结论
    const prev = untrack(() => tier);
    const next = nextTierOfWindow(prev, w);
    if (next !== prev) tier = next;
  });

  /** 渲染用档位：还没量到时按「大档」（那是不惊扰人的默认） */
  const activeTier = $derived<Tier>(tier ?? (winW > 0 ? tierOfWindow(winW) : "large"));

  /** 右栏画法：大档 = 内联一栏，中/小档 = 浮层抽屉 */
  const dockMode = $derived(dockPresentation(activeTier));

  /**
   * 抽屉宽度（只在抽屉形态生效）：中档 90%（留一条缝看得见聊天），小档全宽。
   *
   * ⚠️ 用百分比不用固定 px：固宽 420 在 644 的区里占 65%、759 里占 55%
   * —— 同一档内占比漂 10 个百分点（v18 预演台实测）。
   */
  const overlayWidth = $derived(activeTier === "small" ? "100%" : "90%");

  /**
   * **从大档掉下来那一刻替用户收起右栏**（v18 拍板）。
   *
   * 判据：**抽屉是「用户要的」，不是「默认给的」** —— 窗口一进中档就把抽屉
   * 撑在聊天上，用户还没点任何东西就丢了半屏（煊 2026-11-10 验收时纠正）。
   *
   * 「只在大→中小那一瞬」的理由见 `shouldCollapseOnTierChange` 的表格。
   */
  /**
   * **右栏在什么情况下要替用户开 / 收** —— 三种原因，三种判据：
   *
   * | 何时 | 判据 |
   * |---|---|
   * | 偏好刚读到（启动后一次） | `paneActionOnPrefLoaded()` —— 用户想要开吗？这个档位允许吗？ |
   * | 大档掉下来 | `shouldCollapseOnTierChange()` —— 空间没了 |
   * | 其余时候 | **不动** —— 自动展开（`openDoc` 等）是 store 的事 |
   *
   * ## ⚠️ 为什么需要 `panePrefApplied` 这个标志（#1291）
   *
   * 偏好是 **异步读盘**（`wb.loadPanePref()`），比首帧 effect 晚。
   * 写成「只在 `prev === null` 那一帧应用偏好」的话：偏好回来时 `prev` 已经
   * 不是 `null` 了（首帧已经跑过），**那一支永远不会执行** ——
   * 结果是「用户设了展开、重启后还是不展开」，且所有单测全绿（单测只测纯函数）。
   *
   * 所以分开两条轴：`pref.ready`（数据到了没）与 `prevTier`（窗口档位怎么变的）。
   * ⚠️ 偏好没读到之前**什么都不做**（保持默认收起），不能拿未读到的默认值当真值。
   */
  /** 偏好是否已经应用过一次 —— 见上面那段「为什么要这个标志」 */
  let panePrefApplied = false;

  $effect(() => {
    const next = activeTier;
    const pref = wb.panePref; // 依赖：`wantOpen` / `ready` 变了都要重跑
    const prev = untrack(() => prevTier);
    const collapsed = untrack(() => view.collapsed);
    const applied = untrack(() => panePrefApplied);

    if (!pref.ready) return; // 偏好还没读到：保持默认（收起），不下结论

    if (!applied) {
      panePrefApplied = true;
      const action = paneActionOnPrefLoaded(next, collapsed, pref.wantOpen);
      /*
       * ⚠️ 直接调 `wb.setPaneOpen()`，**不发 `workbench/toggle` 事件**：
       *    ① 幂等（重复跑不会把「关」翻成「开」）
       *    ② 启动那一瞬 `wireEvents()` 还没装（它在 `onMount` 里、`await loadAgents()` 之后）
       *       —— 发事件会被静默丢掉。真机验过：748 窗口启动后抽屉仍然是展开的。
       */
      if (action === "open") wb.setPaneOpen(true);
      else if (action === "close") wb.setPaneOpen(false);
      prevTier = next;
      return;
    }

    if (shouldCollapseOnTierChange(prev, next, collapsed)) {
      wb.setPaneOpen(false);
    }
    if (prev !== next) prevTier = next;
  });

  /**
   * 设置面板落在哪一节。
   *
   * ⚠️ 默认 `account`（2026-11-17 反转过一次）：
   *    余额 / 额度是最常看的东西，而「改界面」是低频动作。
   *    历史备注：2026-10-18 曾经反过来（默认 appearance），别按老印象改回去。
   */
  let settingsSection = $state<"account" | "appearance" | "tools" | "partners">("account");

  /** toast（给 `wireEvents` 的 `say` 用 —— 工作台代用户说话时提示） */
  let toast = $state("");
  let toastTimer: ReturnType<typeof setTimeout> | null = null;
  function say(msg: string) {
    toast = msg;
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => (toast = ""), 2400);
  }

  /* ══════════════════════════════════════════
     ⭐ 系统导航 —— **只留两项**（煊 2026-11-11）
     ══════════════════════════════════════════ */

  /**
   * 煊：「系统那边我们只留 我的待办 mcp 这两个其他的都不接 注释掉。」
   *
   * 为什么注释掉而不是删：那四项（我的日程 / 资料库 / 定时任务 / Skills）
   * 界面迟早要做，删了下次还得想一遍「原来有哪些」。

   * ⚠️ `items` 非空 = 可折叠展开。系统导航这两个都还没有子项，先留空数组。
   */
  const navMain = $derived.by(() => [
    {
      // ⭐ **id 就是路由键** —— `shell.selectNav(id)` 和 `moduleFor(id)` 都靠它
      //
      // ⚠️ 以前这里只有 title，没有 id ⇒ 点下去无处可去（#sidebar 入口断了）。
      //    title 是**给人看的**（会随语言变），id 是**给路由用的**（永不变）。
      id: "todo" as const,
      title: t().nav.todo,
      icon: ListChecks,
      items: [] as { title: string }[],
    },
    // ---- 以下三项暂不接（2026-11-11 煊定）----
    // { title: "我的日程", icon: CalendarDays, items: [{ title: "日视图" }, { title: "周视图" }] },
    // { title: "资料库",     icon: Library,    items: [] },
    //
    // ⭐ **闹钟 2026-12-08 接上了**（原先也在这批注释里）。
    //    面板（`lib/schedule/SchedulePanel.svelte`）**自己**从 `scheduleStore` 取数据 ——
    //    `platform/registry.ts` 那里一个 prop 都不传，是故意的：面板里有三条数据路
    //    （外层给 board ／ 真机走 store ／ `npm run dev` 走 mock），外层不用管。
    //    ⚠️ 这条一旦挂上，`platform/registry.ts` 里就必须有对应登记，
    //       否则 `moduleFor` 返回 null ⇒ 点了没反应（主区退回 stage）。
    {
      id: "schedule" as const,
      title: t().nav.schedule,
      icon: Clock,
      items: [] as { title: string }[],
    },
    {
      // ⭐ 「你的消息」（#1467）—— 用户通知中心，轻量卡片列表。
      //    面板自己从 messagesStore 取数据，registry 里已登记，点开即用。
      id: "messages" as const,
      title: t().nav.messages,
      icon: Mail,
      items: [] as { title: string }[],
    },
    { id: "mcp" as const, title: t().nav.mcp, icon: Plug, items: [] as { title: string }[] },
    // { title: "Skills",     icon: Sparkles,   items: [] },
  ]);

  /* ══════════════════════════════════════════
     聊天：加载历史
     ══════════════════════════════════════════ */

  const INITIAL_TURNS = 10;
  const OLDER_TURNS = 10;

  /** 加载更老的聊天记录（ChatView 滚到顶端时调）—— 返回插入了几条 */
  async function loadOlder(): Promise<{ inserted: number } | null> {
    const agentId = chat.agentId;
    const cursor = chat.oldestCursor;
    if (!agentId || cursor === undefined || !chat.hasOlder) return null;

    const turns = await ipc.call("agentGetRecentTurns", {
      agentId,
      limit: OLDER_TURNS,
      beforeSeq: cursor,
    });
    if (turns.length === 0) {
      chat.prepend(agentId, [], { hasOlder: false });
      return null;
    }
    const older = turnsToChatMessages([...turns].reverse());
    chat.prepend(agentId, older, {
      oldestCursor: turns[turns.length - 1].cursor,
      hasOlder: turns.length >= OLDER_TURNS,
    });
    return { inserted: older.length };
  }

  async function loadMessages(agentId: string) {
    chat.setAgent(agentId);
    // ⭐ 「点开就消」红点（煊 2026-11-12 拍板）—— 这里是切会话的**唯一入口**
    //    （初次 onMount 也走这里），所以不会漏掉哪次切换。
    murmur.setCurrent(agentId);

    // 已有半截在流 ⇒ 保内存态，不拉库覆盖
    if (chat.isHydrated(agentId) && chat.hasLiveStream(agentId)) return;

    const isReset = chat.isHydrated(agentId);
    const turns = await ipc.call("agentGetRecentTurns", { agentId, limit: INITIAL_TURNS });
    const msgs = turnsToChatMessages([...turns].reverse());

    const meta = {
      oldestCursor: turns.length > 0 ? turns[turns.length - 1].cursor : undefined,
      hasOlder: turns.length >= INITIAL_TURNS,
    };
    if (isReset) chat.loadFresh(agentId, msgs, meta);
    else chat.load(agentId, msgs, meta);
  }

  /* ══════════════════════════════════════════
     装配（不是业务逻辑 —— 这层只管 store / 订阅的接线）
     仍未挂上的东西只看**文件头那张表**，别在这里再列一遍（两个位置写状态 = 必然变谎）
     ══════════════════════════════════════════ */

  let unwire: (() => void) | null = null;
  /** `domain:changed` 的取消订阅句柄（见 ②.5 那段注释） */
  let unwireChanges: (() => void) | null = null;
  /** `doc:show` 的取消订阅句柄（agent 展示文档 ⇒ 右栏打开） */
  let unwireDoc: (() => void) | null = null;
  /** `browser:open` 的取消订阅句柄（agent 开浏览器 ⇒ 右栏亮投屏） */
  let unwireBrowser: (() => void) | null = null;
  /** agent 把浏览器关了 → 销投屏 tab（`browser:closed`）。跟上面那条是一对。 */
  let unwireBrowserClosed: (() => void) | null = null;
  /** MCP App 种子：对话里一次成功的入口工具调用 ⇒ 右栏打开并把真 args/result 推给 App */
  let unwireMcpSeed: (() => void) | null = null;

  /*
   * ⭐⭐ **`chat.agentId` 跟随 `wb.view.agent`**（issue #886 的根因修复）
   *
   * ## 这个 bug 的形状
   *
   * 「当前伙伴」存在**两个地方**，而只有一个地方会被更新：
   *
   * | 状态 | 谁写它 | 决定什么 |
   * |---|---|---|
   * | `wb.view.agent`（← `activeAgentId`） | `workbench/store.svelte.ts:152` 的自动选中、`selectAgent()` | 侧栏高亮、右栏、上报平台 |
   * | `chat.agentId` | **只有** `loadMessages()`（`:357`）| 消息投递（`chatStore:434` 没它就 return） |
   *
   * 修之前，`loadMessages()` 只有两条调用路：启动链（`:504`）和点侧栏（`wire.ts`）。
   * **创建 agent 两条都不走** ⇒ 建完第一个 agent 后 `chat.agentId` 永远是空，
   * 用户打的字在 `chatStore:437` 被 `console.error` 后丢弃，界面零反馈。
   *
   * 真事（#886）：一位全新安装的用户付完钱，发消息界面上什么都没发生，
   * 服务端当天**收到 0 次对话请求**。
   *
   * ## 为什么是「跟随器」而不是「在 `doCreate()` 里补一行」
   *
   * 补一行只修「创建」这个入口。而本 bug 的形状是**两个真相源会劈叉** ——
   * 以后任何新加的「改 `activeAgentId` 的路径」都会再劈一次。
   * 这里把判据写成不变量：**只要 `wb.view.agent` 有值且跟 `chat.agentId` 不一致，就补齐。**
   * 判据本体抽成了纯函数 `agentToSyncChat()`（`$lib/chat/follow-view-agent.ts`）——
   * 那边有真值表穷举，这里只剩下接线。
   *
   * ## ⚠️ `bootFinished` 挡的是什么
   *
   * 启动链自己有顺序（`loadAgents` → 接线 → 拉历史）。effect 在 mount 后就会跑，
   * 那时启动链还在 `await`，抢进去会打乱顺序。所以等它跑完再放行。
   *
   * ⚠️ **early return 那条路也必须置 true** —— 那恰恰是本 bug 的主体场景。
   */
  let bootFinished = $state(false);

  $effect(() => {
    if (!bootFinished) return;
    /*
     * ⚠️ `chat.agentId` 必须 `untrack` 读 —— `loadMessages()` 第一行就 `chat.setAgent()`
     *    ⇒ 若把它当依赖，设完又触发本 effect 一轮（第二次会 early return，但白跑）。
     *    依赖只留 `view.agent?.id`：**只有「当前伙伴变了」才重跑**。
     *
     * 判据本体在 `agentToSyncChat()`（纯函数，真值表在它自己的测试里穷举）。
     */
    const target = agentToSyncChat(view.agent?.id, untrack(() => chat.agentId));
    if (!target) return;
    untrack(() => void loadMessages(target));
  });

  /*
   * ⭐ **用户在场感知**（issue #155）—— 全 app 一个 store 实例
   * （设置页的通用节读的是**同一份**，见 `getUserPresenceStore` 的单例注释）。
   */
  const presence = getUserPresenceStore();

  /*
   * ⭐ 工作签名（2026-12-26）—— 同一个 store 实例，菜单和弹窗读的是同一份。
   * 启动拉一次（失败就停在「没签名 + 内置六条」，界面不报错）。
   */
  const signature = getWorkSignatureStore();
  let signatureDialogOpen = $state(false);
  onMount(() => {
    void signature.load();
  });

  /*
   * ⚠️ **独立一个 `onMount`**，不并进下面那个 giant 的。
   *
   * 下面那个有 `if (!first) return` 这类早退路径（全新安装走不到后面几步）——
   * #886 踩过：旁路的东西被主路径的早退拦住，于是「点了没反应、也不报错」。
   * 在场感知跟「有没有伙伴」「登录没登录」**完全无关**，
   * 它只关心 DOM 事件 —— 必须无条件挂上。
   *
   * ⚠️ 返回值是清理函数（解绑监听 + 停轮询），Svelte 会自动在卸载时调。
   */
  onMount(() => presence.bind());
  /** 部门白板（#1749）：启动拉一次部门清单（侧栏那组的数据源）。 */
  onMount(() => {
    void boardStore.loadSections();
  });

  /**
   * ⭐ **埋点接线**（issue #1292）—— 又一个**独立 `onMount`**，理由同上面 `presence`：
   * 下面那个 giant `onMount` 有 `if (!first) return` 早退路径（全新安装走不到后面），
   * 而「今天有没有人打开过这个应用」跟**有没有 agent 完全无关**。
   * 挂进 giant 里就会漏掉「装上但一个伙伴都没建」的那批用户 —— 而那批人恰好是
   * 漏斗最该看的人。
   *
   * ## ⚠️ 为什么只在这里挂（不在 `main.ts`）
   *
   * `main.ts` 一个进程里会选三种入口之一：`Root`（登录门）/ `App` / `ViewerApp`（外部
   * 浏览器窗口）。**只有 `App` 是主界面** —— 把 viewer 窗口也算一次启动会虚增 DAU。
   *
   * ## ⚠️ 返回的是卸载函数
   *
   * 退出登录 / HMR 会真卸载本组件 ⇒ 要解钩子、退订总线、报一条 `app_closed`
   *（`installTelemetry` 内部处理，这里不用管）。
   */
  onMount(() => installTelemetry(bus));

  /**
   * ⭐ 反馈待发队列的**开机补发**（#1557 → #1234）。
   *
   * 反馈是唯一「不可丢」的上报口：断网 / 5xx 时已经落盘进 localStorage 队列，
   * 下次启动补上（同一个 `clientId`，服务端幂等）。没有定时器 —— 不是实时通道。
   *
   * ⚠️ 失败不报：补发静默（队列还在）；失败自会被下一次提交或下次开机重试。
   */
  onMount(() => {
    void flushFeedbackQueue().catch(() => {});
  });

  /**
   * ⭐ 「你的消息」卡片「前往」——选中发信 agent + 回聊天（跟点侧栏伙伴同一条路）。
   * 独立 onMount：跟有没有 agent 无关，事件来了就接。
   */
  onMount(() =>
    bus.on("messages/goto-agent", ({ agentId }) => {
      bus.emit({ type: "agent/select", agentId });
      shell.selectNav("");
    }),
  );

  /**
   * ⭐ 点了系统通知跳到对应 agent（2026-12-21）—— 跟「你的消息·前往」同一条路。
   * Rust 侧通知点击回调 emit `notification:goto-agent`（payload = agentId），这里接住。
   * 用 ipc.listen（不是 bus）—— 它来自 Tauri 事件流，不是前端领域事件。
   */
  onMount(() => {
    let disposed = false;
    let off: (() => void) | undefined;
    void ipc.listen("notification:goto-agent", (agentId) => {
      if (disposed || !agentId) return;
      bus.emit({ type: "agent/select", agentId });
      shell.selectNav("");
    }).then((unlisten) => {
      if (disposed) unlisten();
      else off = unlisten;
    });
    return () => {
      disposed = true;
      off?.();
    };
  });

  /**
   * ⭐ **`legion://` 深链**（2026-12-22）—— 把 Rust `DeepLinkQueue` 里的 URL 取出来逐条路由。
   *
   * 现在只认一种：`legion://mcp/install?...` → 切到 MCP hub + 打开安装对话框**预填**。
   *
   * ⚠️ **只预填，不自动安装** —— 链接任何网页都能发，stdio 安装会执行命令；
   * 提交按钮在用户手里（`openInstallFromLink` 只设 `installTarget`）。
   * ⚠️ 认不出的 URL（`legion://ask` 之类）静默忽略。
   */
  async function drainDeepLinks(): Promise<void> {
    let urls: string[];
    try {
      urls = await ipc.call("deepLinkTake", {});
    } catch (e) {
      console.warn("[deeplink] 取深链队列失败", e);
      return;
    }
    for (const raw of urls) {
      const action = parseDeepLink(raw);
      if (!action) continue;
      if (action.kind === "mcp-install") {
        shell.closeSettings();
        shell.selectNav("mcp");
        mcpStore.openInstallFromLink(action.draft);
      }
    }
  }

  /**
   * ⭐ 接 `legion://` 深链（2026-12-22）。
   *
   * ⚠️ **先 `listen` 成功再取队列**：中间到的 URL 留在队列里，下一次 drain 取走
   * （Rust 侧 drain-once，不丢不重）。冷启动那条 URL 就在第一次 drain 里。
   */
  onMount(() => {
    let disposed = false;
    let off: (() => void) | undefined;
    void ipc.listen("deeplink:changed", () => {
      if (!disposed) void drainDeepLinks();
    }).then((unlisten) => {
      if (disposed) {
        unlisten();
        return;
      }
      off = unlisten;
      void drainDeepLinks();
    });
    return () => {
      disposed = true;
      off?.();
    };
  });

  /**
   * 侧栏数字徽标要有数：启动加载一次「你的消息」（幂等，面板 onMount 还会再刷），
   * 并注册窗口 focus / 重新可见 / 定时的后台轮询 —— 没有真事件通道时靠它让红点
   * 在新消息到来后能亮起来（只刷 unreadCount，不碰面板 items 快照）。
   */
  onMount(() => {
    messagesStore.ensureLoaded();
    return messagesStore.startUnreadWatcher();
  });

  /**
   * 侧栏头部卡片上那个版本号（#1158）。
   *
   * ⚠️ **mock 模式（浏览器快通道）不显示**：那边 `getVersion` 返回的是
   *    `mock-adapter.ts` 故意写死的 `0.0.0-mock`。摆在产品名旁边，
   *    等于让看的人以为真版本叫这个。
   * ⚠️ 拿不到 / 报错就保持 `null`、**不渲染** —— 别用 `…` 占位，
   *    一个省略号在 11px 里比没有更像 bug。
   * ⚠️ 真版本只有一条路：`ipc.call("getVersion")` → Rust
   *    `env!("CARGO_PKG_VERSION")`。老的 `__APP_VERSION__`（vite 注入）
   *    从 #285 起恒为 undefined，别回去捡。
   */
  let appVersion = $state<string | null>(null);
  onMount(async () => {
    if (window.__IPC_MODE__ === "mock") return;
    try {
      appVersion = await ipc.call("getVersion", {});
    } catch {
      appVersion = null;
    }
  });

  /**
   * 菜单里那一项的文案 —— 三个状态，**文字自己说明情况**。
   *
   * ⚠️ 文案和红点**不是一回事**，两处都要：
   *
   * | 场景 | 文案 | 红点 |
   * |---|---|---|
   * | 本次会话刚发现新版 | 「发现新版本 0.6.6」 | 亮 |
   * | 用户点过「以后再说」 | 变回「检查更新」 | **仍然亮** |
   *
   * 第二行就是只看相位会漏掉的那一半 —— 详情见 `model.ts` 的 `hasPendingUpdate()`。
   */
  const updateMenuLabel = $derived.by(() => {
    const u = t().update;
    const s = updater.state;
    if (s.phase === "checking") return u.checkMenuChecking;
    if (s.phase === "available") return u.checkMenuAvailable(s.version);
    if (s.phase === "downloaded") return u.checkMenuAvailable(s.version);
    return u.checkMenu;
  });

  /**
   * 自动检查的**心跳** —— 启动后是一次性首查（延迟 8 秒），之后每 5 分钟 tick 一次。
   *
   * 真正的网络请求由 `shouldAutoCheck` 把关，**最多 30 分钟一次**；
   * 没到点的那几个 tick 只读一下 `localStorage`。
   *
   * 两层间隔为什么不一样（tick 必须短于检查间隔）写在 `model.ts` 的
   * `HEARTBEAT_INTERVAL_MS` 注释里 —— 写相等会把实际间隔静默撑成两倍。
   */
  onMount(() => updater.startAutoCheckLoop());

  /**
   * badge 的 tooltip —— 说清「凭什么」。两句话的差别就是可信度：
   *
   * | 来源 | 文案 | agent 该有多信 |
   * |---|---|---|
   * | 手动（用户自己设的） | 「你设了离开」 | 最高 |
   * | 推断（超时） | 「你已离开 X」 | 一般 |
   */
  function presenceTooltip(): string {
    const s0 = t().settings;
    const v = presence.view;
    if (v.manual) return s0.presenceBadgeAwayManual;
    const secs = v.idleSecs ?? 0;
    const { value, unit } = formatDuration(secs);
    const dur =
      unit === "m"
        ? s0.presenceIdleMinutes.replace("{n}", String(value))
        : s0.presenceIdleSecondsOnly.replace("{n}", String(value));
    return s0.presenceBadgeAwayIdle.replace("{n}", dur);
  }

  onMount(() => {
    /*
     * ⭐ **热键接线自检**（issue #741）
     *
     * 检查「带键位却没有执行体」的命令，有的话在控制台点名。
     * 它治的就是本次这个 bug：`2288c0a`（App2 转正）把热键接线弄丢了，
     * 而键位在设置里照旧显示 —— 用户按了没反应，**也没有任何报错**。
     *
     * ## ⚠️ 它不能替代 `wiring.test.ts`
     *
     * 本行也在壳里 —— **换壳时同样会丢**。真正的守门人是那个静态扫描测试
     * （不需要任何东西跑起来，CI 就红）。本行只是「跑起来时多一道嘴」。
     *
     * ## 为什么在这里而不是 `HotkeyHost` 里
     *
     * `HotkeyHost` 只能看到它自己那两个。这里能看到全部（`chat.abort` 在 `main.ts`）。
     *
     * ⚠️ 必须同步调，不能丢进下面那个 async IIFE —— 那个第一行 `await wb.loadAgents()`
     * 就可能提前 `return`（扫不到 agent），自检会默默不跑。
     */
    verifyHotkeyWiring();

    /*
     * ⭐ **侧栏环的后台任务轮询**（issue #972）
     *
     * 就起在这里，**不放进下面那个 async IIFE**：那个里面 `loadAgents()`
     * 失败会 `return`，而「谁还有后台任务在跑」跟「扫到几个 agent」无关 ——
     * 没扫到 agent 时环不该转，但轮询本身没理由跟着停。
     */
    bgRings.start();
    /*
     * ⭐ 订阅 `agent:stream`（issue #1109）。
     * 同样起在这个位置：它跟「扫到几个 agent」无关，没扫到也不该停订阅。
     */
    void liveAgents.start();
    /*
     * ⭐ 传呼飞行订阅：跟 liveAgents 同一位置、同理（与扫到几个 agent 无关）。
     * 已知 agent id 用 $effect 持续同步（agent 列表加载 / 增删都会跟上）。
     */
    void mailFlight.start();
    // ⭐ 侧栏底部用量摘要（今日 token / 今日估算）—— 跟 agent 扫盘无关，先拉一次；
    //    之后靠 `domain:changed{usage}` 更新。
    void usage.load();

    void (async () => {
      // ① **先问一句「谁是总管」**（issue #1111，不阻塞启动）
      //
      // ## ⚠️ 为什么要在 `loadAgents()` **之前** await 它
      //
      // 「该选谁」是 `loadAgents` 内部做决定的（那里才知道当前选中的还在不在），
      // 而总管是另一个异步源。两个都到齐才能决定 ⇒ 先拿到总管，再当参数传进去。
      // 代价是启动多一个 IPC 往返（读一个几十行的 toml + 列一下 profiles，微秒级），
      // 换来的是**不存在「先选了别人再跳走」那一瞬**。
      //
      // ⚠️ `chief.load()` 内部吞掉所有异常（永不 reject）——
      //    `org.toml` 坏掉只该导致「默认选第一个」，不该让应用起不来。
      await chief.load();

      // ① 先拿到伙伴（真扫 profiles 目录），再设 agentId
      //
      // ⚠️ 这一步**不**放进 `startupStep`：它是整条链的唯一数据源，
      //    失败后 `wb.view.agent` 必然为空，后面几步做了也没有对象。
      //    所以这里单独处理 —— 报出来 + 明确中止，而不是伪装成
      //    「扫到 0 个 agent」（那是另一件事，下面那条 warn 才是它）。
      try {
        await wb.loadAgents(chief.id);
      } catch (e) {
        console.error("[app2] 扫描 agent 目录失败，启动链中止：", e);
        return;
      }
      // ⚠️ 置顶跟扫目录是**两个独立的异步源**。放在 `loadAgents()` 之后并发出去就行 ——
      //    `orderedAgents` 是 $derived，两边谁先到都会自己重算，不用手动重排。
      void pinnedAgents.load();
      /*
       * ⚠️ 技能快捷入口（`pinnedSkills`）**不在这里载入**（2026-12-03 改 per-agent）。
       * 它是按 agent 分格的，启动这一瞬还不知道要看谁 —— 由 `ChatPane` 的
       * `$effect` 跟着 `agent` 走（见那边的注释）。
       * 那个 store 仍然住 `preferences.json`，跟上面同一份文件。
       */

      // ⭐ **右栏开合偏好**（#1291）。不 await：它只影响「右栏开不开」，
      //    不该挡住首屏（同 `modelsStore.load()` 那条判据）。
      //    ⚠️ 读到之前 `wb.panePref.ready === false`，那个档位 effect 会直接 return
      //    —— 右栏保持默认收起（用户要的），不会拿未读到的默认值当真值。
      void wb.loadPanePref();

      // ⭐ **已安装 MCP server**（阶段 1）—— 工作台目录里那些 MCP App 从它身上发现
      //    （`wb` 的 `catalog` 是 `mcpStore.installed` 的 $derived）。不 await：
      //    目录晚一拍到没关系，别挡住首屏。
      void mcpStore.loadInstalled();

      // ②.5 ⭐ **平台模块的数据变更接线**（Rust → 前端）
      //
      // ## ⚠️⚠️ 这里原来**什么都没有**（2026-11-17 补）
      //
      // `wireDomainChanges()` 在 `92fa69b`（2026-10-21）引入时挂在旧 `App.svelte` 里，
      // 而 `2288c0a`（App2 转正）把整个旧文件删了 —— **这个调用跟着一起没了**，
      // 新 App 里没补。
      //
      // 后果：`domain:changed` 这条跨进程通道**从 2026-11-11 起就是断的**。
      // 它本来要解决的是「agent 通过 tool 改了数据，用户开着的面板看不见」。
      // todo 之所以没暴露出来，是因为 `TodoPanel` 自己在 `onMount` 里刷了一次，
      // 而且用户很少「开着面板、同时 agent 在改」。
      //
      // ## ⚠️ 为什么放在 `if (!first) return` **之前**
      //
      // 它跟「有没有 agent」**无关**（同 #69 那条教训：旁路的东西不该被主路径的早退拦住）。
      // 一个还没有 agent 的新用户，登录后照样需要收到「模型清单变了」。
      //
      // ⚠️ 必须 await —— `listen` 是异步注册的，不 await 可能丢掉最早那几条事件。
      // i18n-exempt: 启动步骤名，只进 console 日志，不是界面文案
      await startupStep("订阅 domain:changed", async () => {
        unwireChanges = await wireDomainChanges();
      });

      // ②.6 ⭐ **预读模型清单**（不 await、不影响首屏）
      //
      // ⚠️ 这一步**不打网络** —— Rust 侧 `list_models` 默认读落盘缓存
      // （`available-models.json`），只有「确实没有」才拉一次。
      // ⇒ 用户点开模型菜单时数据已经在手上了，不用干等一轮网络。
      //
      // ⚠️ 不 await：它是「顺手把数据准备好」，不该挡住首屏可用。
      void modelsStore.load();

      // ③ ⭐ **接线：事件 → 各域**（issue #886 —— 这三步挪到了「有没有 agent」判断**之前**）
      //
      // ## ⚠️⚠️ 为什么要挪
      //
      // 原来它们在 `if (!first) return` **之后**。全新安装（`profiles/` 为空）走不到，
      // 于是这三件事**一件都没发生**：
      //
      // | 没装的 | 后果 |
      // |---|---|
      // | `wireEvents()` | 底下 `agent/select` 等订阅**一个都没注册** ⇒ 点侧栏没反应 |
      // | `chat.connect()` | `agent:stream` 没订阅 ⇒ **回复收不到**（消息发出去也没回声） |
      // | `murmur.connect()` | 侧栏那句「它上次说到哪」永远空 |
      //
      // 而 #886 的受害者正是这条路：他建完 agent 后发消息没投递（`chat.agentId` 空）；
      // 就算只补上 `chat.agentId`，回复也照样收不到 —— 因为流从没订阅。
      //
      // 判据同 `:440` 那条（`wireDomainChanges` 为什么在早退之前）：
      // **旁路的东西不该被主路径的早退拦住。** 这三步跟「有没有伙伴」无关。
      //
      // ⚠️ 同步调用，但它内部会去注册一堆东西 —— 包起来是为了「万一」：
      //    同步抛错在这里同样是未捕获异常（在 async 函数里会被转成 rejected promise）。
      //
      // ⚠️ 下面那串步骤名**只进 console、不上屏**（`startupStep` 拿它拼日志），
      //    所以逐个注 `i18n-exempt`：日志翻译了反而没人看得懂。
      // i18n-exempt: 启动步骤名，只进 console 日志，不是界面文案
      await startupStep("接线事件总线", async () => {
        const runtimes = getWorkbenchRuntimes();
        unwire = wireEvents({
          bus,
          chat,
          wb,
          say,
          runtimes,
          // ⭐ #1668：工作台快照写后端（覆盖、不进对话）。
          // 失败不阻塞 —— setWorkbenchContext 是写状态，不是请求动作。
          setWorkbenchContext: (agentId, text, seq) => {
            void ipc.call("setWorkbenchContext", { agentId, text, seq });
          },
        });
      });

      // ④ 连上并拉历史 —— **三步各自独立**，一个挂了另外两个照跑
      // i18n-exempt: 启动步骤名，只进 console 日志，不是界面文案
      await startupStep("订阅 agent:stream", () => chat.connect());
      // ⭐ **`legion_show` 的最后一公里**（2026-11-23）—— agent 展示一份 HTML，
      //    右栏的「文档」app 就打开它。
      //
      // ⚠️ 这条跟 `agent:stream` **必须分开订**：那条的语义是「这个 agent 在聊天里
      //    跑了什么」，用户没切到它时前端根本不缓存（`chatStore.route` 的早退）。
      //    而「打开右栏看这份」跟聊天页开没开无关 —— 见 `wire.ts` 文件头。
      // i18n-exempt: 启动步骤名，只进 console 日志，不是界面文案
      await startupStep("订阅 doc:show", async () => {
        unwireDoc = await wireDocShow({
          // 用户**现在**在看谁 —— 每次事件现读，不缓存。
          // ⚠️ 用 `view.agent`（= 当前会话）而不是 chat 那边的 `chat.agentId`：
          //    右栏 tab 归属**会话**，跟着 view 走才不会串台。
          currentAgentId: () => wb.view.agent?.id ?? "",
          // ⚠️ 第二个参数是**可写件**（PDF 的副本）—— 原样从事件转达，
          //    这里**不**回退到 `p`：那个回退就是标注写进用户原件。
          // ⭐ 一个动作：新开一格 / 聚焦已有的那格，都由 `wb.openDoc` 决定
          //    （多开之后「哪一份」活在 tab 上，不再有第二条状态）
          openDoc: (p, editing) => {
            wb.openDoc(p, editing);
            // ⭐ 用户**真的看到它了** ⇒ 从待看出队（#1116）。
            //    走到这里说明 `owner === currentAgentId`（判据在 `applyDocShow`），
            //    所以出队用当前会话 id 就对了。
            // ⚠️ 幂等 —— 队列里本来没有它也照样调，不用先查。
            getPendingDocsStore().drop(wb.view.agent?.id ?? "", p);
          },
          // ⭐ **不是当前会话 ⇒ 进待看**（#1116）—— 不抢焦点、不切 tab。
          //    以前这里什么都不做，产物就凭空消失了（见 `wire.ts` 文件头）。
          enqueue: (doc) => getPendingDocsStore().enqueue(doc),
          // ⚠️ 注入时钟而不是在里面 `Date.now()` —— 队列的去重 / 排序要能单测。
          now: () => Date.now(),
        });
      });
      // ⭐ **`legion_browser_ex` 的最后一公里**（A 方案）—— agent 开浏览器，
      //    右栏亮出投屏口，让用户看见它在浏览器里做什么（跟 doc:show 同构）。
      //    跟 chat.connect() 分开订：动作指令跟聊天页开没开无关。
      // i18n-exempt: 启动步骤名，只进 console 日志，不是界面文案
      await startupStep("订阅 browser:open", async () => {
        unwireBrowser = await wireBrowserOpen({
          currentAgentId: () => wb.view.agent?.id ?? "",
          // 同一 app 不堆 tab：已经开着就聚焦（store 判据）。
          openCast: (appId) => wb.openOrFocusApp(appId),
        });
      });
      // ⭐ **`browser:open` 的反向那一半**（煊 2026-12-14「A 才对称」）——
      //    agent 把浏览器真退掉了，就把它的投屏 tab 销掉。不销的话右栏会停在
      //    最后一帧：帧源断流是正常 multipart EOF，`<img>` 不报错，界面没有任何别的线索。
      // i18n-exempt: 启动步骤名，只进 console 日志，不是界面文案
      await startupStep("订阅 browser:closed", async () => {
        unwireBrowserClosed = await wireBrowserClosed({
          // 参数是**事件那个 agent**，不是当前会话 —— 事件自带归属。
          closeCastTab: (agentId) => wb.closeBrowserCastTab(agentId),
        });
      });
      // ⭐ **带真 elements 打开 MCP App**（#1617 阶段 3）—— agent 在对话里调了
      //    App 的入口工具（Excalidraw 的 `create_view`）并且成功了 ⇒ 右栏打开那个 App，
      //    把**那次调用**的 args / result 推给 App（不再拿 `{}` 去调 server）。
      //    ⚠️ 跟 `chat.connect()` 是**两条独立订阅**（同一个 `agent:stream`，
      //       Tauri / MockBus 都支持多订阅者）。必须 await（listen 是异步注册的）。
      // i18n-exempt: 启动步骤名，只进 console 日志，不是界面文案
      await startupStep("订阅 mcp-app 工具调用", async () => {
        unwireMcpSeed = await wireMcpAppSeed({
          // 用户**现在**在看谁（每次现读）—— 跟 `doc:show` 同一个判据
          currentAgentId: () => wb.view.agent?.id ?? "",
          servers: () => mcpStore.installed,
          openApp: (appId) => wb.openOrFocusApp(appId),
          seed: (agentId, appId, s) => {
            getWorkbenchRuntimes().setSeed(agentId, appId, s);
          },
        });
      });
      // ⚠️ 跟 chat.connect() 是两个独立的订阅（Tauri / MockBus 都支持多订阅者）
      // i18n-exempt: 启动步骤名，只进 console 日志，不是界面文案
      await startupStep("订阅 murmur", () => murmur.connect());

      const first = wb.view.agent;
      if (!first) {
        console.warn("[app2] 没有扫到任何 agent —— 跳过聊天初始化");
        // ⚠️ **这条 early return 是 #886 的主体场景**（全新安装 = 0 个 agent）。
        //    必须在这里也放 `chat.agentId` 跟随器进来 —— 否则用户建完第一个
        //    agent 之后，没有任何东西会去补 `chat.agentId`。
        bootFinished = true;
        return;
      }
      chat.setAgent(first.id);

      // ② ⭐ **预创建全部 agent**（issue #443 修回归，2026-11-13）
      //
      // ⚠️ **不 await**（内部已经自己 `void` 了）：五六个 agent × ~300ms
      //    会挡住首屏。建完之后它会自己拉记忆条数（等级要用）。
      //
      // ## ⚠️ 这里原来还有一步「注册 demo MCP server」
      //
      // 2026-11-15 拆掉（煊的决定）；2026-12-19 煊再拍板：**「内置 MCP App」设计废弃** ——
      // MCP App **一定**是外部装进来的 MCP server（`ui://` 资源）。内建能力
      // （`doc-viewer` / `browser-cast`）直接做成平台 app（Svelte 组件），不绕 MCP App。
      // 预研遗留（`legion-core/src/builtin/`、`InProcess` 传输、秒表）已清。
      //
      // ⇒ 连带地，原来那条「注册必须在 prewarm 之前」的顺序硬约束**也一起没了**
      //   （它存在的唯一理由就是 `AgentSpec.workbenches` 在建 agent 那一刻装配）。
      wb.prewarmAll();

      const cur = wb.view.agent;
      // i18n-exempt: 启动步骤名，只进 console 日志，不是界面文案
      if (cur) await startupStep(`拉取 ${cur.id} 的历史`, () => loadMessages(cur.id));

      // ⑤ 回填「它上次说到哪了」—— 侧栏第二行不该一启动就是空的
      //
      // ⚠️ **不 await**：每个 agent 一次 IPC，五六个伙伴就是五六次往返。
      //    侧栏那一行是「顺便看一眼」的东西，不该挡住首屏可用。
      //    回填慢一点无所谓，反正实时 delta 一到就覆盖了。
      void hydrateMurmur();

      // 启动链跑完了 —— 交棒给下面那个 `chat.agentId` 跟随器
      bootFinished = true;
    })();
  });

  /**
   * 给**所有** agent 回填「上次说的最后一句话」（2026-11-12 煊要的）。
   *
   * ## 为什么要回填
   *
   * 实时 murmur 只覆盖「本次进程里跑过的 turn」。应用一重启，`entries` 是空的
   * ⇒ 侧栏所有伙伴的第二行都退回空。而「它上次说了什么」**在库里**，拉一下就有。
   *
   * ## 为什么用 `agentGetMessages` 而不是 `agentGetRecentTurns`
   *
   * `agentGetMessages` 返回的 `TurnBrief` 里有一个 `lastReply` 字段，契约里的原文是：
   *
   * > agent 这一轮的**结论段**（最后一条 assistant 消息的最后一个非空段）
   *
   * 正好就是我们要的「它最后说了什么」—— 不用自己钻进 messages 里
   * 挑 assistant、再挑最后一段正文（那段逻辑很容易挑错：要跳过 tool part、
   * 跳过 thinking、还要处理「这一轮只有工具调用没有正文」）。
   *
   * ## ⚠️ 为什么拉 3 条而不是 1 条
   *
   * 最新那一轮可能是：还在跑 / 被中断 / 只有工具调用没有正文
   * ⇒ `lastReply` 是 `undefined`。只拉 1 条就回填不出东西。
   * 往前往下找第一条有 `lastReply` 的（3 条足够应付绝大多数情况，
   * 真连着三轮都没正文，那这个 agent 本来就没什么好显示的）。
   */
  async function hydrateMurmur() {
    for (const a of wb.agents) {
      try {
        const turns = await ipc.call("agentGetMessages", { agentId: a.id, limit: 3 });
        const last = turns.find((t) => t.lastReply)?.lastReply;
        murmur.hydrate(a.id, last);
      } catch {
        // ⚠️ 静默：拉不到就是「没有」，不该在侧栏显示一个错误。
        //    侧栏那一行回答的是「它说了啥」，不是「库读不出来」。
      }
    }
  }

  $effect(() => () => {
    unwire?.();
    unwireChanges?.();
    unwireDoc?.();
    unwireBrowser?.();
    unwireBrowserClosed?.();
    unwireMcpSeed?.();
    murmur.disconnect();
    // ⚠️ 不起就没得停；起了不停 ⇒ 关窗后还在打 IPC（issue #972）
    bgRings.stop();
    // 同上（issue #1109）：不停就是关窗后还在收事件
    liveAgents.stop();
    mailFlight.stop();
  });

  /* ══════════════════════════════════════════
     人的动作
     ══════════════════════════════════════════ */

  function openSettings(section: typeof settingsSection = "account") {
    settingsSection = section;
    /*
     * ⭐ #1476：设置是覆盖层，**不碰 `activeNav`**。
     * 旧代码这里是 `shell.selectNav("settings")` —— 它把当前平台模块（todo/schedule/mcp）
     * 从路由槽上冲掉，主区掉回聊天。现在开合走独立的 `settingsOpen`，关掉原地不动。
     */
    shell.openSettings();
  }

  /** 点伙伴列表的 `＋` = 直接打开 settings/伙伴（唯一的那一处创建入口） */
  const openPartnerSettings = () => openSettings("partners");

  /**
   * ⭐ 「设置」→ 打开这条 MCP server 的编辑对话框（#1229 ④）—— 伙伴「通信」tab 里
   * 那几行 MCP 通道的「设置」走这里。
   *
   * 四件事都要做（少一件就静默不弹）：
   * - `closeSettings()`：设置是**覆盖层**（#1476），不关的话 MCP 面板虽然切过去了、还被盖着；
   * - `selectNav("mcp")`：`mcp` 是平台模块路由键（`platform/registry.ts`）——
   *   ⚠️ **McpPanel 只在 `activeNav === "mcp"` 时才挂载**，而 InstallDialog 挂在
   *   McpPanel 里（它读 `mcpStore.installTarget` 决定开不开）；
   * - `setView("installed")`：MCP 面板默认落在 `hub`，而这里要的是「已安装」；
   *   `setView("installed")` 自己会重拉一次（store 里写好的）；
   * - `openEdit(server)`：**最后**设 `installTarget` —— 等 McpPanel 挂上，InstallDialog
   *   一挂载就看到非空 target，对话框当场弹出来。
   *
   * ⚠️ 不能只调 `openEdit`：那正是 #798 那个「设了 target 没人渲染它」的坑。
   */
  function openMcpSettings(server: McpServerView) {
    shell.closeSettings();
    shell.selectNav("mcp");
    mcpStore.setView("installed");
    mcpStore.openEdit(server);
  }
</script>

<!--
  ⚠️ 不加 `bind:open` —— 用官方默认逻辑（cookie 持久化）。

  `Ctrl/Cmd+B` **不是** Provider 自带的（2026-11-20 起，issue #741）：
  它改成走命令表（`panel.toggleSidebar`），执行体在 `<HotkeyHost>` 里。
  原来 Provider 自己挂过 `<svelte:window onkeydown>` —— 那是两条路径听同一个键，已删。
-->
      <!--
        ⭐⭐ **伙伴行 / 总协调行 —— 同一个人只画一遍**（issue #1170）

        ## 为什么必须抽成 snippet，而不是给总协调另写一份

        这两行的内容不止是「头像 + 名字」：还有未读环（三条输入）、murmur 及其
        `·N` 跳数、tooltip 全文、isActive、rail 态降级…… 另写一份 = 两份实现，
        下一次改这里的人只会改到一份，然后「总协调那行跟别人长得不一样」。

        ## 三个参数

        | 参数 | 作用 |
        |---|---|
        | `a` | 画谁 |
        | `dividerBefore` | 这一行**上面**要不要画置顶分界缝（#527）|
        | `variant` | 这一行是「伙伴行」还是「总协调行」—— 决定它带什么标记 |

        ## 两种行，各带一种皇冠（煊 2026-11-28）

        | variant | 皇冠 | 置顶 | 位置 |
        |---|---|---|---|
        | `partner` | **动作**：hover 出来，点了 = 换他当总协调 | 有 | `right-7`（让开置顶）|
        | `chief` | **标记**：常驻实心，不可点 | 无 | `right-1`（**最右**，跟置顶同列）|

        同一个形状扛两种语义，跟置顶那套视觉语言一致：**实心常驻 = 状态，描边 hover = 动作**。

        ## ⚠️ 两种行的皇冠**故意不在同一条竖线**上（煊 2026-11-29 纠）

        早先两行都用 `right-7`，理由是「上下相邻，皇冠不在一条线上会很扎眼」。
        **实测那张理由站不住**（截图对比，见 PR）：

        - `partner` 行的 `right-7` 是**被逼的** —— 它旁边常驻一颗 `right-1` 的置顶钉，
          两个都 `right-1` 会完全重叠（comment 见对应分支）。所以它让开。
        - `chief` 行**没有置顶**，那个 `right-7` 是空的 —— 24px 的留白没换任何东西，
          看着就是「右边空一格」。

        ⇒ 每行的皇冠对齐的是**同一行里真正挨着它的东西**：
          伙伴行有钉 ⇒ 皇冠让钉；总协调行没钉 ⇒ 皇冠贴最右。
          静态看（不 hover）两条竖线是：皇冠 ↔ 钉（`right-1`）、hover 皇冠（`right-7`）。
          而**常驻**的那个标记两行都在 `right-1` —— 这才是用户日常看到的那条线。

        ## ⚠️ 为什么总协调那颗不是按钮

        煊 2026-11-28：**只能转移，不能取消**。总协调已经不在伙伴列表里（#1170），
        所以伙伴行上每颗皇冠的语义天然只剩「换他当」—— 取消这条路**在 DOM 里就不存在**。
        总协调那一行若也渲染成可点的 `MenuAction`，等于凭空造一个「点了没反应」的入口。
        ⇒ 用 `MenuAction` 的 `child` 把它渲染成 `<span>`：**没有 onclick、没有 tabindex、
          点它 = 点这一行 = 切会话**（跟点名字同一件事）。

        ⚠️ 这个 span 仍带 `data-sidebar="menu-action"` —— 借的是**布局槽位**（MenuButton 的
        `group-has-data-[sidebar=menu-action]/menu-item:pr-12!` 靠它给图标让 48px），
        不是交互语义。总协调行只有一颗图标也照样让 48px：两行文字右边界对齐。

        ⚠️ rail 态它跟着 `group-data-[collapsible=icon]:hidden` 一起消失（48px 里塞不下），
        同「rail 是快速切换，不是管理模式」那条老判据。        总协调那块只负责「他在」，「换人」是对别人做的动作。

        ## ⚠️ 缩进没重排

        这段原来住在 `{#each}` 里（缩进比这里深 10 格）。搬出来时**没有重排缩进**，
        为的是让 `git diff` 只显示真正改动的那几行 —— 别按缩进判断层级。
      -->
      {#snippet agentRow(
        a: (typeof wb.agents)[number],
        dividerBefore: boolean,
        variant: "partner" | "chief",
      )}
                <!--
                  ⭐ **分界：一条缝**（煊 2026-11-15 定稿）
                  画在「第一个没被置顶的项」上面，而且只在「既有置顶、也有没置顶的」时画。

                  ## 为什么用 `--border-strong` 而不是 `--border`

                  实测：`--border`（#232329）铺在 sidebar（#1b1b1b）上只差 8 个灰阶，
                  **深色下完全看不见**（看截图像根本没画）。

                  ## ⚠️ 为什么不写 `<Sidebar.Separator>`

                  那个组件带自己的 `mx-2` 上下间距（比这里要的 6px 大一倍），
                  且它是 shadcn 的「语义分隔」，会被平白继承主题描边 —— 还得再盖一次。
                  这一条是**列表内部的排版缝**，不是两个区块之间的分隔
                  （整个列表仍然是一层平铺的 item）。
                -->
                {#if dividerBefore}
                  <li
                    class="bg-[var(--border-strong)] mx-1 my-1.5 h-px shrink-0 list-none"
                    role="presentation"
                    data-slot="agents-pin-divider"
                  ></li>
                {/if}
                <Sidebar.MenuItem>
                  {@const busy = isRingBusy(
                    chat.lastAssistant(a.id),
                    bgRings.rows,
                    a.id,
                    /* 第三条输入：没打开过的会话只能靠它（issue #1109） */
                    liveAgents.phaseOf(a.id),
                    /* 第四条输入：活跃的 watchdog 监听（跟后台任务同一盏灯） */
                    bgRings.watchdogs,
                  )}
                  <Sidebar.MenuButton
                    isActive={view.agent?.id === a.id && !platformModule}
                    onclick={() => {
                      // 点了伙伴 ⇒ 当前对象不再是部门（白板不退到聊天）
                      currentSectionId = null;
                      bus.emit({ type: "agent/select", agentId: a.id });
                      /*
                       * ⭐ **点伙伴 = 回聊天**（2026-11-14）
                       *
                       * 不这么做的话，人在 MCP / 待办 里就**出不去**了 ——
                       * 唯一回去的路是那条 16px 的 sidebar rail（那是折叠侧栏的，不是切主区）。
                       *
                       * 判据：「点伙伴 → 看到跟它的对话」是人已经有的肌肉记忆，
                       * 平台模块不该把它抢掉。
                       */
                      shell.selectNav("");
                    }}
                    tooltipContentProps={{
                      /*
                       * ⭐ **展开态也显示 tooltip**（2026-11-12，issue #433）
                       *
                       * `menu-button.svelte` 里那句是
                       *     hidden={sidebar.state !== "collapsed" || sidebar.isMobile}
                       * ⇒ 默认只有**收起态**才有 tooltip。
                       *
                       * ⚠️ 但展开态才是截断最狠的地方：第二行只有 168px ≈ 14 个中文字，
                       *    而 murmur 是 MURMUR_MAX=64 字 ⇒ **50 字看不见**。
                       *    tooltip 是唯一能「看全」的兜底，把它锁在收起态等于白搭。
                       *
                       * 传 `hidden` 覆盖：`{...tooltipContentProps}` 在那句之后展开，
                       * 所以这里给的值赢。只留 `isMobile`（手机上侧栏是抽屉，不该再挂 tooltip）。
                       */
                      hidden: isMobile.current,
                      /*
                       * ⚠️ 必须限宽 + 允许换行 —— 64 个中文字一行排下来能横穿半个屏幕。
                       * `max-w-72` = 288px，差不多是侧栏宽度（208px）的 1.4 倍，
                       * 读得下又不至于糊一大片。`break-words` 兜住没有空格的长串。
                       */
                      class: "max-w-72 break-words",
                    }}
                    class="h-auto py-1.5 group-data-[collapsible=icon]:rounded-full! group-data-[collapsible=icon]:p-0! group-data-[collapsible=icon]:hover:bg-transparent! group-data-[collapsible=icon]:data-active:bg-transparent! group-has-data-[sidebar=menu-action]/menu-item:pr-12!"
                  >
                    <!--
                      ⭐ **tooltip = 「名字: 咕哝」**（issue #433，煊 2026-11-12 定）

                      > 左侧 agent item 有个 tooltip，我觉得改成显示 murmur 全文更合理。
                      > 格式 `<agent-name>: <murmur>`

                      ## 改之前是什么

                      写的是 `tooltipContent={a.name}` —— 光秃秃一个「阿呆」。
                      名字展开态本来就有、收起态头像本身也能认 ⇒ **这条 tooltip 没提供任何信息**。

                      ## 「全文」= 那 64 字（方案 A，煊拍板）

                      store 里的 `text` 已经是 `clamp(buf, MURMUR_MAX)` 的结果，跟聊天区
                      折叠块**共用一份实现**（#424 立的判据）。所以这里直接拿来用，
                      **不为 tooltip 单开一条数据通路** —— 否则侧栏、tooltip、聊天区
                      三处会对同一轮显示出三种长度，用户一眼看出不一致。

                      ## ⚠️ 分隔符是英文 `": "`，**不进 i18n**（煊拍板）

                      「中文习惯全角冒号」这条我提过，煊的判断是统一用英文标点。
                      ⇒ 硬编码 `": "` 是对的，别「顺手」包个 `t()`。

                      ## ⚠️ 名字用 `opacity-70`，**不是** `text-muted-foreground`

                      名字是**标签**、咕哝是**内容** —— 视觉上要分得出来
                      （跟「四轴 vs 评价」那条判据同一个思路：不同性质的东西视觉上分开）。

                      但这里有个 token **用错地方**的坑（2026-11-12 实测量出来的）：

                      `--muted-foreground` 的语义是「**正常底色上的次要文字**」
                      （浅色 0.556 / 深色 0.708）。而 tooltip 是**反色**的
                      （`bg-foreground text-background`）—— 浅色模式下它是**深底**、
                      深色模式下它反而是**白底**。

                      实测两主题下名字离底色的明度差：

                      | 主题 | 底 | 名字（muted-fg） | 内容（主色） |
                      |---|---|---|---|
                      | light | 0.145 | 0.556（差 0.41） | 1.0（差 0.86） |
                      | dark | 0.985 | 0.708（**差 0.28**） | 0.145（差 0.84） |

                      ⇒ 深色模式下名字几乎是糊在白底上的一层灰，读起来费劲。

                      **改用 `opacity-70`**：颜色继承父级（天然跟随反色），只降透明度 ——
                      两个主题下跟底色的对比**一致**，都约 0.6。
                    -->
                    {#snippet tooltipContent()}
                      <!--
                        ⚠️ **空格必须写成 `{" "}`**，不能靠模板里的字面空格（2026-11-12 实测踩过）

                        第一版是 `<span>{a.name}: </span>{murmur}` —— 看着对，实测渲染出来是
                        **「阿呆:收工，晚安 煊」**，冒号后面的空格没了。

                        原因：Svelte 5 编译器会把**元素边界处的纯空白文本节点**当成缩进 trim 掉
                        （它没法区分「排版用的缩进」和「作者想要的空格」）。
                        ⇒ 想要一个真的空格，就得写成一个显式表达式 `{" "}`。

                        ⚠️ 别换成 `&nbsp;` —— 不换行空格在 `max-w-72` 换行时会把
                           「名字:」和后面第一段内容**粘成不可分割的一坨**。
                      -->
                      <!--
                        ⚠️ **必须再包一层 `<span>`**（2026-11-12 实测踩过）

                        `tooltip-content.svelte` 的类串里有 `inline-flex items-center` ——
                        tooltip 的内容区是**弹性容器**。

                        第一版没包这层，直接写 `<span>名字:</span>{" "}正文` ⇒ 名字那个
                        span 和文本节点各自成了 flex item，长文本把它挤到 `max-w-72` 的
                        边角上，**「阿呆」被压成一字一行**（截图验出来的，不是猜的）。

                        包一层之后，flex 只有一个子元素，内部回到正常的行内文本流：
                        名字跟正文连着排、整体按 `max-w` 换行。
                      -->
                      <span>
                        <span class="opacity-70">{a.name}:</span>{" "}{murmur.of(a.id)?.text ||
                          t().partners.idle}
                      </span>
                    {/snippet}
                    <!--
                      ⚠️ Avatar 不带 `rounded-*`：折叠态（`collapsible=icon`）时
                      MenuButton 变成 `size-8 p-2`，`rounded-md` 会跟按钮圆角打架，
                      看着「没居中」。
                    -->
                    <!--
                      ⭐ 收起态用**圈**表达状态，不用底色块（2026-11-11 煊定的）

                      > 收起状态下 头像 hover 不用底色了，用白色的圈或者一定灰度的圈
                      > 来表示 hover 就可以了

                      ## 两种状态，一种语言

                      | 状态 | 收起态（rail） | 展开态 |
                      |---|---|---|
                      | 常态 | 无圈 | 无圈 |
                      | hover | **灰圈** 2px | 底色 `--sidebar-accent` |
                      | 选中 | **暖橙圈** 2px | 底色 + 粗体字 |

                      收起态**连底色块都不要**（按钮的 `hover:` / `data-active:` 背景
                      被 `bg-transparent!` 压掉了）—— 只剩 32px 的圆，干净。

                      ## 为什么收起态不用底色

                      rail 只有 64px，「一块 32px 的圆角方块」跟「圆头像」形状不搭，
                      而且方块比圆大一圈，看着像**光晕**而非选中。圈直接画在圆的边上，
                      形状统一、不多占地方。

                      ## 颜色

                      · 选中：`--primary`（暗 #f5a524 / 浅 #9c6400）—— 品牌强调色
                      · hover：`--ring`（暗 oklch 0.556 / 浅 0.708）—— 降一档的灰
                        ⚠️ 不用 `--sidebar-border`：它在暗色是 `white 10%`，
                        在 32px 的头像上几乎量不出来，当 hover 提示太淡。
                        ⚠️ 也不用 `--muted-foreground`（暗 0.708）：实测**比橙圈还亮**，
                        hover 抢了选中的戏。判据：**hover 的视觉重量必须低于选中。**

                      ## ⚠️ `bg-muted!` 必须带 `!`

                      未选中/选中的底色切换和 hover 底色是 shadcn 组件自带的
                      （`in-data-[active]:bg-sidebar` / `group-hover/menu-button:bg-sidebar`），
                      收起态要把它们**压回去**，不加 `!` 优先级不够。

                      ⚠️ 也不能让它保持 `--sidebar`(0.205)：收起态没有底色块了，
                      侧栏底就是 0.205，头像也 0.205 ⇒ **完全看不见**。

                      ## 踩过的坑（留个记号）

                      1. `ring-2`（往外画）被 `MenuButton` 的 `overflow-hidden` 裁成两段弧
                         （32 + 2×2 = 36 > 32）
                      2. `ring-inset` 挂 `Avatar.Root` 上完全看不见 —— 它被 `Avatar.Fallback`
                         的底色盖住了。**inset 阴影要挂在「看得见底色的那一层」。**
                    -->
                    <!--
                      ⭐ **头像统一成 `AgentAvatar`**（2026-11-12）——
                         侧栏 / 聊天头 / 消息三处同一个组件、同一个尺寸（32px）。

                      ## ⚠️ 为什么外面还包一层 `div.relative`

                      两件事都靠它：
                        ① 完成红点是 `absolute`，得有定位祖先
                        ② 收起态（rail）的选中/悬停圆环要画在**头像上面** ——
                           原来是 `ring-inset` 挂在 `Avatar.Fallback` 的底上；
                           现在头像是 canvas，`ring-inset` 会被 canvas 盖住。
                           ⇒ 改用 `::after` 覆盖层（见下面的 after:* 类），
                             它在 paint order 里排在 canvas 之后。

                      ⚠️ 别再把这个 div 删掉退化成裸 AgentAvatar —— 红点会飞掉。
                    -->
                    <!--
                      ⭐ **头像圆环 —— 所有 item 都有，不分展开/收起**（煊 2026-11-12）

                      > 我们干脆直接点 item里的avatar 都加这个圆圈。
                      > 没选中就默认颜色但是 width 2px。选中就我图里这么大
                      > 不区分 缩小和展开。

                      ## 改之前是什么样

                      三档环全挂着 `group-data-[collapsible=icon]:` 前缀 ⇒
                      **只有收起态（rail）才有环，展开态一个都没有**。

                      ## 现在

                      | 状态 | 环 |
                      |---|---|
                      | 未选中 | `var(--border)`，2px（贴着） |
                      | hover | `var(--ring)`（比 border 亮一档） |
                      | **选中** | `var(--primary)`，并**往外扩 1px** |

                      ## ⚠️ 两种颜色都是 token，一个都没写死

                      | 变量 | 是什么 |
                      |---|---|
                      | `--primary` | **品牌暖橙**（`app.css`：「强调色（暖橙，全站唯一）」）|
                      | `--border` | shadcn 标准边框色 |

                      ⚠️ 别把 `#9c6400` / `#f5a524` 抄进来 —— 那是 `--primary` 在
                         浅色/深色主题下**解析出来的值**，不是源头。抄了就失去换肤能力。

                      ⚠️ 也别用 Tailwind 的 `ring-accent` 简写：那个映射到 shadcn 的
                         `--color-accent`，而它是**交互态底色**（hover / focus，灰）——
                         不是品牌色。
                         ⇒ 必须显式写 `var(--primary)`。

                      ## ⚠️⚠️ 必须是 `ring-inset`（圆环**向内**画）

                      2026-11-12 煊在真机上报「收起后圆圈没了」，实测根因：

                      ```
                      收起态按钮 = 32px + rounded-full + overflow-hidden
                      ⇒ 裁剪圆半径 16px
                      ::after 在外侧画 2px 环 ⇒ 半径 16~18px
                      ⇒ 整个环落在裁剪圈外 ⇒ 完全看不见
                      ```

                      ⚠️ 这个坑**用 computed style 量不出来** ——
                         我在 `getComputedStyle(el,'::after')` 里明明读到
                         `box-shadow: rgb(156,100,0) 0 0 0 2px`，
                         以为它可见，实际一个像素都没画出来。
                         **判据：环/描边这类视觉，只能靠扫像素或放大截图验，
                         不能只看 computed style。**

                      ⚠️ 也不能去掉 `overflow-hidden` 解决 —— 收起态靠它裁掉
                         名字和 murmur 文字（那两段**没有被隐藏，只是被裁掉**）。

                      ⇒ `ring-inset`：环画在 32px 内的 14~16px 半径上，
                         落在裁剪圈里，两态都可见。
                    -->
                    <!--
                      ⭐ 传呼飞行光球的锚点挂在这个 32px 头像容器上。
                      不要挂外层 MenuButton —— 那是整行（~180px 宽），getBoundingClientRect()
                      的中心会落进第二行 murmur 文字，光球就从文字里飞出来而不是从头像飞出来。
                      MailFlightOverlay.avatarCenter() 量 [data-mail-agent] 的中心，必须对准头像。
                    -->
                    <div
                      data-mail-agent={a.id}
                      class={cn(
                        "relative size-8 shrink-0 after:pointer-events-none after:absolute after:inset-0 after:rounded-full after:ring-2 after:ring-inset after:ring-[var(--border)] group-hover/menu-button:after:ring-[var(--ring)] in-data-[active]:after:ring-[var(--primary)]",
                        /*
                         * ⚠️ 忙的时候把上面那道静态环**整体透明掉**，由下面那层弧接管。
                         *
                         * 为什么是 `opacity-0` 而不是把 `ring-[var(--border)]` 换成
                         * `ring-transparent`：两个都是「ring 颜色」这一个 CSS 属性，
                         * 谁赢取决于 Tailwind 生成顺序、**不取决于写在前还是写在后** ——
                         * 条件类这么写会出现「有时生效有时不生效」。`opacity` 是独立属性，
                         * 跟颜色怎么排序都不打架。
                         */
                        busy && "after:opacity-0",
                      )}
                    >
                      <!--
                        ⭐ **会动的头像**（2026-11-12，煊：
                           「左侧 item 要有动作，然后聊天消息流的头像要有动作」）

                        这里传的是 `chat.hasLiveStream(a.id)` —— **按 agent 各自判断**，
                        不是「当前打开的那个在不在跑」。侧栏本来就是「所有人的此刻状态」。

                        ⚠️ 用 `LiveAgentAvatar` 而不是裸 `AgentAvatar`：
                           它内部做「在干什么 → state」的翻译 + **边沿检测**
                           （`done` / `blocked` 是事件，演几秒就收）。
                           那段状态每个 agent 要独立一份，塞在这里会变成
                           `Record<string, boolean>` 一堆。

                        ⭐ 2026-11-21：传的是 **turn 本身**（`chat.lastAssistant`），
                           不是布尔 —— 「在推理」和「在跑工具」的区别只有
                           `iters[].parts[].status` 知道。
                      -->
                      <!--
                        ⭐ **只有选中的那个跟随鼠标**（issue #432，2026-11-12 晚）

                        > 只有选中的聊天的 avatar 才开启视线跟随。

                        判据 `a.id === chat.agentId` —— **当前打开的那个**。

                        ⚠️ 为什么不给未选中的也开：
                           · **语义**：一屏 5~8 个头像同时追着鼠标转，那不是
                             「在看着你」，是「一排人在盯着你」。
                           · **性能**：每个开着的头像都在每帧重算 gaze。
                             一屏只有一两个眼睛跟，比八个都在算便宜得多。
                      -->
                      <!--
                        ⭐ `place="sidebar"` 打开两件事（见 `phase.ts`）：
                           · `idle` 且**没选中** ⇒ `waiting`（歪头靠着墙等着）
                           · `thinking` ⇒ `working`（32px 下 thinking 会把身体缩没）
                        ⚠️ `selected` 和 `canFollow` 目前是**同一个判据**，但不合并：
                           前者是「用户在看它吗」（状态），后者是「有没有资格跟随」
                           （视线）。语义不同，将来一个变了另个不用跟着变。
                      -->
                      <LiveAgentAvatar
                        avatar={a.avatarSpec}
                        fallback={a.avatar}
                        turn={chat.lastAssistant(a.id)}
                        resetKey={a.id}
                        canFollow={a.id === chat.agentId}
                        place="sidebar"
                        selected={a.id === chat.agentId}
                        size={32}
                      />
                      <!--
                        ⭐ **忙碌环**：agent 在干活时，一截短弧沿头像外圈转
                           （煊 2026-11-21：「agent 在工作中 这个环可以不可以变成 loading 环」；
                           2026-12-11 改成跟胶囊同门的彗星扫光；2026-12-14 因 macOS WebKit
                           上该动画卡爆，煊拍板退化成静态短弧（issue #1550）；
                           同日晚些时候煊又拍板：短弧按 1.8s ease-in-out 慢转 ——
                           只加 transform: rotate，没有渐变 / mask / filter，见 app.css）

                        ## 为什么是「一截弧」，不是「一整圈环」

                        一整圈环常显，忙 / 闲两态就分不出来 —— idle 时那道静态 ring-inset
                        一直在，忙时再画整圈等于没变化。所以忙的标记只占一圈的一小截：
                        有这截弧 = 忙，没有 = 闲。转起来之后它就是 loading 的信号 ——
                        转的是 transform: rotate（合成层），不重绘渐变。

                        ## 两条信息各占一个维度

                        | | 靠什么区分 |
                        |---|---|
                        | 忙不忙 | **有没有这截弧**（条件渲染；它在转） |
                        | 是我打开的 | **颜色**（中性灰 / 品牌橙） |

                        所以忙的时候**不改变颜色** —— 没选中的照样中性，选中的照样橙。
                        两个维度互不吃掉。（试过「忙就一律变橙」：一排里三个在跑时
                        分不出哪个是自己打开的；也试过「静态环 + 动环」两道叠着：
                        32px 上糊成一道。）

                        ## 颜色

                        · 未选中 `--text-3`：比常态的 `--border` 亮两档，侧栏底色上读得出。
                          不加胶囊那种光晕：胶囊恒为琥珀可以加，这里的灰弧加了
                          就把中性状态点亮、替「选中」说了话。
                        · 选中 `--primary`：跟静态环的选中色**完全一致**，
                          所以「切走再切回来」时那圈橙不会跳色。

                        ## 什么时候出现（`busy`）

                        四路输入的**或**（`isRingBusy`，见 `phase.ts`）：

                        | 输入 | 含义 |
                        |---|---|
                        | `isBusy(turn)` | `thinking` / `working` —— 一轮还在跑 |
                        | `hasLiveBackground(rows, a.id)` | 这个 agent 还有 `bash` / `subagent` 后台任务活着 |
                        | `isBusyPhase(liveAgents.phaseOf(a.id))` | 没打开过的会话也在跑（事件流兜底） |
                        | `hasActiveWatchdog(watchdogs, a.id)` | 这个 agent 挂着活跃的 watchdog 监听 |

                        `done` / `blocked` 是**演出来的事件**（见 `LiveAgentAvatar`），
                        不是「在干活」，所以不出现。

                        ## ⭐ 为什么还要看后台任务（issue #972，煊 2026-11-24）

                        > 左侧栏 agent item 头像，如果 agent 已经空闲，但是还有后台任务在跑，
                        > 那么那个忙的标记就继续挂着。

                        一轮聊完 ≠ 干完活：`background: true` 起的 bash 还活着时，
                        agent **仍在干活**。只按 turn 判就会说它闲了 —— 那是假话。

                        ## ⚠️ 两处不能合并（合并了 `done` 那 4 秒会没）

                        `LiveAgentAvatar` 的 `done` / `blocked` 靠 **忙→不忙** 的边沿。
                        它内部读的仍然是 **`isBusy(turn)` 一个**，**没有**改成这个「或」——
                        否则「一轮跑完、后台还在跑」时它永远等不到那个边沿，
                        庆祝就永远不演了。

                        所以「庆祝的 4 秒里弧还在」是对的：表情在说「这轮完了」，
                        弧在说「我手上还有活」，两句都是真的。

                        ## 数据从哪来

                        `bgRings`（`$lib/avatar/background-ring.svelte.ts`）——每 5 秒
                        `listProcesses({ agent: null })` 拉**全部** agent 的活任务，
                        `listWatchdogs({ agent: null })` 拉**全部** agent 的活跃 watchdog。
                        不是 `ChatPane` 那个 store：它的 `agentId` 绑在当前会话上。

                        ⚠️ 这里**不用** `LiveAgentAvatar` 内部那个降级过的 phase：
                          `forSidebar` 会把 `thinking` 变成 `working` 只是为了**画得出来**，
                          「忙不忙」这件事两者都是忙，跟降级无关。

                        ## ⚠️ 两处会关掉这个旋转

                        1. `prefers-reduced-motion`（CSS 里兜，系统级）
                        2. 外观设置里那个「头像动画」开关 ⇒ `.agent-ring-still`

                        关了之后**弧还在、只是不转**：状态照样看得见，只是不晃。
                      -->
                      {#if busy}
                        <span
                          class={cn(
                            "agent-ring-busy [--ring-c:var(--text-3)] in-data-[active]:[--ring-c:var(--primary)]",
                            /* 外观设置里的「头像动画」关了 ⇒ 弧不转（见 app.css 里 `.agent-ring-still` 那段） */
                            !prefs.value.avatarAnim && "agent-ring-still",
                          )}
                          aria-hidden="true"
                        ></span>
                      {/if}
                      <!--
                        ⭐ **完成红点**（issue #414，煊 2026-11-12）

                        > 其实两个形态都可以放头像左上角，这样就不用做差异了。

                        ⇒ 展开态和 rail 态**用同一个位置**，不需要
                        `group-data-[collapsible=icon]:` 前缀 —— 省掉一整个分支。

                        ## ⚠️ 为什么是 `top-1 left-1`，不能贴 `top-0 left-0`

                        **rail 态下裁切的不是一个矩形，是一个圆。**

                        为了让头像在收起态看起来是「一个圆」而不是「圆角方块」，
                        伙伴按钮带了 `group-data-[collapsible=icon]:rounded-full!`
                        ⇒ 按钮是 32px 的**圆** + `overflow-hidden`。

                        红点贴 `top-0 left-0` 时圆心落在按钮圆**外面**
                        （头像左上角到圆心的距离 √2×16 ≈ 22.6 > 16）
                        ⇒ 实测被裁成**一道月牙**：8×8 的红点只剩 16 个像素可见。
                        更阴的是 DOM 量不出来 —— `getBoundingClientRect` 仍是完整的
                        8×8（布局尺寸不受裁剪影响），只能靠扫像素或放大截图看到。

                        内缩 4px 后圆心距按钮圆心 √2×8 ≈ 11.3 < 16−4
                        ⇒ 整个圆点在裁剪框内，两种形态都是完整圆。

                        ## 为什么不做形态差异（煊拍过板）

                        > 其实两个形态都可以放头像左上角，这样就不用做差异了。

                        展开态按钮是 224×50 的矩形，内缩 4px 没有任何影响；
                        用同一个位置两边都对 —— 省掉一整个分支。

                        ## 颜色用 `--destructive`

                        不是品牌橙 `--primary`（暗 #f5a524 / 浅 #9c6400，
                        在暖橙头像上分不出来），也不是悬停灰 `--accent`
                        （那是交互态底色，不是信号色）。

                        红点跟「收起态的橙圈」会在同一张头像上出现（选中 + 有未读），
                        一红一橙分得开，不会看成同一个信号。
                      -->
                      {#if murmur.of(a.id)?.pending}
                        <span
                          class="bg-destructive ring-sidebar absolute top-1 left-1 size-2 rounded-full ring-1"
                          aria-label={t().partners.unread}
                        ></span>
                      {/if}
                    </div>
                    <!--
                      ⭐ 第二行 = **murmur**（issue #414）

                      原来写的是 `online` 三态：
                      `{a.online === undefined ? t().account.noData : ...}`
                      但 `online` 从来没有数据源（`model.ts:165` 注释：「不编在线」）
                      ⇒ 永远走 `undefined` ⇒ 永远显示「—」。

                      煊（2026-11-12）：
                      > 其实这块主要是告诉用户 agent 的**意图**，他在**自言自语什么**。

                      ⇒ 换成「最新一行流式输出」。没说过话就回到「—」（不编一句话）。

                      ⚠️ `truncate` 靠父容器的 `min-w-0`（上面那层 `grid min-w-0 flex-1`）
                         才生效 —— 漏了就是「文字把侧栏撞宽」而不是省略号。
                    -->
                    <div class="grid min-w-0 flex-1 gap-0.5 text-start leading-tight">
                      <!--
                        ⭐ **名字走 `AgentName`**（issue #443）—— 等级跟名字绑在一起显示。
                        ⚠️ `growth[a.id]` 是 `number | null | undefined`：
                           只有 `number` 才显示 Lv（`null` = 不知道，不编 Lv.0）。
                      -->
                      <!--
                        ⭐ 第一行 = **名字 + 备注**（2026-12-14）

                        备注（note）是用户给伙伴贴的一句话标签（岗位 / 负责内容），
                        红圈标的位置就是名字**右侧**这块。它跟名字同一行、在名字之后，
                        `min-w-0 truncate` —— 放不下就省略号，**不换行**（一行就是一行）。

                        ⚠️ 没填（undefined）⇒ 整个 span 不渲染，不留空占位。
                        ⚠️ 纯展示：note 不进 system prompt，这里只是把它画出来。
                        ⚠️ `shrink-0` 只给备注吗？不 —— 备注要能让位给名字：
                           名字是主角，备注放不下先被截（`min-w-0` + truncate）。
                      -->
                      <div class="flex min-w-0 items-baseline gap-1.5">
                        <AgentName name={a.name} growth={wb.growthOf(a.id)} class="text-sm" />
                        {#if a.note}
                          <span
                            class="text-muted-foreground min-w-0 truncate text-xs"
                            data-testid="agent-note"
                            title={a.note}
                          >{a.note}</span>
                        {/if}
                      </div>
                      <!--
                        ⭐⭐ murmur 行 = **文字段 + iter 计数段**（issue #582）

                        ## 为什么必须拆成两段 flex

                        整行原来是一个 `truncate` 的 span。数字塞进同一个 span，
                        被截掉的**永远是它**（`truncate` 从右边切）—— 平时看不出，
                        一旦这一句长一点，`·23` 就无声无息地消失。

                        ⇒ 文字段 `truncate`（自动缩 + 出省略号）、
                          数字段 `shrink-0`（永不被吃）。

                        ## 代价（已实测）

                        侧栏文字区约 15 个中文字（170px 量得）。`·23` 实测占 **17.3px**
                        ⇒ 约少显示 **1 个字**（不是当初估的 2 个）。

                        ## ⚠️ `tabular-nums` 挡得住什么、挡不住什么

                        挡得住：**位数不变**的更新（`23→24`）文字区不会左右挪。

                        挡不住：**位数变了**（`9→10`）—— 实测 `·23` 占 17.3px、
                        1 位数约 9.3px，差 8px。

                        ⚠️ 刻意**不加** `min-w` 固定宽度：
                        ① 多占的宽度直接从文字区扣（每 8px 就少半个字）；
                        ② 侧栏那句话**本来就每一跳都在变长变短** —— `9→10` 那一下
                           不是新的噪声源，为一个瞬间的 8px 付一辈子宽度不值。

                        ## ⚠️ 跑中转淡

                        `streaming` 时不降透明度、跑完降到 40%：跑完那个数字就只是
                        一道「这一轮跑了 23 跳」的静态痕迹，不抢眼也不再暗示「它还在跑」。

                        ## 取不到 `iter` 时不占位

                        `undefined` = 本轮还没收到带 `iter` 的事件（启动回填、
                        或旧数据）⇒ 不渲染，也不留空 span。
                      -->
                      <span class="text-muted-foreground flex min-w-0 items-baseline gap-1 text-xs">
                        <span class="truncate">{murmur.of(a.id)?.text || t().partners.idle}</span>
                        {#if murmur.of(a.id)?.iter}
                          {@const it = murmur.of(a.id)}
                          <span
                            class="shrink-0 tabular-nums {it?.streaming ? 'opacity-70' : 'opacity-40'}"
                            aria-label={t().partners.iterCount}
                          >
                            ·{it?.iter}
                          </span>
                        {/if}
                      </span>
                    </div>
                  </Sidebar.MenuButton>
                {#if variant === "partner"}
                  <!--
                    ⭐⭐ **总管**（issue #1111，阶段二）

                    ## 为什么是皇冠，而不是右键菜单

                    原方案是「左栏加右键菜单，放『设为总管』『置顶』两项」。
                    但 #527 已经明确否掉右键（rush 2026-11-15，煊拍板）：

                    > 全库只有 `TodoPanel` 用（重命名），而它自己配了 `ondblclick`
                    > + `title` 两道兜底 —— 作者知道右键难发现。

                    而「置顶」已于 #527 上线（就是下面那个钉）⇒ 右键菜单里只剩
                    **一项**。一个只有一项的右键菜单，本身就说明入口选错了。
                    ⇒ 复用同一个 `MenuAction`，加第二个图标。

                    ## 布局：两个图标**并排**（实测约束，不是猜的）

                    `MenuAction` 自带 `absolute right-1 aspect-square w-5`。
                    两个都 `right-1` 会**完全重叠**（后者盖住前者）。
                    ⇒ 皇冠占 `right-7`（28px），置顶保持 `right-1`。

                    对应地把 MenuButton 右 padding 从 `pr-8`(32px) 加到 `pr-12`(48px)
                    （见下面 MenuButton 的 class），否则文字会钻到第二个图标底下。

                    ## 一个形状扛两种状态（跟置顶同一套视觉语言）

                    | 状态 | 图形 | 颜色 | 出现 |
                    |---|---|---|---|
                    | 不是总管 | 皇冠**描边** | `--text-3` | 只在 hover |
                    | 是总管 | 皇冠**实心** | `--primary` | 常驻 |

                    ⚠️ 没有「另加一个角标」—— 形状 = 动作，颜色 = 状态。

                    ## ⚠️ rail 态不给入口

                    `MenuAction` 自带 `group-data-[collapsible=icon]:hidden`。
                    判据同 #527：「rail 是快速切换，不是管理模式」。
                  -->
                  <Sidebar.MenuAction
                    showOnHover={!chief.isChief(a.id)}
                    onclick={(e: MouseEvent) => {
                      // ⚠️ 同置顶：MenuAction 是 MenuButton 的**兄弟**节点，
                      //    正常不会冒到按钮的 onclick（切会话）上去；
                      //    但 Tauri 里这点不保证 —— 显式挡一下。
                      e.stopPropagation();
                      /* ⭐ **只有转移，没有取消**（煊 2026-11-28）
                         总协调不在这个列表里（#1170），所以每一行的皇冠
                         语义就一种：「换他当」。理由见 `transferChief`。*/
                      void transferChief(a.id);
                    }}
                    class={cn(
                      "right-7",
                      chief.isChief(a.id)
                        ? "text-[var(--primary)]! hover:text-[var(--primary)]! hover:bg-[var(--brand-soft)]"
                        : "text-[var(--text-3)]! hover:text-[var(--text-1)]!",
                    )}
                    /*
                      ⚠️ `title` 只有一个值（不再有 `unchief` 分支）。
                      总管本来就不在列表里；万一快照窗口里还在，点他 = 转移给自己 = 幂等，
                      说「设为总协调」也不算错（他确实还是）。状态交给 `aria-pressed`。
                    */
                    title={t().partners.makeChief}
                    aria-label={t().partners.makeChief}
                    aria-pressed={chief.isChief(a.id)}
                  >
                    <!-- 同置顶：lucide 默认 `fill="none"`，实心靠 `fill="currentColor"` -->
                    <Crown fill={chief.isChief(a.id) ? "currentColor" : "none"} />
                  </Sidebar.MenuAction>
                  <!--
                    ⭐⭐ **置顶**（issue #527，UE 定稿 2026-11-15）

                    ## 为什么用现成的 `MenuAction`，不手搓 hover 按钮

                    `sidebar-menu-action.svelte` 全库**没人用过**，而它自带三件我们要的事：

                    | 自带 | 类 |
                    |---|---|
                    | hover 才出现 | `showOnHover` → `md:opacity-0 group-hover/menu-item:opacity-100` |
                    | rail 态自动隐藏 | `group-data-[collapsible=icon]:hidden` |
                    | 文字区自动让位 | MenuButton 的 `group-has-data-[sidebar=menu-action]/menu-item:pr-8` |

                    ⇒ **零新增 CSS**。第三条是自动的：只要 MenuAction 在 MenuItem 里，
                    MenuButton 自己就加上了 `pr-8`（右 padding 8→32px）。

                    ## ⚠️ `pr-8` 的代价（已实测，不是估）

                    文字区 **184px → 160px**，同一句 18 字咕哝从显示 14 字掉到 12 字。
                    这是 MenuAction 已经付了的价，不是这个功能新加的。

                    ## ⭐ 一个形状扛两种状态

                    | 状态 | 图形 | 颜色 | 出现 |
                    |---|---|---|---|
                    | 未置顶 | 钉**描边** | `--text-3`（弱） | 只在 hover |
                    | 已置顶 | 钉**实心** | `--primary`（暖橙） | 常驻 |

                    ⇒ 不加第二个视觉元素（不额外画星、不画角标）。
                    **颜色 = 状态，形状 = 动作。**

                    ⚠️ 未置顶用 `--text-3` 不是 `--text-4`：后者在 hover 底
                    （`--sidebar-accent` #292929）上对比不足 3:1，实测淡到像渲染残影。

                    ## ⚠️ rail 态**不给入口**（煊 2026-11-15 拍板）

                    > 用户要 pin 就自己展开来 pin。

                    置顶在 rail 态**只靠顺序表达**（钉住的就在最上面），不加额外标记。
                    判据：rail 是「快速切换」，不是「管理模式」—— 那 32px 里连名字都没有，
                    再加一个标记只会让人更不知道自己在看什么。

                    ## 为什么图标是钉不是星

                    星的语义是**收藏**（我怕它没了），钉的语义是**钉住不动**（它得在最前面）。
                    这个功能是后者。
                  -->
                  <Sidebar.MenuAction
                    showOnHover={!pinnedAgents.isPinned(a.id)}
                    onclick={(e: MouseEvent) => {
                      /* ⚠️ 不 stopPropagation 的话，MenuAction 在 MenuButton **外面**
                         （它是兄弟节点），所以其实不会冒到按钮的 onclick 上去 ——
                         但 Tauri 里这一点不保证，手一抖就会变成「点钉 = 切会话」。 */
                      e.stopPropagation();
                      pinnedAgents.toggle(a.id);
                    }}
                    class={pinnedAgents.isPinned(a.id)
                      ? "text-[var(--primary)]! hover:text-[var(--primary)]! hover:bg-[var(--brand-soft)]"
                      : "text-[var(--text-3)]! hover:text-[var(--text-1)]!"}
                    title={pinnedAgents.isPinned(a.id) ? t().partners.unpin : t().partners.pin}
                    aria-label={pinnedAgents.isPinned(a.id) ? t().partners.unpin : t().partners.pin}
                    aria-pressed={pinnedAgents.isPinned(a.id)}
                  >
                    <!--
                      ⚠️ lucide 图标默认 `fill="none"` —— 实心靠 `fill="currentColor"`。
                          `<Square fill="currentColor">` 有这个先例（PromptInput）。
                    -->
                    <Pin fill={pinnedAgents.isPinned(a.id) ? "currentColor" : "none"} />
                  </Sidebar.MenuAction>
                {:else}
                  <!--
                    ⭐ 总协调那一行：皇冠是**标记**，不是动作（煊 2026-11-28）

                    用 `MenuAction` 的 `child` 渲染成 `<span>` —— 零交互属性：
                    没有 onclick、没有 tabindex，点它跟点这行其他地方一样是切会话。
                    `data-sidebar="menu-action"` 留着只为让 MenuButton 让出 48px
                    （布局槽位，不是交互语义）。理由见 `agentRow` 头注释。
                  -->
                  {#snippet chiefBadge({ props }: { props: any })}
                    <!--
                      ⚠️ **不覆盖 `right`**（煊 2026-11-29）：这一行没有置顶钉，
                      不用让位 ⇒ 直接用 `MenuAction` 自带的 `right-1`，跟伙伴行的
                      常驻标记（置顶钉）同一条竖线。理由见 `agentRow` 头注释。
                    -->
                    <span
                      {...props}
                      class={cn(props.class, "text-[var(--primary)]! pointer-events-none")}
                      aria-hidden="true"
                      title={t().sidebar.chiefGroup}
                      data-chief-badge
                    >
                      <Crown fill="currentColor" />
                    </span>
                  {/snippet}
                  <Sidebar.MenuAction child={chiefBadge} />
                {/if}
                </Sidebar.MenuItem>
      {/snippet}

<Sidebar.Provider>
  <!--
    热键的**组件上下文命令执行体注册区**（#741）。

    ⚠️ 必须是 Provider 的**子孙**：它内部调 `useSidebar()`（`getContext`）。
    也必须是 App 的**子组件**：`shell` 是 App 的局部实例，`main.ts` 拿不到。

    换壳时**这行要跟着搬**，否则 `Ctrl+,` 和 `Ctrl+B` 会静默失效 ——
    `main.ts` 里的 `verifyHotkeyWiring()` 会在控制台点名。
  -->
  <HotkeyHost {shell} />
  <!-- ════════════ 左栏 ════════════ -->
  <!--
    ⚠️ **不传 `variant`** —— 跟 `sidebar-07` 一致（默认 `"sidebar"`）。

    传 `inset` 会让 ① main 变成浮起卡片（`m-2 rounded-xl shadow-sm`）
    ② 收起态侧栏宽度从 48px 变 66px、图标条右侧多 14px 空气。
    细节和实测数字见本文件头部 ② 那段。
  -->
  <Sidebar.Root collapsible="icon">
    <Sidebar.Header>
      <!-- 团队切换（骨架阶段的设计，煊：「给了我新的启发，留着」） -->
      <Sidebar.Menu>
        <Sidebar.MenuItem>
          <!--
            ⚠️ 工作区切换还没设计（2026-11-18 煊：「组件留着，只是不下拉」）。

            这里原来套着 `DropdownMenu.Root / Trigger / Content`，现在摘掉了 ——
            只留卡片本体：hover 高亮照旧，点它、敲键盘都不弹任何东西。

            故意**不用** `disabled`：MenuButton 的 base 里有
            `disabled:pointer-events-none disabled:opacity-50`，真禁用会变半透明、
            hover 也不亮，看着像「坏了」而不是「还没做」。


            ## 为什么连双箭头也藏了、光标也改成默认

            > 煊 2026-11-18：「藏掉吧。。。 功能还没有 显示出来也不好。」

            `ChevronsUpDown` 在这是「能展开」的承诺，`cursor: pointer`（来自 app.css 的
            base 层，不是 MenuButton）是「能点」的承诺 —— 两者都是**给还没有的功能做的预告**。
            卡片现在什么都不做，就该长得什么都不做。

            接回设计时：把 DropdownMenu 那层包回来、把箭头和 `cursor-pointer` 加回来；
            注意原来菜单里那两项（legion / 新建伙伴）**都没有 onclick** ——
            别只包回去，得先想清楚点了干什么。
          -->
          <Sidebar.MenuButton size="lg" class="cursor-default">
            <!--
              ⚠️ 这个位置现在是**产品标识位**（2026-11-27 煊拍板，#1158）。

              ## 语义怎么翻过来的（必须留着，否则下个人会当成“写错了”）

              2026-11-21 它被定成「工作区头像位」：shadcn TeamSwitcher 里这儿放
              的是「当前团队的头像」，右边两行是团队名 + 套餐名。按那个说法，
              legion 本体只算「默认工作区」那一格 ⇒ 当时把品牌标记撤回、换回 lucide
              的 `GalleryVerticalEnd` 占位图，理由是「占位图比品牌标记诚实」。

              2026-11-27 煊改了主意：要 logo + 版本号。⇒ 这一格的语义整体翻成
              **产品标识位**，撤回的前提（「这不是产品 logo 位」）没了，改动就成立。

              ⇒ **将来若真有第二个工作区，这一格要重新设计** —— 产品标识和
               工作区标识不是一回事，别把两个语义又塞回同一个位置。

              ## 图形

              `LEGION_MARK`（`$lib/components/icons`）从应用图标
              `src-tauri/icons/legion-icon.svg` 等比推导，跟登录页左上角那颗同源。

              ⚠️ 必须走 `{@html}` + 静态字符串常量：`scripts/check-icons.mjs`
                 禁止手写 <svg> 进 `.svelte`；`{@html}` 里只能是受信常量（XSS）。
              ⚠️ `size-5` 不是 `size-4`：16px 下六边形只剩 11.5px，32px 的圆角块里
                 会显得空。
              ⚠️ 颜色走 `currentColor`：图形只描述形状，颜色由 `text-*`（这里是
                 `text-sidebar-primary-foreground`）决定，橙底上自然是深色。
            -->
            <div class="bg-sidebar-primary text-sidebar-primary-foreground flex aspect-square size-8 items-center justify-center rounded-lg">
              <span class="size-5 [&>svg]:size-full">{@html LEGION_MARK}</span>
            </div>
            <div class="grid flex-1 text-start text-sm leading-tight">
              <span class="truncate font-medium">
                <span class="tracking-wide">LEGION</span>{#if appVersion}<span
                  class="text-muted-foreground ml-1 text-xs font-normal">v{appVersion}</span
                >{/if}
              </span>
              <span class="text-muted-foreground truncate text-xs">Local</span>
            </div>
          </Sidebar.MenuButton>
        </Sidebar.MenuItem>
      </Sidebar.Menu>
    </Sidebar.Header>

    <Sidebar.Content>
      <!-- ───── 系统导航（只留两项）───── -->
      <Sidebar.Group>
        <Sidebar.GroupLabel>{t().sidebar.system}</Sidebar.GroupLabel>
        <Sidebar.Menu>
          {#each navMain as item (item.title)}
            {#if item.items.length > 0}
              <Collapsible.Root open={shell.activeNav === item.id} class="group/collapsible">
                {#snippet child({ props })}
                  <Sidebar.MenuItem {...props}>
                    <Collapsible.Trigger>
                      {#snippet child({ props })}
                        <Sidebar.MenuButton {...props} tooltipContent={item.title}>
                          <item.icon />
                          <span>{item.title}</span>
                          <ChevronRight class="ms-auto transition-transform duration-200 group-data-[state=open]/collapsible:rotate-90" />
                        </Sidebar.MenuButton>
                      {/snippet}
                    </Collapsible.Trigger>
                    <Collapsible.Content>
                      <Sidebar.MenuSub>
                        {#each item.items as sub (sub.title)}
                          <Sidebar.MenuSubItem>
                            <Sidebar.MenuSubButton>
                              <span>{sub.title}</span>
                            </Sidebar.MenuSubButton>
                          </Sidebar.MenuSubItem>
                        {/each}
                      </Sidebar.MenuSub>
                    </Collapsible.Content>
                  </Sidebar.MenuItem>
                {/snippet}
              </Collapsible.Root>
            {:else}
              <Sidebar.MenuItem>
                <!--
                  ⭐⭐ **入口接线**（2026-11-14 修）

                  ## 之前漏了什么

                  `2288c0a feat(shell)!: App2 转正` 那次三栏重构把这行写成了只有
                  `tooltipContent` —— **没有 `onclick`**。后果：左栏「MCP」和
                  「我的待办」渲染得出来、点了没反应，`McpPanel` + 3 个视图 +
                  约 1700 行代码**从 UI 完全不可达**。

                  ⚠️ 这类 bug 不会报错也不会变红 —— 它只是**静静地不工作**。
                  判据只能是「真点一次看主区变不变成那个面板」。
                -->
                <Sidebar.MenuButton
                  tooltipContent={item.title}
                  isActive={shell.activeNav === item.id}
                  onclick={() => shell.selectNav(item.id)}
                >
                  <item.icon />
                  <span>{item.title}</span>
                  {#if item.id === "messages" && messagesStore.unreadCount > 0}
                    <Sidebar.MenuBadge class="bg-destructive text-background">
                      {messagesStore.unreadCount}
                    </Sidebar.MenuBadge>
                  {/if}
                </Sidebar.MenuButton>
              </Sidebar.MenuItem>
            {/if}
          {/each}
        </Sidebar.Menu>
      </Sidebar.Group>

      <!-- ───── 部门白板（#1749）—— 在「总协调」之前，条目形式照 agent item ───── -->
      <Sidebar.Group data-testid="board-group">
        <Sidebar.GroupLabel>{t().board.group}</Sidebar.GroupLabel>
        <Sidebar.GroupAction
          class="size-6"
          title={t().board.newSection}
          onclick={() => (newSectionOpen = true)}
          data-testid="board-new-section-button"
        >
          <Plus />
        </Sidebar.GroupAction>
        <Sidebar.Menu>
          {#each boardStore.sections as s (s.id)}
            <Sidebar.MenuItem>
              <Sidebar.MenuButton
                tooltipContent={s.name}
                isActive={currentSectionId === s.id && !platformModule}
                onclick={() => {
                  currentSectionId = s.id;
                  shell.selectNav("");
                }}
                data-testid="board-section-item-{s.id}"
              >
                <span class="truncate">{s.name}</span>
              </Sidebar.MenuButton>
            </Sidebar.MenuItem>
          {/each}
          {#if boardStore.sectionsLoaded && boardStore.sections.length === 0}
            <Sidebar.MenuItem>
              <div class="text-muted-foreground px-2 py-1.5 text-xs">
                {t().board.emptySections}
              </div>
            </Sidebar.MenuItem>
          {/if}
        </Sidebar.Menu>
      </Sidebar.Group>

      <!--
        ───── 总协调（独占一格，不参与下面的伙伴排序）─────

        issue #1170。煊 2026-11-28：
        > 左侧伙伴上面再开一个分组…… 谁是总管谁进去，然后脱离伙伴列表，
        > 就不用担心排序了。

        ⚠️ **vacant 时整块不渲染**（`chiefAgent` 为 `null`）。
        「谁是总管谁进去」—— 没人就没有这一组，不留一个空标题占位。
        发现性（怎么设第一个总协调）不在这里解决。
      -->
      {#if chiefAgent}
        <Sidebar.Group>
          <Sidebar.GroupLabel>{t().sidebar.chiefGroup}</Sidebar.GroupLabel>
          <Sidebar.Menu>
            {@render agentRow(chiefAgent, false, "chief")}
          </Sidebar.Menu>
        </Sidebar.Group>

        <!--
          ───── `rail` 收起态的两组分界缝（煊 2026-11-28）─────

          > rail 收起　总协调和伙伴　中间加一个分割线就可以区分了。

          ## 为什么只有收起态需要它

          展开态的两组各自有一行标题（「总协调」「伙伴」），已经分开了。
          收起态则不是：`sidebar-group-label.svelte` 用的是
          `group-data-[collapsible=icon]:-mt-8` + `opacity-0` ——
          **标题不是被移出文档流，是被负边距吃掉高度**。
          于是收起后总协调的头像和伙伴的头像直接贴成一条图标带，
          看不出是「一个人」还是「一列表里的人」。

          ## ⚠️ 为什么是 `hidden ... group-data-[collapsible=icon]:block`

          不写 `{#if}`，因为展开/收起切换是**同一个组件树**里的状态，
          用 CSS 变体跟着 `data-collapsible` 走就行 —— 不需要 Svelte 重渲染，
          也不会在切换的一瞬闪一下（`transition-[width]` 是 200ms）。

          ## ⚠️ 为什么不直接在 `Sidebar.Content` 里给 Group 加边框

          `Sidebar.Group` 是 `p-2`，给它 `border-t` 会紧贴头像顶部，
          而且 `Content` 是滚动容器，滚动时那条线会跟着走 —— 这里要的是
          「两组之间的一条静线」。

          ## ⚠️ 颜色用 `--border-strong`

          跟 #527 那条置顶缝同一个理由（见 `agentRow` 头注释）：
          `--border`（#232329）铺在 sidebar（#1b1b1b）上只差 8 个灰阶，
          深色下**看不出来**。两条线放在同一个侧栏里，不能一条看得见一条看不见。

          ## 宽度为什么是 `mx-2`

          组自己 `p-2`，所以 `mx-2` 让这条线跟头像左右边界对齐（48px - 16px = 32px，
          正好一个头像宽）。上下不加 margin：两组各自的 `p-2` 已经各给了 8px，
          线插在中间刚刚好，不会把间距撑大。
        -->
        <div
          class="bg-[var(--border-strong)] mx-2 hidden h-px shrink-0 group-data-[collapsible=icon]:block"
          role="presentation"
          data-slot="chief-partner-divider"
        ></div>
      {/if}

      <!-- ───── 伙伴（真实数据）───── -->
      <Sidebar.Group>
        <Sidebar.GroupLabel>{t().partners.title}</Sidebar.GroupLabel>
        <!--
          ⚠️ `size-6`（24×24）不是随手加大的：`Sidebar.GroupAction` 自带 `w-5`（20×20），
          WCAG 2.5.8 target-size 要 24。实测它只在「和邻居中心距 < 24px」时才被 gate 判 FAIL
          （#1793，verify_target_size @1280 报的是这一颗：20×20）—— 补到 24 才是真的够大。
        -->
        <Sidebar.GroupAction class="size-6" title={t().partners.newPartner} onclick={openPartnerSettings}>
          <Plus />
        </Sidebar.GroupAction>
        <Sidebar.GroupContent>
          <!--
            ⚠️ 加 `gap-1`（2026-11-11 煊：「两个 agent 的 item 没有 space 挨太近」）

            `Sidebar.Menu` 默认是 `gap-0`（官方值）—— 导航项那样一行一个图标时够用，
            但伙伴项在 **rail 态**会变成 32px 的纯头像，`p-0` 之后两个头像直接贴住，
            看着像一块。留 4px 才分得清是「两个伙伴」。
          -->
          <Sidebar.Menu class="gap-1">
            {#if !wb.agentsLoaded}
              <!-- 还在扫 profiles 目录 —— 不假装「没有伙伴」 -->
              <Sidebar.MenuItem>
                <div class="text-muted-foreground px-2 py-1.5 text-xs">{t().partners.loading}</div>
              </Sidebar.MenuItem>
            {:else if wb.agentsError}
              <Sidebar.MenuItem>
                <div class="text-destructive px-2 py-1.5 text-xs">{wb.agentsError}</div>
              </Sidebar.MenuItem>
            {:else if wb.agents.length === 0}
              <Sidebar.MenuItem>
                <div class="text-muted-foreground px-2 py-1.5 text-xs">{t().partners.empty}</div>
              </Sidebar.MenuItem>
            {:else}
              <!--
                ⭐⭐ **总协调的两条异常态**（issue #1111）

                ## 为什么这两条要画在列表**上面**

                ## ① `chiefStale` —— 配了个人，那人已经不在了

                `org.toml` 里留着一个死 id。它不报错、不影响任何东西运行，
                但**磁盘上持续存在一个没人清的错**。不提示就永远没人管。

                ## ② `chief.error` —— 读/写组织关系失败

                ⚠️ 全仓没有 toast 机制，而点皇冠失败必须有反馈 ——
                否则就是「点了没反应」。

                ## ⚠️ 两条不共存：先报错、后报旧

                `chief.error` 有值时，`stale` 是**上一次成功读回来的旧快照**，
                拿它提示「指错人了」可能已经不真了。
              -->
              {#if chief.error}
                <Sidebar.MenuItem>
                  <div class="text-destructive px-2 py-1.5 text-xs">{chief.error}</div>
                </Sidebar.MenuItem>
              {:else if chiefStale}
                <Sidebar.MenuItem>
                  <div
                    class="text-[var(--text-3)] px-2 py-1.5 text-xs"
                    data-testid="chief-stale"
                  >
                    {t().partners.chiefStale}
                  </div>
                </Sidebar.MenuItem>
              {/if}
              <!--
                ⭐ **顺序 = `orderedAgents`**（issue #527）

                置顶按用户定的顺序在前，其余按 id 字典序在后 ——
                排序在 `$lib/agent/pinned-agents.svelte.ts` 里做，**不在这里**。

                ⚠️ 不能改回去用 `wb.agents`：那是原始的字母序，
                    设置里的「伙伴」列表还要用它。
              -->
              {#each orderedAgents as a, i (a.id)}
                {@render agentRow(
                  a,
                  showPinDivider &&
                    i > 0 &&
                    !pinnedAgents.isPinned(a.id) &&
                    pinnedAgents.isPinned(orderedAgents[i - 1].id),
                  "partner",
                )}
              {/each}
            {/if}
          </Sidebar.Menu>
        </Sidebar.GroupContent>
      </Sidebar.Group>
    </Sidebar.Content>

    <!-- ───── 底部：用量摘要（2026-12-23 起不再显示账号名 / 邮箱）───── -->
    <Sidebar.Footer>
      <Sidebar.Menu>
        <Sidebar.MenuItem>
          <DropdownMenu.Root>
            <DropdownMenu.Trigger>
              {#snippet child({ props })}
                <Sidebar.MenuButton
                  {...props}
                  size="lg"
                  title={usageTooltip(usage.stats, t())}
                  class="data-[state=open]:bg-sidebar-accent data-[state=open]:text-sidebar-accent-foreground group-data-[collapsible=icon]:rounded-full! group-data-[collapsible=icon]:p-0! group-data-[collapsible=icon]:hover:bg-transparent!"
                >
                  <!--
                    ⭐ 用户头像用**正圆**（2026-11-11 煊：「下方用户头像我才发现是方的样式」）

                    原来写的是 `rounded-lg`（8 圆角方块）—— 那是 shadcn sidebar-07
                    官方示例的样子，但它跟**我们别处**的头像不一致：
                    侧栏伙伴、聊天消息行、聊天标题栏全是正圆。
                  -->
                  <!--
                    ⭐ 跟**伙伴头像完全同构**（2026-11-11 煊：「帮我把这两者视觉效果对齐」）

                    ## 展开态：hover 时头像也变深

                    ```
                    常态   按钮透明(侧栏底 0.205)  头像 --muted 0.269  → 头像亮一点
                    hover  按钮 --sidebar-accent 0.269  头像 --sidebar 0.205 → 头像暗一点
                    ```

                    为什么要变：按钮 hover 底色（0.269）跟头像常态底色（0.269）**同值**，
                    头像不变深的话，hover 时头像就跟背景糊成一块。变深之后两个状态
                    都有对比，还形成了「头像沉下去」的层次 —— 跟伙伴项一模一样。

                    ## 收起态：只留圈，不要底色

                    收起态按钮的 hover/active 背景都被 `bg-transparent!` 压掉了
                    （见按钮的 class），只剩 32px 的纯圆。状态全靠圈表达：
                    hover = 灰圈 `--ring`，选中 = 暖橙圈（这个位没有选中态）。
                  -->
                  <!--
                    ⭐ **在场 badge**（issue #155）—— 头像右下角一个小圆点。

                    判据（煊 2026-11-26）：**只在「离开」时显示**，
                    在场 / 还不知道都**不显示**。

                    ## ⚠️⚠️ 「沉默即正常」是刻意的

                    badge 是**告警位**。常亮就没人看了 —— 如果它一直在，
                    用户三分钟后就当它不存在，那它亮起来时也不会被注意到。

                    ## ⚠️ 为什么包一层 `div.relative`

                    `Avatar.Root` 是 `overflow-hidden` + `rounded-full`
                    ⇒ 挂在它**里面**的角标会被圆角裁掉一半。
                    挂在外层容器上才完整。

                    ## ⚠️ 颜色用 `--muted-foreground`，**不用红**

                    红在这个仓里已经被「未读红点」占了
                    （见 `App.svelte` 里那句「别删这个 div，红点会飞掉」）。
                    两处都用红，用户就分不清「有未读」和「你走了」——
                    而且**离开不是错误**，不该用警告色。

                    ## ⚠️ `ring-2 ring-sidebar` 是「挖孔」

                    外圈那圈底色跟侧栏同色，让圆点看起来是**从头像上挖出来的**，
                    不是贴上去的一个斑。收起态（纯圆头像）也一样成立。
                  -->
                  <div class="relative shrink-0">
                    <Avatar.Root class="size-8">
                      <Avatar.Fallback
                        class="transition-[background-color,box-shadow] duration-150 group-hover/menu-button:bg-sidebar group-data-[collapsible=icon]:bg-muted! group-data-[collapsible=icon]:group-hover/menu-button:ring-2 group-data-[collapsible=icon]:group-hover/menu-button:ring-inset group-data-[collapsible=icon]:group-hover/menu-button:ring-[var(--ring)]"
                      >
                        <ChartNoAxesColumn class="size-4" />
                      </Avatar.Fallback>
                    </Avatar.Root>
                    {#if presence.badgeVisible}
                      <span
                        class="bg-muted-foreground ring-sidebar absolute end-0 bottom-0 size-2.5 rounded-full ring-2"
                        title={presenceTooltip()}
                        data-testid="presence-badge"
                        data-presence={presence.view.presence}
                        data-manual={presence.view.manual ? "true" : "false"}
                      ></span>
                    {/if}
                  </div>
                  <UsageSummary stats={usage.stats} />
                  {#if updater.hasPendingUpdate}
                    <!--
                      新的版本角标（煊 2026-12-02 画的框就在这里：ChevronsUpDown 左边）。

                      ⚠️ 侧栏折叠成 icon 模式时隐藏：那一行只剩头像，圆点会叠到头像上；
                         且折叠状态下本来就没有「菜单项」可看，没有需要提醒的目标。
                    -->
                    <span
                      class="bg-destructive size-2 shrink-0 rounded-full group-data-[collapsible=icon]:hidden"
                      data-testid="update-badge"
                      title={t().update.badgeNewVersion}
                    ></span>
                  {/if}
                  <ChevronsUpDown class="ms-auto size-4 group-data-[collapsible=icon]:hidden" />
                </Sidebar.MenuButton>
              {/snippet}
            </DropdownMenu.Trigger>
            <DropdownMenu.Content
              class="w-(--bits-dropdown-menu-anchor-width) min-w-56 rounded-lg"
              side="right"
              align="end"
              sideOffset={4}
            >
              <!--
                ⚠️ 这一档是「设置入口」，不是「账户卡」（2026-11-11 煊定的）

                改前是个完整的账户下拉：顶部一块「头像 + 名字 + 邮箱」、
                中间「账户」、底部「退出登录」。

                改后**只留一项「设置」**：

                · 顶部那块账户卡 —— **暂时去掉**（还没登录体系，显示「? 未登录」只是噪音；
                  侧栏底部那个条目本身已经在显示同样信息了，下拉里再画一遍是重复）
                · 「账户」→ **「设置」**（账户节只是设置里的一个 tab，从这里进应该到设置首页，
                  想进账户节在设置里点就行 —— 入口不该比目的地更窄）
                · 「退出登录」—— **当时去掉了**（原文：「没有登录态可退；**等真有登录再加回来**」）

                ## ⭐ 2026-11-15：真有登录了 ⇒ **加回来了**（issue #552）

                它是**第二个**入口（第一个在 设置 → 账户 底部那条整宽红条）。
                两处都该有：「我想走」这个念头冒出来时，人不一定在设置里。
              -->
              <!--
                ⭐ **在场状态**（issue #155）—— 两项，互斥。

                ## ⚠️ 为什么手动状态**不自动撤销**（煊 2026-11-26 拍板）

                我曾建议「下一次真实交互自动撤销」（理由：legion 的收件人是 agent，
                agent 不会来问你到底在不在，挂着跟事实相反的状态比没有更坏）。

                ⚠️ **煊否了，按 Slack 的语义**：手动状态是人的明说，不该被系统猜回去。
                他补的那个场景我漏了：用户设了「离开」之后**用鼠标滚屏看日志**,
                那也是交互 —— 自动撤销就把「我走了」这句话悄悄收回，
                而用户根本没打算回来。

                ⇒ 只有他自己点「在场」才会撤销。

                ## ⚠️ 勾选逻辑：勾的是**看到的**状态，不是**手动标记**

                `presence.view.presence` 已经是 Rust 算好的结果
                （手动 / 可见性 / 超时三者取优先级后的那个）——
                所以「离开」会因为超时也亮，这是**如实**，不是 bug。
                菜单底部那句 hint 说明「手动设的会一直留着」，
                两者不冲突（一个是「现在算什么」，一个是「你设过什么」）。
              -->
              <!--
                ⭐ **工作签名**（2026-12-26，煊：「点击后打开这个 dialog」）——
                菜单最顶上一行，点开弹窗。

                ⚠️ 跟下面的「在场 / 离开」**不是一组**—— 中间隔一条 Separator：
                它们是两根轴（一个推断 + 手动，一个用户自己写的一句话）。
                放在「在场」上面、单独隔开，就是为了不让人读成「第三个在场状态」。
              -->
              <DropdownMenu.Item
                onclick={() => (signatureDialogOpen = true)}
                data-testid="menu-work-signature"
              >
                <PenLine />
                <span class="truncate">
                  {signature.value
                    ? t().settings.signatureMenuLabel(signature.value)
                    : t().settings.signatureMenuEmpty}
                </span>
              </DropdownMenu.Item>
              <DropdownMenu.Separator />
              <DropdownMenu.Item
                onclick={() => void presence.setManualAway(false)}
                data-testid="presence-menu-present"
              >
                <Check
                  class={presence.view.presence === "present" ? "opacity-100" : "opacity-0"}
                />{t().settings.presenceMenuPresent}
              </DropdownMenu.Item>
              <DropdownMenu.Item
                onclick={() => void presence.setManualAway(true)}
                data-testid="presence-menu-away"
              >
                <Check
                  class={presence.view.presence === "away" ? "opacity-100" : "opacity-0"}
                />{t().settings.presenceMenuAway}
              </DropdownMenu.Item>
              <DropdownMenu.Separator />
              <DropdownMenu.Item onclick={() => openSettings()}>
                <Settings />{t().nav.settings}
              </DropdownMenu.Item>
              <!--
                ⭐ **检查更新**（#700 S4b）—— 煊 2026-12-02 画的框就在这里（设置下面、退出登录上面）。

                ⚠️ 文案会变：「发现新版本 0.6.2」跟「检查更新」**不是同一个入口形状**。
                  用户不需要先点进去才知道有没有。
              -->
              <DropdownMenu.Item
                onclick={() => void updater.check(true)}
                disabled={updater.state.phase === "checking"}
                data-testid="menu-check-update"
              >
                <ArrowDownToLine />{updateMenuLabel}
                {#if updater.hasPendingUpdate}
                  <span
                    class="bg-destructive ms-auto size-2 shrink-0 rounded-full"
                    data-testid="update-menu-badge"
                    title={t().update.badgeNewVersion}
                  ></span>
                {/if}
              </DropdownMenu.Item>
              <DropdownMenu.Separator />
              <DropdownMenu.Item
                onclick={async () => {
                  // ⚠️ 失败时界面不变（`Root` 不切走，因为会话还在磁盘上）。
                  // 下拉菜单里没有放提示文案的位置 ⇒ 用户去「设置 → 账户」能看到那条内联错误
                  //（同一个 `auth.error`）；控制台留一行给排障的人。
                  if (!(await auth.signOut())) {
                    console.error("[auth] 退出失败", auth.error);
                  }
                }}
              >
                <LogOut />{t().account.signOut}
              </DropdownMenu.Item>
            </DropdownMenu.Content>
          </DropdownMenu.Root>
        </Sidebar.MenuItem>
      </Sidebar.Menu>
    </Sidebar.Footer>

    <!--
      ⚠️ `w-6`（#1793）：rail 是壳层里「收起/展开侧栏」的鼠标入口，组件自带 16×900，
      `verify_target_size` @1280 报 FAIL（WCAG 2.5.8 要 ≥ 24 宽）。四颗类是一整套，缺一颗都会出问题：
      · `w-6` —— 16→24（twMerge 盖过组件自带的 `w-4`）
      · `ltr:translate-x-0 rtl:translate-x-0` —— 撤掉组件自带的 `-translate-x-1/2`：
        宽 16 时它把 rail 居中到侧栏边线（盒 247..263）；宽 24 后若照旧居中
        （试 `-right-6` → 243..267）会把侧栏菜单按钮右缘 4px 盖在下面，
        再若只改 `-right-3` 更糟：231..255 直接把「新建伙伴」按钮中心盖死（实测点不动）。
        撤掉 translate 后盒 = 247..271（全在侧栏外、内容区侧），menu 按钮右缘 247 不碰，
        board 的首个可交互元素从 272 开始也不碰（elementFromPoint 扫过 247..271 整带）。
      · `after:start-2` —— 那道 hover 2px 线原本在 `start-1/2`（= 255，贴边线）；
        盒向右挪了 4px 后改 `start-2`（247+8=255）把线拉回原地，展开/收起两态都对齐。
    -->
    <Sidebar.Rail class="w-6 ltr:translate-x-0 rtl:translate-x-0 after:start-2" />
  </Sidebar.Root>

  <!-- ════════════ 右侧：内容区 ════════════ -->
  <!--
    ⚠️ `min-w-0` 不能省（P9）——这是「白板右栏被挤到容不下」的根因那一环：
      `Sidebar.Inset` 是 row flex 里的 `flex-1`，默认 `min-width: auto` 等于内容的 min-content。
      板面里一旦出现一个不折行的长串（长路径 / 很长的不换行标题），min-content 就比可用宽还大，
      `flex-1` 不肯缩 ⇒ 整块内容区比窗口宽，`overflow-hidden` 把右栏从右边裁掉。
  -->
  <Sidebar.Inset class="min-w-0">
    <!--
      ⭐ **没有 header**（煊 2026-11-11 定）

      > 我们主区域左上角的展开收起侧栏按钮去掉吧，其实不需要的，
      > shadcn 本身左侧栏的垂直分割线点一下就收起来了，不需要那个按钮。
      > 这样就可以直接让聊天区撑满顶部了。

      ## 那个按钮为什么多余

      `Sidebar.Rail`（侧栏右边缘那条 16px 宽的竖条）**点一下就能收起**，
      鼠标移上去还会变宽提示可拖 —— 官方的折叠入口在这，不在内容区。

      `Sidebar.Trigger`（那个 `[|]` 图标）是给「把 trigger 藏在 header 里」
      的布局准备的。我们没有别的东西要放在 header 里，为了一个重复的入口
      占掉 64px 高度不划算。

      ## 顺带去掉的

      header 里还有面包屑（`阿呆 > 我的待办`）。也去掉了 ——
      **那两条信息在侧栏已经全都有了**（选中的伙伴高亮 + 导航项高亮）。
      再画一遍是重复，不是提醒。

      ⚠️ 聊天区的头部由 `ChatPane` 自己画（`.chat-head`：头像 + 名字 + `⋯`），
         所以去掉这层不会变成「没有标题」。
    -->
    <!--
      ⭐ 聊天区 —— **原版 `ChatPane` 直接嵌入**（煊 2026-11-11 定）

      > 我们直接用原来的 chatpane 嵌入，因为其实区别也就在 user message bubble
      > 的样式和 Avatar 头像样式 所以我觉得没必要大动干戈了。

      ⚠️ 外层那层 `flex min-h-0 flex-1` 保留 —— 工作台迟早回来，
         `Sidebar.Inset` 官方只给了一栏的位置。
      ⚠️ padding 是 `p-2`（不是 `pt-0`）—— 原来 pt-0 是因为 header 自己
         给了上方空间，现在 header 没了，得自己留。
    -->
    <!--
      ⭐⭐ **主区分支：平台模块 vs stage**

      ## 为什么必须在这里分支

      左栏点「MCP」/「我的待办」只是把 `shell.activeNav` 改了 ——
      主区不改的话，人看到的是「点了没反应」。

      ## 为什么查不到就回 stage

      `activeNav` 可能是 `"calendar"` 这种**还没做界面**的 id（或将来某个拼写错误）。
      那时候渲染空白面板比「什么都不变」更让人困惑 ——
      `registry.ts` 文件头那句「不登记灰条占位」说的是同一件事。

      ## ⚠️ `settings` 不走这里

      它是**覆盖层**（同文件尾那个 `SettingsPanel`）——「路过」不是「待着」。
      #1476 起 `activeNav` 再也不会是 "settings"（开合走独立的 `settingsOpen`），
      所以这里看到的永远是「人真正停在的功能区」：打开设置时主区**保持在原模块**，
      覆盖层盖在它上面，关掉就露出来。旧实现把 settings 塞进 activeNav ⇒ 掉回聊天。
    -->
    {#if platformModule}
      {@const Module = platformModule}
      <!--
        平台模块铺满内容区（不留 p-2 边距，2026-12-17 煊定）：「系统模块 ui 容器」
        的 8px 外边去了，模块自己的左右栏边界才能贴到内容区外缘（见 HubView/McpPanel）。
      -->
      <div class="flex min-h-0 flex-1 overflow-hidden">
        <Module />
      </div>
    {:else if currentSection}
      <!--
        ⭐ 当前对象 = 部门（#1749）—— 主区渲染 BoardPanel。
        ⚠️ 不在 `activeNav` 里：平台模块分支先偷笑，点部门时 `selectNav("")`。
      -->
      <div class="flex min-h-0 min-w-0 flex-1 overflow-hidden" data-testid="board-panel">
        {#key currentSection.id}
          <BoardPanel
            sectionId={currentSection.id}
            roster={boardRoster}
            onDeleted={() => {
              // 解散部门（硬删）后：清当前部门 + 跳到待办（煊 2026-12-24：删完部门跳待办，省事）
              currentSectionId = null;
              shell.selectNav("todo");
            }}
          />
        {/key}
      </div>
    {:else}
    <div
      class="relative flex min-h-0 flex-1 p-2"
      data-testid="stage"
      data-tier={activeTier}
      style="--wb-overlay-w: {overlayWidth}"
    >
      <!--
        ⚠️ **没有 border**（2026-11-11 煊定的）

        聊天区本身就是内容区的全部，再套一圈描边等于「卡片里再画一个框」。
        现在 `Sidebar.Inset` 是**直角铺满**（`variant` 已撤，见文件头 ② 那段），
        这里只需要一个底色把聊天区跟侧栏的底色分开，不需要第二层边界。

        原来的 `Element Plus` 式「每个面板都要有框」是老的视觉语言。
      -->
      <!--
        ⚠️ **没有 `bg-card`**（2026-11-11 煊：「双底色…chatpane 最好不要有自己的底色，
           吃上主区域的背景色」）

        叠了三层底色：`body`（老 token `--bg`）→ `Sidebar.Inset`（shadcn `--background`）
        → 这里（`--card`）。第三层是多余的 —— 聊天区本身就是内容区的全部，
        它不需要「浮在内容区之上」。

        去掉之后气泡（`--muted`）和输入框（`--input/30`）自己会在 `--background`
        上浮起来，层次靠它们表达，而不是靠一块整片换色。
      -->
      <div class="flex min-w-0 flex-1 flex-col overflow-hidden">
        {#if view.agent}
          {@const agent = view.agent}
          <ChatPane
            agent={agent}
            drafts={drafts}
            growth={wb.growthOf(agent.id)}
            messages={chat.messages}
            messagesOwner={chat.agentId}
            onSend={(text) => bus.emit({ type: "chat/send", text, source: "user" })}
            onStop={() => bus.emit({ type: "chat/stop" })}
            onContinue={() => {
              const agentId = agent?.id;
              if (!agentId) {
                console.error("[app2] 继续被点了但没有 agent —— 没有投递");
                return false;
              }
              /*
               * 措辞让 agent 知道**来源是人** —— 上游 `Input::System` 的注释是
               * 「系统通知（记忆提炼完成、外部事件等）」，而这个是按钮。
               */
              // i18n-exempt: 发给 agent 的指令，不是界面文案（翻译了 agent 就读不懂来源）
              chat.submitContinue(agentId, "用户点击了「继续」，请接着往下做。");
              return true;
            }}
            panelOpen={!view.collapsed}
            onTogglePanel={() => bus.emit({ type: "workbench/toggle" })}
            {loadOlder}
            hasOlder={chat.hasOlder}
            turnStartOf={chat.turnStartOf}
          />
        {:else}
          <!--
            ⭐⭐ **没有可聊的人时的引导页**（煊 2026-11-23）

            > 无 agent 的时候 聊天区不用显示输入框 应该改用一个 empty 引导页
            > 比如一个「新建你第一个伙伴」按钮 让用户点击直接打开伙伴 settings

            ## 为什么不是一个 `<ChatPane agent={null}>`

            `ChatPane` 的输入框在 `agent` 为空时只是 `disabled` ——
            **长得能点、点了什么都不发生**，那正是 #886 那个 P0 的症状面。
            这一档整块不进来，用户看到的是「下一步干什么」，而不是一个用不了的框。

            ## 四个状态，不是一句话

            原来这里是一行灰字 `chat.noSelection`（「未选择伙伴」），
            可「还没扫完 / 扫失败 / 真没有 / 有但没选」是四件事。
            判据在 `$lib/chat/no-agent-guide.ts` 的 `guideVariant()`（纯函数，真值表已穷举）。

            ## ⚠️ 按钮接的是**唯一的那一处创建入口**

            `openPartnerSettings` = 侧栏 `＋` 用的同一个函数（`openSettings("partners")`）。
            别在这里另开一条创建路径 —— 那就是给 #886 那类「两个真相源」再造一个入口。
          -->
          <NoAgentGuide
            variant={guideVariant({
              agentsLoaded: wb.agentsLoaded,
              agentsError: wb.agentsError,
              agentCount: wb.agents.length,
            })}
            errorText={wb.agentsError ?? ""}
            onCreate={openPartnerSettings}
          />
        {/if}
      </div>

      <!--
        ⭐⭐ **右栏 dock 容器**（#239 第二步）

        ## 为什么是 `{#if}` 而不是 `display: none`

        收起态下连 DOM 都不该有 ——「看不见但存在」的容器仍然会吃到
        点击和滚动。顺带一个好处：每次展开都重新 mount，
        `DockPane` 的 `onMount` 会重新量一次宽度 ⇒ 窗口在收起期间被拉窄了，
        展开时立刻夹对。

        ## 为什么宽度/拖拽在组件里，而数据在这里传

        数据是**推导结果**（`view.tabs / active / activeApp`），只有这里拿得到；
        宽度是**组件自己的渲染细节**（量父容器 + 持久化），不该污染 App。

        ⚠️ 回调全部是 `*ById` 那三个 —— `appId` 和 `tabId` 都是 `string`，
           TypeScript 分不出来，传错不报错、只会静默什么都不做。
           （`openAppInTab` 是个例外名字：它的参数确实是 `appId`。）
      -->
      {#if !view.collapsed}
        <!--
          ⚠️ 抽屉形态的遮罩（中档才有意义）：盖住聊天，点一下收起抽屉（模态契约）。

          `--scrim-soft` 而不是 `--scrim`：`--scrim` 是模态遮罩（浅色 0.35 / 深色 0.55），
          用在这里整个应用会显得「被锁住」；抽屉背后仍要能读、能辨认是聊天。

          小档（抽屉全宽）时它被完全盖住 —— 那条路的退出口是 tab 条的「返回聊天」。

          ⚠️ 故意不给 `role="button"` / `tabindex`：焦点应该被留在浮层里，
             遮罩要是能 Tab 到，键盘用户会在一个「按 Enter 就关掉」的东西上停一下，
             纯属陷阱。它只做鼠标的礼貌退出口。
        -->
        {#if dockMode === "drawer"}
          <div
            class="absolute inset-0 z-20"
            style="background: var(--scrim-soft)"
            data-testid="wb-scrim"
            role="presentation"
            onclick={() => bus.emit({ type: "workbench/toggle" })}
          ></div>
        {/if}
        <DockPane
          tabs={view.tabs}
          active={view.active}
          activeApp={view.activeApp}
          apps={wb.launcherApps}
          toolLaunchers={wb.toolLaunchers}
          onWarmup={() => void mcpStore.loadInstalled()}
          agentId={view.agent?.id ?? null}
          presentation={dockMode}
          onActivate={(id) => wb.activateTabById(id)}
          onClose={(id) => wb.closeTabById(id)}
          onAddBlank={() => wb.addBlankTab()}
          onPickApp={(appId) => wb.openAppInTab(appId)}
          onCloseOverlay={() => bus.emit({ type: "workbench/toggle" })}
          pending={getPendingDocsStore()}
          agentName={wb.nameOf}
          agentColor={wb.colorOf}
          onOpenPending={(doc) => {
            // ⭐ 「待看」点开（#1116）：**先切到那个会话，再打开**。
            //
            // ⚠️ 顺序不能反：`openDoc` 把 tab 开在 `activeAgentId` 名下，
            //    先开再切的话，那份文档会落到**用户当前会话**的 tab 里 ——
            //    用户点 t2 的待看，结果 t1 的右栏多出一份文档。
            wb.selectAgent(doc.agentId);
            wb.openDoc(doc.path, doc.editing);
            // ⚠️ 用户真的看到它了 ⇒ 出队。
            getPendingDocsStore().drop(doc.agentId, doc.path);
          }}
        />
      {/if}
    </div>
    {/if}
  </Sidebar.Inset>
</Sidebar.Provider>

<!-- ⭐ 新建部门对话框（#1749）—— 只在侧栏 `＋` 点开时挂载 -->
{#if newSectionOpen}
  <NewSectionDialog
    roster={boardRoster}
    onCreated={(s) => {
      currentSectionId = s.id;
      // 同点侧栏部门：新建完也让主区切到白板（否则停在原平台模块里看不到）
      shell.selectNav("");
    }}
    onClose={() => (newSectionOpen = false)}
  />
{/if}

<!--
  ⭐ 设置面板 —— 覆盖层

  ⚠️ #1476：开合走**独立的 `shell.settingsOpen`**，不再复用 `activeNav`。
     旧实现复用 `activeNav`（点设置 = selectNav("settings")）把平台模块路由冲掉，
     关掉又 selectNav("") 回不去原处。现在是「路过」：盖在当前功能区上，
     关掉还停在原地（todo / schedule / mcp / 聊天）。
-->
<SettingsPanel
  open={shell.settingsOpen}
  onClose={() => shell.closeSettings()}
  section={settingsSection}
  {wb}
  onOpenMcpSettings={openMcpSettings}
/>

<!-- ⭐ 传呼飞行的光球覆盖层（纯表现；send_msg 工具调用时飞一道弧线） -->
<MailFlightOverlay flights={mailFlight.active} onDone={mailFlight.dismiss} />

<!-- ⭐ 全局 toast（svelte-sonner）—— 右下角弹。位置写死 bottom-right（默认值，显式写防漂） -->
<Toaster position="bottom-right" />

<!-- ⭐ 电脑操控活跃检测（#1688）—— 顶部居中的那条指示条（蓝 = agent 操控 / 绿 = 你接管）。
     浮层不占流内高度；平时（两边 deadline 都过期）不渲染。 -->
<DesktopActivityIsland />

<!-- ⭐ 更新弹窗（#700 S4b）—— 全局一个实例，开关在 store 里 -->
<UpdateDialog />

<!-- ⭐ 工作签名（2026-12-26）—— 左下菜单那一行点开的就是它 -->
<WorkSignatureDialog bind:open={signatureDialogOpen} />

{#if toast}
  <div
    class="bg-foreground text-background fixed bottom-4 left-1/2 z-50 -translate-x-1/2 rounded-lg px-3 py-1.5 text-xs shadow-lg"
  >
    {toast}
  </div>
{/if}
