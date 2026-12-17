import type { HubPage, HubQuery, HubSource } from "./source";
import type { HubEntry } from "./types";
import { namespaceAuthor } from "./normalize";

/**
 * 假数据源 —— **验接口和界面，不是验数据**。
 *
 * ⚠️ 为什么是「实现同一个 `HubSource`」而不是写死一个数组导出：
 * 换成官方 registry / 内网 registry 时，前端**一行都不用改**
 * （`FakeHubSource` 与 `OfficialRegistrySource` 对调用方长得一模一样）。
 * 写死数组的话，换源那天你会发现界面到处在直接 import 那个数组。
 *
 * ## 数据从哪来
 *
 * - **形状**：照 `GET /v0/servers` 真实响应归一化后的样子（2026-11-10 实测）
 * - **字段值**：`ai.2kw/mcp-server` / `ai.adside/adside` 那几条的
 *   `environmentVariables` / `headers` 是**逐字抄的真值**（含
 *   「`isRequired` 整个不写 = 可选」这个坑）；其余按各家公开文档填，
 *   identifier 未必逐个核对过 —— 它是假数据，只要**形态齐**就行。
 * - **描述用英文**：真实 registry 的内容是英文，且它是**外部内容**、
 *   永远原样显示（不翻译）。用中文假数据会让 P3 界面误以为「描述可以走 t()」。
 *
 * ## 覆盖的形态（12 条，P3 界面每一种都要能画）
 *
 * | # | 形态 | 例子 |
 * |---|---|---|
 * | 1 | 远程 · 无 env（OAuth 那类） | Sentry / Linear / Notion |
 * | 2 | 远程 · header 可选 + secret | Context7（`isRequired` 缺省） |
 * | 3 | 远程 · header 必填 + secret | GitHub / Gitea |
 * | 4 | 本地包 · 无 env | Filesystem / Playwright / Fetch / Memory / Time |
 * | 5 | 本地包 · env 必填 + secret | Postgres（npm）/ 2kw（npm，另有两条可选） |
 */

const SOURCE_ID = "builtin";

/** 逐字抄自真实 registry 的两条 —— 用来钉住「可选/必填」两种写法的差别 */
/**
 * 夹具不写 `author` —— 它从 `name` 派生（见下面 `FIXTURES` 那行）。
 * 12 条各写一遍是 12 个可能写错的字面量；派生只有一处规则。
 */
type Fixture = Omit<HubEntry, "author">;

// i18n-exempt-start: 夹具假数据 —— tags / 描述都是 registry 里的**数据**，不是界面文案
const FROM_REGISTRY: Fixture[] = [
  {
    name: "ai.adside/adside",
    title: "Adside",
    description:
      "Adside MCP server — manage ad campaigns, creatives and analytics from your AI client.",
    version: "1.0.0",
    // 逐字真值条目不编 auth/tags（那是 fixture 里其他条目的演示字段）
    install: { kind: "remote", url: "https://api.adside.ai/mcp", transport: "http" },
    // 真值：`isRequired: true`, `isSecret: true` —— 装之前必须有 token。
    // ⚠️ 这类值走 **HTTP 头**，不是环境变量。
    env: [
      {
        name: "Authorization",
        description: "Bearer sk_live_... API key from your Adside account",
        required: true,
        secret: true,
        kind: "header",
      },
    ],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "academy.apexai/apex-ai-academy",
    title: "Apex AI Academy",
    description:
      "Apex AI Academy MCP: courses, lessons and learning resources for AI practitioners.",
    version: "1.0.0",
    install: {
      kind: "remote",
      url: "https://apexai.academy/mcp",
      transport: "http",
    },
    // 真值：**没有 `isRequired`**（= 可选）+ `isSecret: true`。
    // 这就是「缺省是可选，不是必填」那条坑的活证据，别把它改成 required: true。
    env: [
      {
        name: "Authorization",
        description:
          "Optional: Bearer <personal apex_ key> for Premium tools. Public tools need no key.",
        required: false,
        secret: true,
        kind: "header",
      },
    ],
    source: SOURCE_ID,
    isLatest: true,
  },
];

