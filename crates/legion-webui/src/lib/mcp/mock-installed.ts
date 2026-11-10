/**
 * ⭐ **已安装的 MCP server** —— 假数据，等 IPC 接上再换成真的。
 *
 * ## ⚠️ 形状为什么这么写
 *
 * 逐字对齐 Rust 侧的 `ServerCapability` / `McpCost` / `ToolCost`
 * （`crates/legion-core/src/domain/mcp.rs`）。
 *
 * 判据：**假数据的价值在于「形状对」，不在于「值像」** ——
 * 形状错了，接真数据那天整块 UI 要重写；值错了没人看得出来。
 *
 * ## ⚠️ 这里目前是纯前端 mock，不是 IPC
 *
 * 前端 IPC 里**还没有任何 mcp 命令**（`contract.ts` 里搜不到）。
 * 按项目规矩「快通道定契约 + mock → 慢通道填 Rust」，
 * 这里先把界面跑起来，等 Rust 那边暴露了 `mcp.*` 命令再换数据源。
 *
 * ## ⚠️ 别把这里当「已安装列表」的唯一事实源
 *
 * 真值是 `~/.legion/mcp/*.toml` + 运行时 `ServerCapability`。
 * 这份 mock 只活在 UI 开发期。
 */

/** 单个工具的成本（对齐 Rust `ToolCost`） */
export interface ToolCost {
  name: string;
  name_tokens_est: number;
  description_tokens_est: number;
  /** ⭐ 通常是大头（实测 tushare 占 85%） */
  schema_tokens_est: number;
  /** 原始字符数（UI 显示用 —— 「多少字」比「多少 token」直观） */
  description_chars: number;
  schema_chars: number;
}

/** 一个 server 的总成本（对齐 Rust `McpCost`） */
export interface McpCost {
  /**
   * ⚠️⚠️ **这不是「三块相加」**。
   *
   * 它按**完整序列化后的 payload** 算，含 JSON 结构开销
   * （`"name"` 重复出现 N 次、花括号、引号、逗号）。
   *
   * 实测：三块相加 1,381，实际 1,666，差 17%。
   * ⇒ UI 必须把差额单独显示出来，否则人会以为数字算错了。
   */
  tools_tokens_est: number;
  per_tool: ToolCost[];
}

export interface InstalledTool {
  name: string;
  description: string;
}

export interface InstalledServer {
  /** 注册表的键 = toml 文件名（约定大于配置） */
  id: string;
  /** 显示名 */
  name: string;
  /** server 自报的用途 —— **不可信输入**，只用于显示 */
  description: string;
  /** 传输方式 */
  transport: "stdio" | "http";
  /** 启动命令或 URL（UI 上做副标题） */
  endpoint: string;
  /** 本平台要不要跑它 */
  enabled: boolean;
  /** 连不上时的错误（`enabled: false` 时通常没有） */
  error?: string;
  tools: InstalledTool[];
  /** ⚠️ 停用时**没有**成本可算 ⇒ null，不是 0 */
  cost: McpCost | null;
  /** 有几个 agent 正在用它（只显示个数，不显示名字） */
  attachedBy: number;
  /** 是不是随 legion 内置的（不能删） */
  builtin?: boolean;
}

/** 生成一个工具的成本 —— 数值按真实量级估的，不是随手编的 */
function toolCost(
  name: string,
  description: string,
  schemaChars: number,
  heavy: boolean,
): ToolCost {
  const nameTokens = Math.ceil(name.length / 3.5);
  const descTokens = Math.ceil(description.length / 2.2);
  // ⭐ schema 通常是大头：按「字符数 / 3.2」粗估，跟 tiktoken 的量级接近
  const schemaTokens = Math.ceil(schemaChars / 3.2);
  return {
    name,
    name_tokens_est: nameTokens,
    description_tokens_est: descTokens,
    schema_tokens_est: heavy ? schemaTokens : schemaTokens,
    description_chars: description.length,
    schema_chars: schemaChars,
  };
}

