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
 *   ① 会话开了哪些 tab    →  `tabs`（空 = **blank**：右侧给欢迎页去开）
 *   ② 右栏收起 / 展开     →  与 ① **正交**，任何状态都尊重它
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
  /** 内建演示内容（无 `mcp` 时用） */
  demo?: WorkbenchDemo;
  /** 真 MCP App：交给宿主（lib/workbench/host.ts）连接 + 握手 + 喂数据 */
  /**
   * 它作为一个 **MCP App** 的出处（没有 = 内建占位工作台）。
   *
   * ⚠️ 只有 `serverId` + `tool` —— View 的 `ui://` 地址是从 `tools/list`
   * **发现**出来的，不在这里手写（曾经有个 `viewUrl`，是夹具期的假替身）。
   *
   * ⭐ 2026-10-16：`serverUrl` → **`serverId`**（MCP 连接搬 Rust 后，
   * 前端只知道"哪个 server"（注册表里的键），不知道"怎么连"——那是 Rust 的事）。
   */
  mcp?: { serverId: string; tool: string };
};

/** 内建演示内容（快通道用；真工作台由 MCP App 自己渲染） */
export type WorkbenchDemo = {
  sub: string;
  stats: { k: string; v: string }[];
  listHead: string;
  /** 列表行：一行文字 + 右侧角标（模拟第三方页面的内容，i18n 豁免） */
  rows: { text: string; badge: string; tone?: "up" | "down" }[];
  /** 「求帮忙」文案（`ui/message` 的触发点） */
  ask: string;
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
  /** 每个 agent **打开着**的工作台（打开即注册） */
  openTabs: Record<string, string[]>;
  /** 每个 agent **pin** 的工作台（`openTabs` 的子集） */
  pinnedTabs: Record<string, string[]>;
  /** 每个 agent 当前**激活**的 tab */
  activeTabByAgent: Record<string, string | null>;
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
  /** 这个会话打开着的工作台（已排序：**pin 的在前**） */
  tabs: Workbench[];
  /** 其中 pin 了的工作台 id（tab 渲染要据此决定"有没有 ✕"） */
  pinnedIds: string[];
  /** 当前激活的那个（`null` = 没有开任何 tab） */
  active: Workbench | null;
  /** ⭐ 空会话：没有打开任何工作台 ⇒ 右侧给 **blank 欢迎页**（像浏览器新标签页） */
  blank: boolean;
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
 * | `openTabs` / `pinnedTabs` | 会话状态 | **`[]`**（真的还没开任何工作台） |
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
    pinnedTabs: [],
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
 * ⭐ tab 顺序：**pin 的在前**（其余保持用户打开的先后顺序）。
 *
 * 这是 pin 的第二个语义（第一个是"隐藏关闭按钮"）——
 * 归一的规则放在这里，组件不自己排。
 */
export function orderTabs(open: string[], pinned: string[]): string[] {
  const p = open.filter((id) => pinned.includes(id));
  const rest = open.filter((id) => !pinned.includes(id));
  return [...p, ...rest];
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
      pinnedIds: [],
      active: null,
      blank: true,
      collapsed: !ui.wbOpen,
    };
  }

  const openIds = ui.openTabs[agent.id] ?? [];
  const pinnedIds = (ui.pinnedTabs[agent.id] ?? []).filter((id) => openIds.includes(id));

  const ordered = orderTabs(openIds, pinnedIds)
    .map((id) => byId(workbenches, id))
    .filter((w): w is Workbench => w !== null);

  const activeId = ui.activeTabByAgent[agent.id] ?? null;
  // 激活的 tab 可能被关掉了 → 回落到第一个（而不是崩掉）
  const active =
    byId(ordered, activeId) ?? (ordered.length > 0 ? ordered[0] : null);

  return {
    agent,
    tabs: ordered,
    pinnedIds,
    active,
    blank: ordered.length === 0,
    collapsed: !ui.wbOpen,
  };
}

/**
 * 会话行右侧的小图标：这个 agent **pin** 的工作台（badge）。
 *
 * ⚠️ 只看 **pin** 的，不看所有打开的 —— 那一行很窄，
 * 要回答的是「这个会话的**招牌**是什么」，不是「它开了几个 tab」。
 */
export function pinnedBadges(a: Agent, workbenches: Workbench[]): string[] {
  return (a.pinnedTabs ?? [])
    .map((id) => byId(workbenches, id)?.badge)
    .filter((b): b is string => !!b);
}

/**
 * 「打开一个工作台」的候选 —— **没开着**的都能开。
 *
 * ⚠️ 跟旧版的区别：旧版过滤 `owner === null`（1:1 约束下已被占用的不可选）；
 * 现在**没有占用这回事**了 —— 同一个工作台可以被多个 agent 同时打开
 * （各一份实例，见 docs/design.md D12 §四）。
 */
export function openCandidates(openIds: string[], workbenches: Workbench[]): Workbench[] {
  return workbenches.filter((w) => !openIds.includes(w.id));
}
