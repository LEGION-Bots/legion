/**
 * 工作台 / agent 领域模型 —— **纯函数，可 vitest**。
 *
 * 按 AGENTS.md §2.3：业务规则放纯函数，组件只管渲染。
 * （判据：如果一段逻辑只能在浏览器里点着看、写不出单测，它就该被挪出组件。）
 *
 * ## ⭐⭐ 2026-10-16 范式修订（本文件的核心变化）
 *
 * **工作台实例属于会话** —— `agent/会话 has 工作台s`。
 *
 * ```
 * agent / 会话 ──has──→ 工作台实例（复数）
 *                        · 打开 tab ⇒ 持久化注册（挂载 MCP）
 *                        · 关掉 tab ⇒ 卸载
 * ```
 *
 * 类比（煊）：`Excel.Application.Workbooks` 拿到的是**当前打开的那些**，
 * 不是磁盘上所有文档 —— 所以 agent 感知到的是「这个会话现在开着的工作台」。
 *
 * ⚠️ **心智模型**：会话右侧那一栏 ≡ **`mcp manager` 的可视化界面**
 * （打开工作台 = 用户给你注册了 MCP；关掉 = `disable`）。
 *
 * ## 两条轴（旧的第三条「主理人」已删）
 *
 *   ① 会话开了哪些 tab    →  `tabs`（空 = 栏里什么都没有）
 *   ② 右栏收起 / 展开     →  与 ① **正交**，任何状态都尊重它
 *
 * ## ⭐⭐ 2026-11-22 范式修订（#239 · 第三版口径）：tab 有自己的 id
 *
 * 之前 `openTabs: Record<agentId, string[]>` —— **tab 的身份就是 app 的 id**。
 * 那句话看着省事，但它把三件事焊死了：
 *
 * | 现象 | 为什么做不到 |
 * |---|---|
 * | **一个空白 tab** | blank 只能是「数组为空」这个**整栏状态**，没处落，且最多一个隐含的 |
 * | **关一个不误伤** | `closeTab(appId)` 按 id 过滤，同一 app 两个 tab 一次全关 |
 * | **per-tab 状态** | 「这份文档翻到第几页」只能挂 app 全局，两个 tab 看两份就串 |
 *
 * ⇒ 改成 `tabs: Record<agentId, Tab[]>`，其中：
 *
 * ```
 * Tab = { id: TabId; target: TabTarget }
 * TabTarget = { kind: "blank" } | { kind: "app", appId }
 * ```
 *
 * ⭐ **blank 是一个 tab 的状态，不是「没有 tab」** —— 这让「点 ＋ 开一个空白 tab」
 * 有地方落，也让「关掉最后一个」和「栏里还有几个」不再是同一件事。
 *
 * ⚠️ `blank → app` 是**同一个 tab 就地改 target**（`openAppInTab`），不是关掉再开一个。
 * 所以 tab id 必须活过这次变化 —— 它是泊位的身份，不是内容的身份。
 *
 * ## ⚠️ 已废除（2026-10-16）
 *
 * - ~~`Workbench.owner`（主理人）~~ —— 它是给「左栏点工作台要开哪个会话」打的 **UX 补丁**；
 *   而 MCP App **按会话路由**，天然知道消息发哪 ⇒ 补丁不必要了
 * - ~~`ViewState` 的 `ownerless`（无主理人工作台）~~ —— 工作台**永远在某个会话里**
 * - ~~`workbenchId`（1:1 绑定）~~ —— 改成 `openTabs`（复数）
 *
 * ## ⚠️ 没有"会话"这个东西（2026-10-14 定，2026-10-16 重申）
 *
 * 一个 profile = 一个 agent = 永远同一个会话（见 `lib/managers/types.ts`）。
 * 所以本文件里凡是"切到另一个 X"，说的都是 **agent**，不是 session。
 */

/**
 * 一个工作台（= 一个带 UI 的 MCP App）。
 *
 * ⚠️ **没有 `owner`** —— 工作台不"属于"谁，它只是**被某个会话打开着**。
 */
