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
  /**
   * ⭐ 这条工具**带界面**时，界面的 `ui://` 地址（**MCP App 的入口**）。
   *
   * 有它 = 这条工具能当**工作台**打开（D8）。
   * 从 `tools/list` 的 `_meta` 来（Rust 侧已解析好两种写法）。
   *
   * ⚠️ 平台工具**永远没有**（它们没有界面）。
   */
  uiResource?: string;
};

// ---------- MCP（工作台那一路）----------

/** 怎么连一个 MCP server（跟 core 的 `McpTransport` 对齐）。 */
export type McpTransport =
  /** 本地子进程，走 stdin/stdout —— ⚠️ **只有 Rust 做得来**（前端够不到那个 fd） */
  | { kind: "stdio"; command: string; args: string[]; env: [string, string][] }
  /** 远程，走 Streamable HTTP */
  | { kind: "http"; url: string; headers: [string, string][] };

/** 一个 MCP server 的配置（"它是什么、怎么连"）。 */
export type McpServerConfig = {
  id: string;
  name: string;
  transport: McpTransport;
};

/** 一条界面资源（`ui://` 那些）。 */
export type McpUiResource = {
  uri: string;
  mime?: string;
  name?: string;
};

/**
 * 一个 MCP server 的**视图**（配置 + 状态拍平，给前端用）。
 *
 * ⚠️ 判据：前端**不该认识 Rust 的枚举布局**（那是适配器的活 —— 只翻译）。
 * 所以状态是字符串，不是枚举。
 */
export type McpServerView = {
  id: string;
  name: string;
  status: "stopped" | "ready" | "failed";
  /** `status === "failed"` 时的原因（不猜，是 server 给的） */
  error?: string;
  /** 就绪时有：它有哪些工具 */
  tools: ToolDescriptor[];
  /** 就绪时有：它提供哪些界面资源 */
  uiResources: McpUiResource[];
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

  // ============ ⭐ MCP（工作台那一路 —— 真连接、要起进程）============
  //
  // ## 为什么这一组必须在 Rust（2026-10-16 实测）
  //
  // **stdio 型 server 前端物理上连不上** —— 管道 fd 属于 spawn 它的进程，
  // webview 是独立进程，够不到。而 stdio 正是本地 MCP 的主流形态（`npx xxx`）。
  //
  // ⇒ 前端从此**不认识 MCP 原语**（`initialize` / `tools/call`…），只做两件：
  //   ① 渲染 View（iframe）② 收发 `ui/*` 消息。
  //   View 里点按钮调工具那条路：View → postMessage → 前端 → **IPC** → Rust → server。
  //
  // ## ⚠️ 参数名**一律用单字**（id / tool / uri / args / config）
  //
  // 因为**多词参数名的大小写行为没在真 Tauri 里实测过**
  // （命令名那个坑踩过：`listAgents` 必须写 `list_agents`，见 `naming.ts`）。
  // 用单字**结构上避开**这个问题 —— 但**这是规避，不是结论**：
  // 待慢通道实测"参数名到底转不转"，见 todo。
  /** 登记一个 MCP server 的配置（**不启动**）。配置从哪来是未决问题（todo）。 */
  registerMcpServer: {
    args: McpServerConfig;
    result: void;
  };
  /** 注册表：有哪些 server + 各自状态（就绪时带工具/界面资源）。 */
  listMcpServers: {
    args: Record<string, never>;
    result: McpServerView[];
  };
  /** ⭐ **启动**（spawn 子进程 / 建 HTTP 连接）并握手 —— 返回它的能力面。 */
  startMcpServer: {
    args: { id: string };
    result: McpServerView;
  };
  /** 停一个 server（收进程）。配置留着。 */
  stopMcpServer: {
    args: { id: string };
    result: void;
  };
  /**
   * ⭐ 调一个工具 —— **View 里点的按钮走的就是这条**。
   *
   * ⚠️ 返回的是**完整 `CallToolResult`**（`content` 块数组 + 可选
   * `structuredContent`），**不是拼好的字符串** —— 因为拼了就丢结构，
   * 而这是契约（改成 `unknown` 是诚实的：MCP 的形状由协议定，不由我们定）。
   */
  callMcpTool: {
    args: { id: string; tool: string; args: Record<string, unknown> };
    result: unknown;
  };
  /** ⭐ 读一份界面资源（`ui://` → HTML）—— **要交给 iframe 的就是它**。 */
  readMcpUiResource: {
    args: { id: string; uri: string };
    result: { html: string; mime: string };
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
