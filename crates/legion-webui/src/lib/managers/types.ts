/**
 * 领域对象的**骨架类型** —— 三个 manager 操作的就是这些。
 *
 * ⚠️ 2026-10-14：这是**骨架期**的定义，先占位、把层次留出来。
 *    标了「待拍」的地方是产品决策，没定之前不写死。
 *
 * ## 结构（2026-10-14 定稿）
 *
 * ```
 * agent 侧                          工作台侧
 * Profile（身份/隔离单元）           McpServer（连接单元）
 *    │ ⭐ 1:1（煊定）                  │ 1:N
 * AgentInstance（运行实体）          WorkbenchDef（**发现**到的定义）
 *         （没有 Session 这一层）      │ 1:1（D12 §4）
 *                                    AgentInstance（主理人）
 * ```
 *
 * ## ⭐ 两个纠正（2026-10-14，别再混回去）
 *
 * 1. **agent 层没有「会话」概念** —— 一个 profile = 一个 agent = 永远同一个会话
 *    （IDES 源码：*「一个进程 ≈ 一个长对话」*）。
 *    ⇒ `agent id 就是 session id`，**不是两层**。
 * 2. **影分身不进这里** —— 它是 agent 自己的 subagent 工具（D12 §9：「住哪 = 不存在」）。
 *    只有**外派**（找平级个体 agent）才是住户，而那**是另一个 agent、另一个 profile**。
 *
 * ## ⚠️ 路由的坑（会咬人）
 *
 * MCP **传输层**也有个 `sessionId`（`message-transport.d.ts`：
 * *"Optional session identifier for this transport connection"*）——
 * 它是**每条连接**的，**不是每个 agent 的**。
 * 我们按 server 复用连接 ⇒ 若两个 agent 的工作台来自同一 server，
 * **它们的传输层 sessionId 是同一个**。
 * ⇒ **路由只能靠"谁发的"（bridge/iframe），绝不能用传输层 sessionId。**
 */

// ============ agent 侧 ============

/**
 * Profile —— **身份 / 隔离单元**（D8 说的"房间"，靠它隔离）。
 *
 * 参照 IDES：一个 profile = 一套配置 + 一个数据目录的命名空间。
 *
 * ## ⭐ profile ↔ agent = **1:1**（2026-10-14 煊定）
 *
 * **IDES agent 的设计特点**：一个 profile = 一个 agent = **永远同一个会话**。
 * agent **没有"会话"概念**（源码原话：*「IDES 一个进程 ≈ 一个长对话」*，
 * 进程启动时生成一次 session UUID 复用 —— 见 `hermes-core/src/client.rs`）。
 *
 * ⇒ **1:1 的直接好处**：`agentId` 可以直接当 `profileId` 用，**不用两套 id**。
 *
 * ## ⚠️ 那"影分身"呢？—— **它不在这里**
 *
 * 影分身 = **agent 自己的 subagent / delegate 工具**（D12 §9 原话：「住哪 = **不存在**」）。
 * **平台不管它** —— 它是 agent 的内部事务（"方式"），不是住户（"位置"）。
 *
 * 只有**找一个平级个体 agent 干活**（= **外派 / 外援**）才进住户表，而那**是另一个 agent**，
 * 有自己的 profile。⇒ 影分身**不会**让 profile 变成 1:N。
 */
export type Profile = {
  id: string;
  /** 显示名 */
  name: string;
  /** 隔离的落点（配置目录 / 数据目录）—— 现在只是占位 */
  home?: string;
};

/**
 * 一个 agent 实例（= 住户"能跑的它"）。
 *
 * ⚠️ **没有 `Session` 类型了**（2026-10-14 撤）—— 见下。
 */
export type AgentInstance = {
  id: string;
  /** 1:1 ⇒ 等于 `agentId`（保留一层是为了名字诚实，不引入第二套 id） */
  profileId: string;
  name: string;
  avatar: string;
  online?: boolean;
};

/**
 * ⚠️ **已撤：agent 层没有「会话」这个领域概念**（2026-10-14 煊定）。
 *
 * 曾经的误解：以为 `Session` 和 `Agent` 是两层（一个 agent 多段对话）。
 * 实际：**一个 profile = 一个 agent = 永远同一个会话** ⇒ 「会话」这个轴**不存在**。
 *
 * **那历史存哪**：存储层可以按"一次启动一块"落盘（IDES 就是
 * `data/sessions/<时间戳>_<uuid>.jsonl`）—— 但那是**实现细节**，
 * agent 自己并不持有它，**不进领域模型**（判据：载体可换，本体不丢）。
 *
 * ⇒ 于是：`preview`（最后一条消息）属于**这个 agent 的那一段对话**，
 *   直接挂在 `AgentRow` 上，不经 `Session` 中转。
 */

/** agent manager 对外的一次查询结果（会话列表一行需要的全部信息） */
export type AgentRow = {
  instance: AgentInstance;
  /** 最后一条消息预览 —— 它属于"这个 agent 的那一段对话" */
  preview: string;
  /**
   * ⭐ 它**打开着**的工作台（2026-10-16 起是复数）。
   *
   * ~~原先叫 `workbenchId`（1:1 绑一个主理人）~~ —— 那个模型已废：
   * 工作台**属于会话**，打开即注册、关掉即卸载。
   */
  openTabs: string[];
  /** ⭐ 其中 **pin** 的（纯前端属性；会话行右侧的招牌就是它） */
  pinnedTabs: string[];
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
  /**
   * ⭐ 这个定义**正被哪些 agent 打开着**（2026-10-16 改）。
   *
   * ~~原先叫 `owner`（主理人，单个）~~ —— 那个模型已废。
   * 现在：工作台不"属于"谁，它只是**被某些会话打开着**；
   * **同一个工作台可被多个 agent 同时打开**（各一份实例，见 design.md D12 §四）。
   */
  openedBy: string[];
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
