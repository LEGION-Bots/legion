/**
 * 领域对象的**骨架类型** —— 三个 manager 操作的就是这些。
 *
 * ⚠️ 2026-10-14：这是**骨架期**的定义，先占位、把层次留出来。
 *    标了「待拍」的地方是产品决策，没定之前不写死。
 *
 * ## 两侧各三层
 *
 * ```
 * agent 侧                         工作台侧
 * Profile（身份/隔离单元）          McpServer（连接单元）
 *    │ 1:N                            │ 1:N
 * AgentInstance（运行实体）         WorkbenchDef（发现到的定义）
 *    │ 1:N                            │ 1:1（D12 §4）
 * Session（一段对话）               AgentInstance（主理人）
 * ```
 *
 * ## ⚠️ 三个曾经混掉的东西（别再混回去）
 *
 * 1. **`Session` ≠ `Agent`** —— 现在 `ipc/contract.ts` 的 `Session` 和
 *    `workbench/model.ts` 的 `Agent` 是**同一个东西两个名字**（字段几乎逐字相同）。
 *    真正的 `Session` 应该是"一个 agent 的**一段对话**"。
 * 2. **`agentId` ≠ `sessionId`** —— 现在 `getMessages({ sessionId: agentId })`
 *    把两者当同一个，一个 agent 只能有一段对话。
 * 3. **`preview` 不是 agent 的属性** —— 它是"最近那个会话"的属性。
 */

// ============ agent 侧 ============

/**
 * Profile —— **身份 / 隔离单元**（D8 说的"房间"，靠它隔离）。
 *
 * 参照 IDES：一个 profile = 一套配置 + 一个数据目录的命名空间。
 *
 * ⚠️ **待拍**：`profile ↔ agent 实例` 是 1:1 还是 1:N？
 *   倾向 **1:N** —— 因为 D12 §9 的**影分身 = 同一身份多实例**，
 *   正好就是"一个 profile 跑多个实例"（N=1 常态，N>1 影分身）。
 *   而"差遣的 agent"是**另一个 profile**（身份不同）。
 */
export type Profile = {
  id: string;
  /** 显示名 */
  name: string;
  /** 隔离的落点（配置目录 / 数据目录）—— 现在只是占位 */
  home?: string;
};

/** 一个 agent 实例（= 住户"能跑的它"） */
export type AgentInstance = {
  id: string;
  /** 属于哪个 profile（身份） */
  profileId: string;
  name: string;
  avatar: string;
  online?: boolean;
};

/**
 * 一段对话 —— **这才是 `Session`**。
 *
 * 一个 agent 可以有 N 段（不同话题 / 不同时间）。
 */
export type Session = {
  id: string;
  /** 属于哪个 agent 实例 */
  agentId: string;
  /** 一段对话的标题（列表里显示） */
  title: string;
  /** 最后一条消息预览（**它属于会话，不属于 agent**） */
  preview: string;
  updatedAt: number;
};

/** agent manager 对外的一次查询结果（会话列表一行需要的全部信息） */
export type AgentRow = {
  instance: AgentInstance;
  /** 它最近的会话（要有 preview 就靠它） */
  latestSession: Session | null;
  /** 它主理的工作台定义 id；`null` = 没有工作台 */
  workbenchId: string | null;
};

// ============ 工作台侧 ============

/** 一个 MCP server（**连接单元** —— 一个 server 一条连接） */
export type McpServer = {
  id: string;
  url: string;
  /** 显示名（server 自己报的，取不到就用 url） */
  name?: string;
};

/**
 * 一个工作台的**定义** —— 从 `tools/list` **发现**出来的（不是手写的）。
 *
 * ⭐ 天然标识 = `serverUrl` + `tool`；界面面 = `resourceUri`。
 *    （标准里 tool 的 `_meta.ui.resourceUri`；`visibility: ["model","app"]`
 *      就是 D12 说的"两个面"。）
 *
 * ⚠️ 现在 `model.ts` 里的 `Workbench.id = "wb-media"` 是**夹具期的假替身** ——
 *    真实世界里没有这个 id，只有上面那三样。
 */
export type WorkbenchDef = {
  /** = 从 serverUrl + tool 推出来的稳定 id（发现时计算） */
  id: string;
  serverId: string;
  /** 入口工具名 */
  tool: string;
  /** 界面面：`ui://` 资源地址 */
  resourceUri: string;
  /** 显示名（工具的 title，取不到就用工具名） */
  title: string;
  /** 主理人（agent 实例 id）；`null` = 无主理人（D12 §3） */
  owner: string | null;
};

// ============ 运行态（现在住在 lib/workbench/sessions）============

/** 一个工作台**实例**的运行态 —— 连接、握手、快照。**不是定义，是"现在跑成什么样"** */
export type WorkbenchRuntime = {
  workbenchId: string;
  status: "idle" | "connecting" | "ready" | "error";
  message?: string;
  /** ② `update-model-context` 的当前快照（**只有一条**，标准说"覆盖"） */
  context: string | null;
  contextSeq: number;
};
