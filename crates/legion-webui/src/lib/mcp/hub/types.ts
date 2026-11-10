/**
 * MCP Hub 的**归一化形状** —— 「外部 registry 里有什么可装的」的统一表示。
 *
 * ## 真值分层（混了就会喂错人）
 *
 * | 层 | 真值性 | 谁能读 |
 * |---|---|---|
 * | **Hub**（本文件） | 外部 registry，**会过期、不可信** | 只给人看（界面） |
 * | **Installed**（`~/.legion/mcp/*.toml`） | 用户资产、真值 | 平台 |
 * | **Runtime**（内存） | 真值 | 平台 |
 *
 * ⇒ `HubEntry` **永远不能直接喂给 agent**。要装，得先落成本地 toml（P2），
 * 再由 `McpManager` 走现有安装路径。这条不是洁癖：Hub 里的一条数据是
 * **任何一个能往 registry 发东西的人**写的 —— 包括那个 `description`，
 * 它最终会进 prompt。
 *
 * ## 本阶段边界
 *
 * 只做「把 HTTP 响应转成 HubEntry」的**纯函数**。启动/停止归 `McpManager`，
 * 已装列表归 `McpManager.list()`，写 toml 归现有安装路径 —— 这里一概不碰。
 */

/**
 * 一个「装它之前得先填的东西」。
 *
 * ⚠️ `required: isRequired ?? false` —— **缺省是可选，不是必填**。
 * 这条实测抓过：官方 registry 的 `environmentVariables[]` 里，可选项
 * **整个不写 `isRequired`**，而不是 `isRequired: false`。
 * 弄反的后果是界面把可选项标成必填，用户被挡住装不进去。
 */
export type EnvSpec = {
  name: string;
  /** ⭐ 「去哪拿 · 怎么发」—— server 作者写的，直接给用户看（不可信，只展示） */
  description?: string;
  /** ⚠️ `isRequired ?? false`（缺省 = 可选） */
  required: boolean;
  /** `isSecret` ⇒ 决定要不要走 `${secret:名字}` 引用，而不是写明文 */
  secret: boolean;
  /**
   * 这个值注到哪 —— **不是同一个东西**，别当同义词。
   *
   * - `"env"`：进程环境变量（`packages[].environmentVariables`）
   * - `"header"`：HTTP 请求头（`remotes[].headers`）
   *
   * ⚠️ 为什么要有这个字段（实测依据）：任务说明里写「remotes 没有 env」，
   * 但抓 200 条真实数据后有 **25 条 remote 带 `headers`**，其中
   * `ai.adside/adside` 的 `Authorization` 是 `isRequired: true` + `isSecret: true`。
   * 不区分就等于把「装之前必须有 token」错误地抹成「什么都不用填」，
   * 用户装完直接 401，而界面全程没提过要 token。
   * 判据：**同一个字段不能背两种语义**（AGENTS.md）⇒ 显式拆开，
   * 且**必填而非可选** —— 可选会让人忘了处理 header 那一路。
   */
  kind: "env" | "header";
};

/**
 * 怎么装。只认这两种 —— 实测 200 条真实数据里 `packages[].registryType`
 * 只出现过 `npm` 和 `pypi`，`remotes[].type` 只出现过 `streamable-http` 和 `sse`。
 */
export type HubInstall =
  | { kind: "remote"; url: string; transport: "http" | "sse" }
  | { kind: "package"; registryType: string; identifier: string; args?: string[] };

export type HubEntry = {
  /** 反向 DNS（如 `ai.2kw/mcp-server`），registry 全局唯一 ⇒ **去重键** */
  name: string;
  title?: string;
  description: string;
  version: string;
  install: HubInstall;
  env: EnvSpec[];
  /**
   * 作者 / 组织名 —— **从 `name` 的命名空间提取**（`ai.adside/adside` → `adside`）。
   *
   * ⚠️ registry **没有 author 字段**（实测 100 条，server 对象的 key 只有
   * `name/title/description/version/remotes/packages/icons/repository/websiteUrl`）。
   * 命名空间是唯一稳定的作者线索。
   *
   * 提取规则：取 `/` 左边，去掉反向 DNS 的第一段（`ai.` / `com.` / `ac.` …）。
   * 实测 100 条里 91 个唯一命名空间，`ai.` 占 52 个 ⇒ 这条规则能捞出真名字。
   *
   * 拿不到就是空串 —— **别编一个**（「未知」比假作者名诚实）。
   */
  author: string;

  /** 哪个 registry 来的（多源时界面要显示「这堆东西哪来的」） */
  source: string;
  /**
   * registry 自己判定的「这是不是最新版本」，**只用于去重择优，不上屏**。
   *
   * - `true` / `false`：响应里带了 `_meta…official.isLatest`
   * - `undefined`：那个源压根不提供（自定义 registry）⇒ 未知，不是「旧」
   *
   * ⚠️ 归一化**不丢**非最新版本：官方 registry 一个 `name` 常常有 3~4 个版本
   * （实测 200 条里 107 个 name、48 个重名），丢了就没法在 `merge` 里
   * 说清「同名冲突」是什么情况。择优交给 `mergeEntries` 一处做。
   */
  isLatest?: boolean;
};