export type Workbench = {
  id: string;
  name: string;
  /** 1-2 字的角标（tab / 会话行图标用） */
  badge: string;
  /** 来源条文字（MCP App 标识） */
  src: string;
  // ⚠️ 曾经有个 `demo?: WorkbenchDemo`（内建演示内容：sub / stats / rows）。
  //
  // **2026-11-22 删掉**（#239）：那是编出来的内容 —— 画出来的东西背后
  // 没有真 server。判据：**宁可说「没接」，也别给一段像样的假货**
  // （同一个道理见 `ipc/mock-adapter.ts` 里 `readMcpUiResource` 那段注释）。
  //
  // 现在住户有两条路（`mount`）：内建 app 自己画，MCP App 交 `host.ts` 挂 iframe。
  /**
   * **这个 app 的界面从哪来**（`undefined` = 目录占位，谁也跑不起来）。
   *
   * ⚠️ 两个成员是**互斥的**（2026-11-23）—— 所以它是个联合类型，
   * 不是「`mcp?` 加一个 `builtin?`」两个可选字段。两个可选字段能同时被设上，
   * 那就得在住户里写「两个都设时听谁的」这种没人能记住的规则。
   * **判据：让错误的状态写不出来，比写一条判据去拦它便宜。**
   */
  mount?: AppMount;
};

/**
 * app 的挂载方式。
 *
 * | 成员 | 谁渲染界面 | 例子 |
 * |---|---|---|
 * | `builtin` | **legion 自己的 Svelte 组件**（`DockResident` 分派） | 文档（`doc-viewer`） |
 * | `mcp` | 外部 server 的 `ui://` 资源，`host.ts` 挂 iframe | 将来的第三方工作台 |
 *
 * ⚠️ **内建 app 没有「挂 / 卸」这回事** —— 它不连 server，`store` 的
 * `syncMCP()` 见到它就直说不适用（见那里的注释）。
 */
export type AppMount =
  | {
      kind: "mcp";
      /**
       * 注册表里的键（**不是** URL）。
       *
       * ⚠️ View 的 `ui://` 地址是从 `tools/list` **发现**出来的，不在这里手写
       * （曾经有个 `viewUrl`，是夹具期的假替身）。
       */
      serverId: string;
      /** 挂载时喂初始数据用哪个工具 —— **必须是幂等的读**（2026-11-02 踩过） */
      tool: string;
    }
  | { kind: "builtin"; app: BuiltinApp };

/**
 * 内建 app 的 id（legion 自己渲染的界面）。
 *
 * ⚠️ 加一个成员 = `DockResident` 里多一支分派 + 目录里多一条。
 * 名字是**稳定的字符串**（会被写进目录数据、测试、将来可能落盘），别随手改。
 */
export type BuiltinApp = "doc-viewer";

/**
 * ⭐ **tab 的泊位 id** —— **不是 app id**（#239 · 2026-11-22）。
 *
 * 为什么必须是独立的 id：
 *
 *   · 「点 ＋ 开一个空白 tab」需要一个存在的 id 才能被列出
 *   · `blank → app` 是**就地变身**，id 必须活过这次变化
 *   · 关一个 tab 不能误伤「同一个 app 的另一个 tab」
 *   · 将来 per-tab 状态（这份文档翻到第几页）要挂在它身上
 *
 * ⚠️ 只是字符串。生成器在 store（`newTabId()`），这里不造全局计数器 ——
 * 纯函数模块不该藏可变状态。
 */
export type TabId = string;

/**
 * 一个 tab 里现在装的是什么。
 *
 * ⭐ `blank` 是**一个合法的、可持久的状态** —— 不是「没有 tab」。
 * 浏览器的新标签页就是这个东西：它在那儿，占着一个位置，能关，能变成别的东西。
 */
export type TabTarget =
  | { kind: "blank" }
  | { kind: "app"; appId: string };

/** 一个 tab（= 右栏里的一个泊位）。 */
export type Tab = {
  id: TabId;
  target: TabTarget;
};

/**
 * 一个 agent（= 左侧列表的一行）。
 *
 * ⚠️ **类型定义不在这里** —— 它是前后端共享的形状，住在 `$lib/ipc/contract.ts`
 * （单一事实源）。这里只重导出，免得出现第二份（曾经三份：`Session` /
 * `Agent` / `AgentInstance` 都在说同一个东西）。
 */
export type { Agent } from "$lib/ipc/contract";
import type { Agent, DiscoveredAgent } from "$lib/ipc/contract";

/**
 * 界面状态（store 持有；纯数据，便于测试）。
 *
 * ⚠️ 「每个 agent 开着的 tab」是 **per-agent** 的（`Record<agentId, ...>`）——
 * 因为工作台实例属于会话，切会话要看到各自的那套 tab。
 */