/** 其余 10 条：形态照真数据，字段值按各家公开文档填 */
const BY_DOCS: Fixture[] = [
  {
    name: "com.upstash/context7",
    title: "Context7",
    homeUrl: "https://context7.com",
    repositoryUrl: "https://github.com/upstash/context7",
    description:
      "Up-to-date documentation and code examples for any library, injected straight into your prompt.",
    version: "2.1.0",
    auth: "none",
    tags: ["文档", "搜索"],
    install: { kind: "remote", url: "https://mcp.context7.com/mcp", transport: "http" },
    env: [
      {
        name: "CONTEXT7_API_KEY",
        description:
          "Optional — raises the rate limit. Get one at context7.com/dashboard and send it as this header.",
        required: false, // ⚠️ 缺省 = 可选（真数据里 isRequired 整个不写）
        secret: true,
        kind: "header",
      },
    ],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "com.github/github-mcp-server",
    title: "GitHub",
    homeUrl: "https://github.com/github/github-mcp-server",
    repositoryUrl: "https://github.com/github/github-mcp-server",
    description:
      "Repositories, issues, pull requests, Actions and code search on GitHub.",
    version: "0.27.0",
    auth: "api-key",
    tags: ["开发", "代码"],
    install: {
      kind: "remote",
      url: "https://api.githubcopilot.com/mcp",
      transport: "http",
    },
    env: [
      {
        name: "Authorization",
        description:
          "Required unless you sign in via OAuth. Create a token at github.com/settings/tokens with the repo scope.",
        required: true,
        secret: true,
        kind: "header",
      },
    ],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "com.sentry/mcp",
    title: "Sentry",
    description:
      "Issues, errors and traces from Sentry, plus Seer's analysis — sign in with OAuth on first use.",
    version: "1.4.2",
    auth: "OAuth",
    tags: ["监控", "告警"],
    install: { kind: "remote", url: "https://mcp.sentry.dev/mcp", transport: "http" },
    env: [],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "com.linear/mcp",
    title: "Linear",
    description:
      "Find, create and update Linear issues, projects and comments.",
    version: "1.2.0",
    auth: "OAuth",
    tags: ["项目管理"],
    install: { kind: "remote", url: "https://mcp.linear.app/mcp", transport: "http" },
    env: [],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "com.notion/mcp",
    title: "Notion",
    description:
      "Search and edit pages and databases in your Notion workspace.",
    version: "1.0.3",
    auth: "OAuth",
    tags: ["文档", "知识库"],
    install: { kind: "remote", url: "https://mcp.notion.com/mcp", transport: "http" },
    env: [],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "com.gitea/mcp",
    title: "Gitea",
    description:
      "Repositories, issues, pull requests and code search on a self-hosted Gitea instance.",
    version: "0.9.0",
    auth: "api-key",
    tags: ["开发"],
    // 自建实例 ⇒ URL 是按自己域名填的，不是固定地址（P3 界面要能表达这种）
    install: {
      kind: "remote",
      url: "https://gitea.example.com/api/mcp",
      transport: "http",
    },
    env: [
      {
        name: "Authorization",
        description:
          "Required. Generate at Gitea → Settings → Applications and send it as this header.",
        required: true,
        secret: true,
        kind: "header",
      },
    ],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "io.github.modelcontextprotocol/server-filesystem",
    title: "Filesystem",
    description:
      "Read, write and search files, restricted to the folders you allow.",
    version: "2025.9.1",
    install: {
      kind: "package",
      registryType: "npm",
      identifier: "@modelcontextprotocol/server-filesystem",
    },
    env: [],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "com.microsoft/playwright-mcp",
    title: "Playwright",
    description:
      "Drive a real browser: open pages, click, type, and read them through the accessibility tree.",
    version: "0.0.41",
    install: { kind: "package", registryType: "npm", identifier: "@playwright/mcp" },
    env: [],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "io.github.modelcontextprotocol/server-postgres",
    title: "Postgres",
    description: "Read-only queries against a Postgres database, with schema inspection.",
    version: "0.6.2",
    install: {
      kind: "package",
      registryType: "npm",
      identifier: "@modelcontextprotocol/server-postgres",
    },
    env: [
      {
        name: "POSTGRES_URL",
        description:
          "Required. A read-only account is enough — this server only issues SELECT.",
        required: true,
        secret: true,
        kind: "env",
      },
    ],
    source: SOURCE_ID,
    isLatest: true,
  },
  {
    name: "io.github.modelcontextprotocol/server-fetch",
    title: "Fetch",
    description: "Fetch a web page and convert it to Markdown.",
    version: "2025.4.7",
    auth: "none",
    tags: ["搜索"],
    install: {
      kind: "package",
      registryType: "pypi",
      identifier: "mcp-server-fetch",
    },
    env: [],
    source: SOURCE_ID,
    isLatest: true,
  },
];
// i18n-exempt-end

/** 12 条：2 条逐字真值 + 10 条按文档。顺序稳定（界面快照别抖） */
const FIXTURES: HubEntry[] = [...FROM_REGISTRY, ...BY_DOCS].map((e) => ({
  ...e,
  /*
   * ⚠️ **复用 normalize 的提取函数**，不在这里再写一份。
   * 一份逻辑两处写，迟早漂移 —— 那等于用假数据验证了一条真数据不会走的路径。
   */
  author: namespaceAuthor(e.name),
}));

export class FakeHubSource implements HubSource {
  readonly id: string;

  /**
   * ⚠️ **不支持**服务端搜索 —— 它是 12 条内置夹具，没有「服务端」。
   *
   * 声明 `false` 不是为了好看：调用方会因此在拿到结果后走本地
   * `searchEntries`。不声明的话，默认被当成「支持」⇒ 输入什么都不会筛，
   * 界面上就是「搜索框没反应」。
   */
  readonly serverSearch = false;

  constructor(id: string = SOURCE_ID) {
    this.id = id;
  }

  async fetch(q?: HubQuery): Promise<HubPage> {
    // ⚠️ 返回**拷贝**（浅拷贝数组 + 深到 env 那一层）：
    // 界面拿去就地排序 / 改字段时，不能反过来污染这份夹具 ——
    // 那会让你以为「数据就是这样」，而真正的源不会给你这个机会。
    //
    // `source` 在这里**盖成本实例的 id**，不用夹具里写的那个：
    // 源 id 是「这条从哪个源来的」的事实，只有源自己知道。
    // 同一个夹具用 `new FakeHubSource("my-registry")` 跑第二遍时，
    // 界面必须能分清「这是内网的」而不是「跟内置的撞了」。
    // ⚠️ 假数据只有一页 —— `nextCursor: null` 明确表示「没有更多了」，
    // 别用空数组表示到底了（那和「这一页没数据」分不开）。
    void q;
    return {
      entries: FIXTURES.map((e) => ({ ...e, source: this.id, env: e.env.map((v) => ({ ...v })) })),
      nextCursor: null,
      received: FIXTURES.length,
    };
  }
}
