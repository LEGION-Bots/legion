/**
 * IPC 契约（单一事实源）
 *
 * 两半：
 *   - Commands：请求-响应（前端 → 后端，前端发起）
 *   - Events  ：事件流（后端 → 前端，后端主动推）← 流式的重头
 */

// ---------- 请求-响应 ----------

// ---------- 领域类型（前后端共享的形状）----------

/** 一次工具调用 */
export type ToolCall = {
  name: string;
  args: string;
  result?: string;
  status: "running" | "done";
};

/**
 * 一条工具的形状 —— 跟 `legion-core` 的 `ToolDescriptor` **对齐**。
 *
 * ⚠️ 骨架期只有 name + description；**参数 schema 还没加**
 * （core 侧注释：等接内核时补，现在没人消费）。
 */
export type ToolDescriptor = {
  name: string;
  description?: string;
};

/** 一条聊天消息 */
export type ChatMessage = {
  id: string;
  role: "user" | "assistant";
  content: string;
  status: "streaming" | "done" | "error";
  toolCalls: ToolCall[];
  error?: string;
};

/**
 * 从磁盘**发现**到的 agent（= `legion-core` 的 `AgentProfile`）。
 *
 * ⚠️ 跟下面的 `Agent`（UI 要的形状）**不是一回事**：
 * 这个是「**找到的那个人**」，那个是「**列表要显示的那一行**」。
 * 前者是事实，后者要拼上 preview / workbench（那些不在磁盘上）。
 */
export type DiscoveredAgent = {
  /** agent 标识 = profile 名 = 房间名（1:1，同一个东西） */
  id: string;
  /** 显示名（骨架期 = id） */
  name: string;
  /** 它的房间在哪（隔离落点） */
  home: string;
};

/**
 * 一个 **agent**（= 住户）—— 左侧列表的一项。
 *
 * ## ⚠️ 这里叫 `Agent`，**不叫 `Session`**（2026-10-14 定稿）
 *
 * 曾经叫 `Session`，那是**误解**：以为一个 agent 有多段"会话"。
 * 实际 **agent 层没有"会话"概念** —— 一个 profile = 一个 agent = **永远同一个会话**
 * （IDES 源码：*「一个进程 ≈ 一个长对话」*）。
 *
 * 类比（煊）：**你跟妈妈微信聊天，不存在 session** ——
 * 你一直是跟同一个他在同一个聊天框里聊；历史记录只是**聊天记录**，
 * 你可以往回翻，但不代表"那个他"切了另一个 session。
 *
 * ⇒ **聊天记录是"数据层面"的事**（一个日志），不是"领域模型"里的一层。
 *   将来 legion 可能负责记录它；要不要给 agent 一个 `session` 工具去捞自己的记录，**以后再说**。
 */
export interface Agent {
  id: string;
  /** 显示名 */
  name: string;
  /** 头像文字（1-2 字） */
  avatar: string;
  /** 最后一条消息预览（**属于这个 agent 的那一段对话**，不是"某个会话"的） */
  preview: string;
  /** 是否在线 */
  online?: boolean;
  /**
   * ⭐ 这个会话里**打开着**的工作台 tab（复数）。
   *
   * **打开即注册 / 关掉即卸载**（2026-10-16 范式修订）——
   * 它是「会话持有的工作台实例」最直接的状态。
   * 心智模型：**这跟 `mcp manager` 的 `enable` 开关是同一样东西**
   * （打开 = 注册给你，关掉 = disable）。
   *
   * ⚠️ 曾经是 `workbenchId: string | null`（1:1 绑一个主理人）—— 那个模型已废。
   */
  openTabs: string[];
  /**
   * ⭐ 其中被 **pin** 的（`openTabs` 的子集）。
   *
   * pin 是**纯前端属性**：只做两件事 —— **隐藏关闭按钮 + 置顶 tab**（防误关）。
   * 不是机制，不是绑定，不产生任何后端语义。
   */
  pinnedTabs: string[];
}

export interface Commands {
  /** 骨架探针：验证 IPC 链路 */
  greet: {
    args: { name: string };
    result: string;
  };
  /**
   * 应用版本号 —— **App manager 的基础能力**（管家工作台工具面第一项）。
   *
   * 现在住在哪：管理"legion 应用本身"的那个 manager（`lib/managers/app.ts`）。
   */
  getVersion: {
    args: Record<string, never>;
    result: string;
  };
  /**
   * ⭐ **列出所有 agent** —— 扫 `~/.legion/profiles/` **发现**（不是编的）。
   *
   * 真实现：`crates/legion-core`（Rust，能单跑）。快通道里由 mock 返回夹具。
   */
  listAgents: {
    args: Record<string, never>;
    result: { agents: DiscoveredAgent[]; root: string };
  };
  /** 发一条用户消息；后端随后以 agent:stream 事件流回应（Rust 待实现） */
  sendMessage: {
    args: { text: string };
    result: { messageId: string };
  };
  /**
   * 某个 agent 的聊天记录。
   *
   * ⚠️ 参数是 `agentId`，**不是 `sessionId`** —— 一个 agent 就是一段对话，
   * 不需要"会话 id"来定位（见 `Agent` 上方注释）。
   */
  getMessages: {
    args: { agentId: string };
    result: ChatMessage[];
  };
  /**
   * ⭐ **列出平台工具**（D8 的「平台工具集」）—— legion **自己**给 agent 的能力。
   *
   * ## 为什么前端要读它
   *
   * 判据（2026-10-16）：**工具的定义权在平台，前端只是消费者。**
   * 所以设置界面里那个 `legion_theme` 卡片**不该是前端写死的字符串** ——
   * 它得从平台（`PlatformToolset`）来。将来加一条平台工具，
   * 前端**一行不用改**就多出一张卡。
   *
   * ⚠️ **这是第一跳 provider**（甲方案）：做到「**声明 + 注册 + 可见**」。
   * 执行那一跳的**真输入源是 agent**（还没接）—— 硬做就是自己演给自己看。
   *
   * 真实现：`crates/legion-core` 的 `PlatformToolset::legion_default()`。
   */
  listPlatformTools: {
    args: Record<string, never>;
    result: { tools: ToolDescriptor[] };
  };
}

// ---------- 事件流 ----------

/**
 * 一轮对话的流式事件。
 * 用 discriminated union 而不是「一个大对象带可选字段」——
 * 这样 TS 能在 switch 里精确收窄，漏处理一种 case 编译期就报错。
 */
export type AgentStreamEvent =
  | { type: "start"; messageId: string }
  | { type: "delta"; messageId: string; text: string }
  | { type: "tool_call"; messageId: string; name: string; args: string }
  | { type: "tool_result"; messageId: string; name: string; result: string }
  | { type: "done"; messageId: string }
  | { type: "error"; messageId: string; detail: string };

export interface Events {
  "agent:stream": AgentStreamEvent;
}