export type UiState = {
  activeAgentId: string;
  /** 右栏是否展开（跨会话保持；将来做 per-agent 持久化） */
  wbOpen: boolean;
  /**
   * 每个 agent **开着哪些 tab**。
   *
   * ⚠️ 里面装的是 `Tab`（泊位），不是 app id —— 见文件头 2026-11-22 那段。
   */
  tabs: Record<string, Tab[]>;
  /** 每个 agent 当前**激活**的 tab（按 `TabId`，不按 appId） */
  activeTabByAgent: Record<string, TabId | null>;
};

/** 推导结果：组件要渲染的一切 */
export type View = {
  /**
   * 当前选中的 agent —— **可能是 `null`**。
   *
   * ⭐ 2026-10-24 改：agent 列表不再来自夹具，而是**真扫 profiles 目录**。
   * 那个目录**可以是空的**（新装、或者只是还没建）。
   * ⇒ 空的时候**没有 agent**，组件要显示空态，不能编一个出来。
   *
   * ⚠️ 曾经是 `Agent`（非空）—— 因为那时候数据是写死的 3 个假 agent，
   * 永远不可能为空。接了真数据就必须承认这个可能性。
   */
  agent: Agent | null;
  /**
   * 这个会话开着的 tab（泊位），按打开顺序。
   *
   * ⚠️ 里面是 `Tab`（有 id 的泊位），不是 `Workbench` —— 要拿 app 用 `appOfTab()`。
   */
  tabs: Tab[];
  /**
   * 当前激活的那个 tab（`null` = 一个 tab 都没有）。
   *
   * ⚠️ **`active` 非空不代表里面有 app** —— 它可能是个 blank tab。
   */
  active: Tab | null;
  /**
   * `active` 装了 app 时解析出来的那个 app；blank / 解析不到 ⇒ `null`。
   *
   * ⭐ 渲染分派用这个：`activeApp === null && active !== null` ⇒ 画启动台。
   */
  activeApp: Workbench | null;
  /** 右栏是否收起（收起 = 不渲染，聊天区撑满） */
  collapsed: boolean;
};

/**
 * ⭐ **真实 profile → 界面要的 `Agent`** —— 这个函数是「诚实」的落点。
 *
 * # 为什么需要它
 *
 * Rust 的 `AgentProfile` 只有三个字段（`id` / `name` / `home`），
 * 而界面上的 `Agent` 有七个。**缺的那四个怎么办，就是这里要回答的问题。**
 *
 * # 原则：没有数据源的字段，**宁可空着也不编**
 *
 * | 字段 | 从哪来 | 没有数据源时 |
 * |---|---|---|
 * | `id` / `name` | profile 真实值 | — |
 * | `avatar` | 从 `name` **派生**（首字） | 纯函数，可测 |
 * | `preview` | 最后一条消息 | **`""`**（聊天记录存储还没做，见 issue #29） |
 * | `online` | 真实在线状态 | **`undefined`**（不知道就不显示，不编「在线」） |
 * | `openTabs` | 会话状态 | **`[]`**（真的还没开任何工作台） |
 *
 * ⚠️ 特别注意 `online`：假数据里写死 `online: true` 让界面好看，
 * 但那是**编的**。真状态要么来自 `agent_is_busy`（那只说明忙/闲，不是在线），
 * 要么等将来有连接状态。在那之前**不显示**比显示假的强。
 *
 * ⚠️ `preview` 同理：写「v6 稿我出好了」很好看，但那是别人的对话内容。
 * 真做过之后（#29）才有得显示 —— 现在**空着**。
 */
export function toAgent(profile: DiscoveredAgent): Agent {
  return {
    id: profile.id,
    name: profile.name,
    // 首字母兜底（没设头像时用）
    avatar: avatarOf(profile.name),
    // ⭐ 真头像。`undefined` = 没设过 ⇒ 用上面那个兜底
    avatarSpec: profile.avatar,
    // ⚠️ 没有数据源 ⇒ 空字符串（不是编一句话）
    preview: "",
    // ⚠️ 没有数据源 ⇒ 不设（不编「在线」）
    online: undefined,
    // ⚠️ 真实状态：这个会话还没打开任何工作台
    openTabs: [],
    // ⭐ 模型偏好（#619）—— **有就传，没有就不传**。
    //    `undefined` = 没单独配 ⇒ 用平台默认。
    //    ⚠️ 别在这里给一个默认模型名：那是把「没配」写成「配了个什么」。
    model: profile.model,
    provider: profile.provider,
    effort: profile.effort,
  };
}