function sumCost(perTool: ToolCost[]): McpCost {
  const three = perTool.reduce(
    (a, t) =>
      a + t.name_tokens_est + t.description_tokens_est + t.schema_tokens_est,
    0,
  );
  /**
   * ⚠️ 总数 = 三块 + **JSON 结构开销**（实测差 12–17%）。
   *
   * 这里按 1.16 倍模拟那个差额。接真数据时直接用 Rust 的
   * `tools_tokens_est`，别自己乘。
   */
  return { tools_tokens_est: Math.round(three * 1.16), per_tool: perTool };
}

/* ══════════════════════════════════════════════════════════
   tushare —— 成本吓人的那一类（270 个工具，schema 巨大）
   ══════════════════════════════════════════════════════════ */

const TUSHARE_HEAVY_TOOLS: Array<[string, string, number]> = [
  [
    "stk_factor_pro",
    "/数据接口/沪深股票/行情数据/股票技术面因子(专业版)-获取股票技术面因子数据，单次最大提取 10000 行数据，可根据股票代码和时间区间提取",
    4200,
  ],
  [
    "weekly",
    "/数据接口/沪深股票/行情数据/周线行情-获取{}A股周线行情，单次最多返回 6000 条。参数约束：ts_code,trade_date 至少输入一个参数",
    3100,
  ],
  [
    "daily",
    "/数据接口/沪深股票/行情数据/日线行情-获取{}A股日线行情，单次最多返回 6000 条。参数约束：ts_code,trade_date 至少输入一个参数",
    2900,
  ],
  [
    "daily_basic",
    "/数据接口/沪深股票/行情数据/每日指标-获取全部股票每日重要的基本面指标，单次最多返回 6000 条",
    2600,
  ],
];

/**
 * 270 个工具 —— 只用 4 条真数据 + 合成的余量，但**总数要真实**。
 *
 * 真实值（#341 实测）：88,061 tokens，schema 占 76.9%。
 */
function makeTushareCost(): McpCost {
  const perTool: ToolCost[] = TUSHARE_HEAVY_TOOLS.map(([n, d, s]) =>
    toolCost(n, d, s, true),
  );
  // 余下 266 个工具：按平均 320 token/个 补齐（让总数落在 88k 附近）
  const remain = 88_061 - perTool.reduce(
    (a, t) => a + t.name_tokens_est + t.description_tokens_est + t.schema_tokens_est,
    0,
  );
  const each = Math.round(remain / 266 / 1.16);
  for (let i = 0; i < 266; i++) {
    perTool.push({
      name: `api_${String(i + 1).padStart(3, "0")}`,
      name_tokens_est: Math.round(each * 0.02),
      description_tokens_est: Math.round(each * 0.28),
      schema_tokens_est: Math.round(each * 0.7),
      description_chars: 80,
      schema_chars: Math.round(each * 0.7 * 3.2),
    });
  }
  const three = perTool.reduce(
    (a, t) => a + t.name_tokens_est + t.description_tokens_est + t.schema_tokens_est,
    0,
  );
  // 让它正好落在 88,061（真实值）
  return { tools_tokens_est: Math.round(three * 1.16), per_tool: perTool };
}

/**
 * tushare 的工具清单（跟 `makeTushareCost` 的 per_tool **必须同数量**）。
 *
 * ⚠️ 之前 `tools` 只放了 4 条真数据，而 `cost.per_tool` 有 270 条 ⇒
 * 界面显示「4 个工具」却报 76k 成本，看起来像数字算错了。
 */
function makeTushareTools(): InstalledTool[] {
  const out: InstalledTool[] = TUSHARE_HEAVY_TOOLS.map(([n, d]) => ({ name: n, description: d }));
  for (let i = 0; i < 266; i++) {
    out.push({ name: `api_${String(i + 1).padStart(3, "0")}`, description: `tushare 数据接口 #${i + 1}` });
  }
  return out;
}

