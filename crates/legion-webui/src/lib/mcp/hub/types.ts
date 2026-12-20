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
  | {
      kind: "package";
      registryType: string;
      identifier: string;
      args?: string[];
      /**
       * `packages[].runtimeArguments` —— 传给**启动器**（npx/uvx…）的参数，
       * 按出现顺序压成命令行 token：
       * `{type:"named", name:"-y"}` → `"-y"`；
       * `{type:"named", name:"-p", value:"sculta-3d"}` → `"-p", "sculta-3d"`；
       * `{type:"positional", value:"x"}` → `"x"`。
       * 带 `variables` 模板（占位符要人填）的整项跳过 —— 解不了就不假装解了。
       *
       * ⚠️ 跟 `args` 分开：`args` 是传给**被启动的那个包**的参数
       * （`packageArguments`），`runtimeArgs` 是传给启动器的。混在一起
       * 顺序就错了（`npx -y sculta-mcp -p sculta-3d` 装不起来）。
       */
      runtimeArgs?: string[];
      /**
       * `packages[].runtimeHint` —— 作者给的启动器线索（实测见过 `npx`）。
       *
       * ⭐ 题词安装要它：只给 `registryType: npm` + 包名，agent 得自己猜
       * 用 npx 还是 node 起；作者写了就照抄，没写就不编。
       */
      runtimeHint?: string;
      /**
       * `packages[].transport.type` —— 实测 `stdio`。原样保留字符串
       * （不认识的类型照抄、不猜，跟 `runtimeHint` 同一条口径）。
       */
      transport?: string;
    };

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
   * 卡片上那张图标的 URL。**可能没有** —— 没有时界面掉回「色块 + 首字母」。
   *
   * ## 两个来源，按可靠性排序（实测 2026-11-21，`/v0/servers?limit=100`）
   *
   * | 来源 | 条数 | 是什么 |
   * |---|---|---|
   * | `server.icons[].src` | 31 / 100 | 作者自己上传/声明的 logo |
   * | GitHub 组织头像 | 24 / 100 | **我们拼的**：`github.com/{owner}.png?size=96`（302 → avatars.githubusercontent.com，实测 200 image/png）|
   * | 两个都没有 | 45 / 100 | 只能色块 |
   *
   * ⇒ 真 logo 覆盖率 **0% → 55%**。
   *
   * ## ⚠️ 为什么必须只认 `https://`
   *
   * registry 是**开放投稿**：任何能提交 `server.json` 的人都能写这个字段。
   * `data:` / `javascript:` 一旦进 `<img src>` 就是注入面。归一化在这里挡死，
   * 而不是指望渲染层记得检查 —— **不可信输入在解析层就该被裁掉**（同本文件顶部那条铁律）。
   *
   * ## ⚠️ 隐私：这张图是**从作者的服务器上取**的
   *
   * 界面每次显示都会把用户 IP 发给那个 server 作者。magpie 为此专门做了
   * 一层代理（`internal/iconproxy`，全走 `usemagpie.ai/api/icon`）。
   * 我们没有自己的代理，所以：
   * - registry 的 `src` —— 只能直连（作者选的域名，无法枚举）
   * - GitHub 头像 —— 只发往 github.com（可枚举的仓库宿主）
   *
   * 不接「任意网站 favicon」那一级：那是把 IP 发给每一个陌生作者换 20% 覆盖率，不值。
   */
  icon?: string;

  /**
   * 产品页的两个外链 —— registry 原始响应里有，但以前归一化时只拿
   * `repository.url` 拼图标就丢了。app store 风格的产品页要用它们做
   * 「源码 / 主页」入口 + 主页 iframe 预览。
   *
   * ⚠️ 跟 `icon` 同一条安全纪律：解析层只认 `https://`。registry 是开放投稿，
   * `javascript:` / `data:` 一旦进 `href` / `iframe src` 就是注入面，
   * 在这里挡死，不指望渲染层记得检查。
   *
   * - `repositoryUrl` ← `server.repository.url`（实测 23/100 有）
   * - `homeUrl` ← `server.websiteUrl`（实测 88/100 有）
   *
   * 没有就是 `undefined` —— 界面据有无决定显不显示那一块，不编一个。
   */
  repositoryUrl?: string;
  homeUrl?: string;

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

  /**
   * dgc 自营 registry 登记的凭据获取方式 ——
   * `_meta["cn.digitego/registry"].auth`（`dgc-token` / `api-key` / `OAuth` / `none`）。
   *
   * ⚠️ **不据此鉴权，也不据此决定走不走 OAuth**：dgc 不拿它鉴权；legion 的
   * OAuth 入口只看运行时 `401 + WWW-Authenticate: Bearer resource_metadata=…`
   * 挑战头（`NeedsAuth`）。声明了 `OAuth` 但对方没发挑战头 ⇒ 照常失败；
   * 反过来声明 `none` 但返 401 ⇒ 仍走 NeedsAuth。
   *
   * ⭐ **但安装时 `dgc-token` 是 `dgcCredential` 的唯一真值**（#1657）：
   * `isDgcTokenAuth`（`mcp/model.ts`，字面等值、跟 `authBadgeLabel` 同一口径）
   * 据此决定 `InstallDialog` 写不写 `dgcCredential: true`、题词追加不追加那句；
   * 落盘后只有带 `dgc_credential` 标记的 server 才注 `X-DGC-Credential`。
   *
   * ⚠️ **原样保留大小写**（`OAuth` 是大写，dgc 侧按字面校验）+ **未知值照常保留**
   * （枚举以后还会扩，未知值照原文显示，不丢整条、不崩）。
   * 官方 registry / 第三方源没有这个字段 ⇒ `undefined`。
   */
  auth?: string;

  /**
   * dgc 自营 registry 的分类标签 —— `_meta["cn.digitego/registry"].tags`。
   *
   * 解析层已经归一遍：trim → 小写 → 去空 → 去重（第三方源 / 脏数据也走这条）。
   * 缺失 = 没打标签 ⇒ `undefined`（**不给空数组** —— 否则和「声明了零个标签」分不开）。
   */
  tags?: string[];
};