/**
 * 头像文字：取名字的**第一个字**（中文）或前两个字符（拉丁字母）。
 *
 * 为什么**派生**而不存：
 *
 * ① `name` 本身**不是独立字段** —— 它就是 profile 目录名（= agent id），
 *    见 AGENTS.md「`profile 目录名` = `agent id`」。所以头像也没有独立的源。
 * ② 存一份头像字符串 = 给同一个东西开第二个事实源，两边迟早不同步。
 *
 * ⚠️ 别指望这里"支持改名"：**id 不可改**（id 已经进了记忆，
 * agent 醒来第一条记忆就是拿目录名自我介绍的）。将来若加「昵称」，
 * 那是**记忆层/显示层**的另一个字段，不是改这里的输入。
 */
export function avatarOf(name: string): string {
  if (!name) return "?";
  // 中文/日文/韩文：取第一个字（"阿呆" → "阿"）
  // 拉丁：取前两个字符（"er" → "er"）
  const first = [...name][0];
  if (/[\u4e00-\u9fff\u3040-\u30ff\uac00-\ud7af]/.test(first)) {
    return first;
  }
  return [...name].slice(0, 2).join("");
}

const byId = <T extends { id: string }>(xs: T[], id: string | null) =>
  id === null ? null : (xs.find((x) => x.id === id) ?? null);

/**
 * 造一个**空白 tab**（= 「新标签页」）。
 *
 * ⚠️ id 由调用方给 —— 纯函数不造全局计数器（那样测试就没法断言了）。
 */
export function blankTab(id: TabId): Tab {
  return { id, target: { kind: "blank" } };
}

/**
 * 把一个 tab 指向某个 app —— ⭐ **就地变身，不新建 tab**。
 *
 * 这是本轮修订的**核心动作**：`＋` 开出来的空白 tab，人点了一个 app，
 * 那个 tab 自己变成那个 app，**tab id 不变**。
 *
 * ⚠️ 不要写成「关掉 blank 再 push 一个 app tab」：那样 tab 的位置、
 *    pin、以及将来挂在上面的 per-tab 状态全丢了。
 */
export function openAppInTab(tabs: Tab[], tabId: TabId, appId: string): Tab[] {
  return tabs.map((t) =>
    t.id === tabId ? { ...t, target: { kind: "app", appId } } : t,
  );
}

/**
 * 关掉**一个** tab（按泊位 id）。
 *
 * ⭐ 这是 tab 有独立 id 换来的第一个好处：
 * **同一个 app 开了两个 tab，关一个不会误伤另一个。**
 * （旧写法 `closeTab(appId)` 按 app id 过滤，两个一次全关。）
 */
export function closeTabById(tabs: Tab[], tabId: TabId): Tab[] {
  return tabs.filter((t) => t.id !== tabId);
}

/**
 * 这个 tab 里装的 app（`blank` / 目录里没有 ⇒ `null`）。
 *
 * ⚠️ 目录里没有也要返回 `null`，不能编一个 —— 那可能是一个已经被卸载的 app。
 */
export function appOfTab(tab: Tab, workbenches: Workbench[]): Workbench | null {
  return tab.target.kind === "app" ? byId(workbenches, tab.target.appId) : null;
}

/** 这个 app 现在被开了**几个 tab**（blank 不算）。 */
export function openCount(tabs: Tab[], appId: string): number {
  return tabs.filter((t) => t.target.kind === "app" && t.target.appId === appId).length;
}

/**
 * 这个 app **已经开着**的那个 tab 的泊位 id（没有 ⇒ `null`）。
 *
 * ## 为什么要它（2026-11-23）
 *
 * 给「**让某个 app 出现在眼前**」用（`store.openOrFocusApp`）：
 * 已经有就激活、没有才新建。
 *
 * ⚠️ 跟 `openCount` 是**两个判据不是两个实现**：那个回答「开了几个」（MCP 连接的
 * 生死要靠它算 `0→1` / `n→0`），这个回答「点哪个」。合并成一个会让两边都读不懂。
 *
 * ⚠️ 有多个时返回**第一个**（打开顺序最早的那个）—— `Tab[]` 的顺序就是打开顺序，
 * 那符合直觉：「原来那个」而不是「最近新建那个」。
 */