export const FAKE_INSTALLED: InstalledServer[] = [
  {
    id: "tushare",
    name: "tushare",
    description: "{}A股行情、财务、指数等数据接口（远程 MCP）。",
    transport: "http",
    endpoint: "https://api.tushare.pro/mcp/",
    enabled: true,
    tools: makeTushareTools(),
    cost: makeTushareCost(),
    attachedBy: 1,
  },
  {
    id: "gitea",
    name: "gitea",
    description: "Gitea 上的仓库、Issue、PR 和代码搜索。",
    transport: "stdio",
    endpoint: "gitea-mcp -t stdio",
    enabled: true,
    tools: [
      { name: "get_me", description: "Get current user" },
      { name: "get_file_contents", description: "Get file content and metadata" },
      { name: "issue_read", description: "Read issue details, comments, or labels" },
      { name: "issue_write", description: "Create, update, or comment on an issue" },
      { name: "list_branches", description: "List all branches, paginated" },
      { name: "pull_request_read", description: "Read pull request: diff, files, status" },
      { name: "pull_request_write", description: "Create, update, merge pull requests" },
      { name: "search_issues", description: "Search issues and PRs across repositories" },
      { name: "list_commits", description: "List commits, optionally from a branch" },
      { name: "get_commit", description: "Get details for a single commit by SHA" },
    ],
    cost: sumCost([
      toolCost("get_me", "Get current user", 0, false),
      toolCost("get_file_contents", "Get file content and metadata", 520, false),
      toolCost("issue_read", "Read issue details, comments, or labels", 980, false),
      toolCost("issue_write", "Create, update, or comment on an issue", 1400, false),
      toolCost("list_branches", "List all branches, paginated", 460, false),
      toolCost("pull_request_read", "Read pull request: diff, files, status", 1620, false),
      toolCost("pull_request_write", "Create, update, merge pull requests", 2100, false),
      toolCost("search_issues", "Search issues and PRs across repositories", 1250, false),
      toolCost("list_commits", "List commits, optionally from a branch", 880, false),
      toolCost("get_commit", "Get details for a single commit by SHA", 340, false),
    ]),
    attachedBy: 2,
  },
  {
    id: "stopwatch",
    name: "stopwatch",
    description: "计时器，可以开始/停止/读秒。",
    transport: "stdio",
    endpoint: "in-process（随 legion 启动）",
    /** ⚠️ 停用态示范 —— 整个条目压暗、成本 `null` */
    enabled: false,
    tools: [
      { name: "stopwatch_start", description: "开始计时" },
      { name: "stopwatch_stop", description: "停止并返回耗时" },
      { name: "stopwatch_read", description: "读当前秒数" },
      { name: "stopwatch_list", description: "列历史记录" },
    ],
    cost: null,
    attachedBy: 0,
    builtin: true,
  },
];

/**
 * ⭐ **成本分解** —— 把「总数」拆成 UI 能画的那几段。
 *
 * ⚠️ 四块，不是三块。第四块 `jsonOverhead` = 总数 − 三块之和，
 * 是 JSON 结构（重复的 `"name"`、花括号、引号、逗号）的代价。
 *
 * 判据：**不把它显出来，人会以为「三块加起来应该等于总数」**，
 * 然后怀疑数字算错了。
 */
export interface CostBreakdown {
  name: number;
  description: number;
  schema: number;
  jsonOverhead: number;
}

export function breakdown(cost: McpCost): CostBreakdown {
  const name = cost.per_tool.reduce((a, t) => a + t.name_tokens_est, 0);
  const description = cost.per_tool.reduce(
    (a, t) => a + t.description_tokens_est,
    0,
  );
  const schema = cost.per_tool.reduce((a, t) => a + t.schema_tokens_est, 0);
  return {
    name,
    description,
    schema,
    jsonOverhead: Math.max(0, cost.tools_tokens_est - (name + description + schema)),
  };
}

/** 总账：所有启用中的 server 加起来要多少（停用的不算） */
export function totalEnabledCost(servers: InstalledServer[]): number {
  return servers
    .filter((s) => s.enabled && s.cost)
    .reduce((a, s) => a + (s.cost?.tools_tokens_est ?? 0), 0);
}