export function findAppTab(tabs: Tab[], appId: string): TabId | null {
  const hit = tabs.find(
    (t) => t.target.kind === "app" && t.target.appId === appId,
  );
  return hit ? hit.id : null;
}

/**
 * ⭐ **MCP 连接该做什么**（判据③：按 appId 引用计数）。
 *
 * 为什么需要它：tab 有了独立 id 之后，**同一个 app 可以开两个 tab**。
 * 而 MCP 连接的生命属于 **app**，不属于 tab —— 否则：
 *
 *   · 开两个文档 tab，关掉一个 ⇒ 没有就把连接拆了 ⇒ **另外一个的界面立刻死**
 *   · 每开一个 tab 就挂一次 ⇒ 同一个 server 挂两遍
 *
 * 返回 `null` = 不用动（包括「1 → 2」和「2 → 1」）。
 *
 * ⚠️ 只是**纯判断**，不发 IPC：调用方拿到 `"attach"` 才去 `attachWorkbench`。
 *    内置 app（没有 `serverId`）根本不该问这个问题 —— 那是调用方的事。
 */
export function attachmentDelta(
  before: Tab[],
  after: Tab[],
  appId: string,
): "attach" | "detach" | null {
  const b = openCount(before, appId);
  const a = openCount(after, appId);
  if (a === b) return null;
  if (a === 0) return "detach";
  if (b === 0) return "attach"; // 0 → n：第一次挂
  return null; // 1 → 2 / 2 → 1：已经是连着/还连着，不动
}

/**
 * ⭐ 核心：把「界面状态 + 数据」推导成「要渲染什么」。
 *
 * ⚠️ 「收起」**独立计算** —— 切会话时它跟着走，不因状态不同而失效。
 * （踩过的坑：曾把"收起"塞进 state 的三态里 → `no-wb` 不看它 →
 *   收起右栏后切到另一个 agent，右栏又冒出来了。）
 */
export function deriveView(
  ui: UiState,
  agents: Agent[],
  workbenches: Workbench[],
): View {
  const agent = byId(agents, ui.activeAgentId) ?? agents[0] ?? null;

  // ⚠️ **没有 agent 是合法状态**（profiles 目录为空）。
  //    这里返回一个「空视图」，让组件去显示空态 ——
  //    绝不能掉进下面的 `agent.id`（那是 undefined 崩溃）。
  if (agent === null) {
    return {
      agent: null,
      tabs: [],
      active: null,
      activeApp: null,
      collapsed: !ui.wbOpen,
    };
  }

  // ⚠️ 2026-11-22（#844）：这里原来是 `orderTabs(...)`（pin 的排前面）。
  //    pin 废了 ⇒ 那两行排序 100% 不触发，函数一起删了，直接用原始数组。
  //    别在这里留一个只 `return tabs` 的包装 —— 那是给下一个人埋「这里以前有排序」的幻觉。
  const ordered = ui.tabs[agent.id] ?? [];

  const activeId = ui.activeTabByAgent[agent.id] ?? null;
  // 激活的 tab 可能被关掉了 → 回落到第一个（而不是崩掉）
  const active = byId(ordered, activeId) ?? (ordered.length > 0 ? ordered[0] : null);

  return {
    agent,
    tabs: ordered,
    active,
    activeApp: active === null ? null : appOfTab(active, workbenches),
    collapsed: !ui.wbOpen,
  };
}

/**
 * 「打开一个 app」的候选 —— **没开着的**都能开。
 *
 * ⚠️ 跟旧版的区别：旧版过滤 `owner === null`（1:1 约束下已被占用的不可选）；
 * 现在**没有占用这回事**了 —— 同一个 app 可以被多个 agent 同时打开
 * （各一份实例，见 docs/design.md D12 §四）。
 *
 * ⚠️ 传 `Tab[]` 而不是 `string[]`（2026-11-22）：blank tab 不占任何 app，
 * 所以「开着一个空白 tab」时，所有 app 都还在候选里。
 */
export function openCandidates(tabs: Tab[], workbenches: Workbench[]): Workbench[] {
  const openAppIds = tabs
    .map((t) => (t.target.kind === "app" ? t.target.appId : null))
    .filter((id): id is string => id !== null);
  return workbenches.filter((w) => !openAppIds.includes(w.id));
}
