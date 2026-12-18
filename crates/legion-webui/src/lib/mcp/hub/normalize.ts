import type { EnvSpec, HubEntry, HubInstall } from "./types";

/**
 * 官方 MCP Registry 响应 → 我们的 `HubEntry[]`。
 *
 * ## 一条铁律：这是**解析层**，不可信输入在这里就挡住
 *
 * registry 是任何能提交 server.json 的人写的地方。⇒ **任何字段都可能是
 * 缺的 / 类型不对的 / 故意塞坏的**。所以：
 *
 * - **绝不抛异常** —— 一条坏数据不该让整个列表消失（用户会以为「库里没东西」）
 * - **逐条跳过**，其余照常返回
 * - 连顶层都不是对象 ⇒ 返回 `[]`
 *
 * 不引 zod / valibot：这里要校验的形状只有十几个字段，
 * 手写的守卫比「引库 + 写 schema + 引它的错误类型」少一半代码，且**零依赖**。
 *
 * ## 实测过的形状（2026-11-10，`GET /v0/servers?limit=100`）
 *
 * | 事实 | 数字 |
 * |---|---|
 * | 远程 vs 本地包 | 93 远程 / 11 本地包（4 条两者都有） |
 * | `remotes[].type` | `streamable-http` 97 / `sse` 1 |
 * | `packages[].registryType` | `npm` 33 / `pypi` 1（共 200 条） |
 * | 同 name 多版本 | 107 个 name、48 个重名，每个重名组**恰好 1 条 isLatest=true** |
 * | `remotes[].headers` | 25 条 remote 带，其中部分 `isRequired: true` |
 * | `packages[].packageArguments` | 0 条（schema 里有，数据里没出现） |
 */

type Json = Record<string, unknown>;

function isObj(v: unknown): v is Json {
  // ⚠️ 排除 null 和数组 —— `typeof [] === "object"`，不排就会把数组当对象读属性
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

function str(v: unknown): string | undefined {
  return typeof v === "string" && v.trim() !== "" ? v : undefined;
}

/**
 * 产品页外链只认 `https://` —— 跟 `pickIcon` 同一条纪律。
 *
 * registry 是开放投稿，`javascript:` / `data:` / `http:` 一旦进 `href`
 * 或 iframe 的 `src` 就是注入面。解析层挡死，渲染层就不用记得检查。
 */
function httpsUrl(v: unknown): string | undefined {
  const s = str(v);
  return s && /^https:\/\//i.test(s) ? s : undefined;
}

/** `server.repository.url` —— registry 里是 `{ type, url }` 对象 */
function pickRepositoryUrl(server: Json): string | undefined {
  return isObj(server["repository"])
    ? httpsUrl(server["repository"]["url"])
    : undefined;
}

/** 逐条跳过时怎么让人知道「跳过了一条」—— 见 normalize.test.ts 的断言 */
export type NormalizeStats = {
  /** 输入里 `servers` 的条数（能读出来才有） */
  received: number;
  /** 成功转成 HubEntry 的 */
  accepted: number;
  /** 因为字段缺失 / 类型不对被跳过的 */
  skipped: number;
};

export type NormalizeResult = {
  entries: HubEntry[];
  stats: NormalizeStats;
};

/**
 * 归一化（带计数版本）。界面要用「跳过几条」来解释「为什么比 registry 说少」，
 * 所以真正的实现在这里，`normalizeRegistryResponse` 只是它的 `entries` 投影。
 */
export function normalizeRegistryResponseDetailed(
  raw: unknown,
  sourceId: string,
): NormalizeResult {
  const empty: NormalizeStats = { received: 0, accepted: 0, skipped: 0 };

  if (!isObj(raw)) return { entries: [], stats: empty };
  const servers = raw["servers"];
  if (!Array.isArray(servers)) return { entries: [], stats: empty };

  const entries: HubEntry[] = [];
  let skipped = 0;

  for (const item of servers) {
    const entry = toEntry(item, sourceId);
    if (entry) entries.push(entry);
    else skipped += 1;
  }

  return {
    entries,
    stats: { received: servers.length, accepted: entries.length, skipped },
  };
}

/** 只要结果、不关心统计时用它（P4 接真源多半是这条路） */
export function normalizeRegistryResponse(
  raw: unknown,
  sourceId: string,
): HubEntry[] {
  return normalizeRegistryResponseDetailed(raw, sourceId).entries;
}

/**
 * 从反向 DNS 名字里提出作者 / 组织名。
 *
 * 实测（100 条）：`ai.` 命名空间占 52 个、`ae.` 13、`agency.` 10，
 * 第一段基本都是 TLD 类前缀 ⇒ 去掉它剩下的才是真名字。
 *
 * ```
 * ai.adside/adside            → adside
 * ac.inference.sh/mcp         → inference.sh
 * com.github/x               → github
 * mizan                      → mizan（没有点，原样）
 * ```
 *
 * ⚠️ **`io.github.{owner}` 要剥两段，不是一段**（2026-11-21 修）。
 * 只剥一段会得到 `github.ChromeDevTools` —— 界面上会显示成
 * 「github.」开头的作者名，**看着像个真名字**，比不显示更糟。
 * 实测：`io.github.*` 是 registry 里最大的一撮（`?search=io.github` 100/100），
 * 所以这条不是边角情况。
 *
 * ⚠️ 提取不出就返回空串 —— **不要回退到整个 name**，
 * 那会让界面把 `ai.adside/adside` 整个当作者名显示，比不显示更糟。
 */
export function namespaceAuthor(name: string): string {
  const slash = name.indexOf("/");
  const ns = slash > 0 ? name.slice(0, slash) : name;
  const GITHUB = "io.github.";
  if (ns.startsWith(GITHUB)) {
    const owner = ns.slice(GITHUB.length);
    if (owner) return owner;
  }
  const dot = ns.indexOf(".");
  if (dot <= 0 || dot === ns.length - 1) return ns;
  return ns.slice(dot + 1);
}

/** GitHub 登录名的合法形状 —— 从外部字符串拼进 URL 前必须验（见 `pickIcon`） */
const GH_LOGIN = /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})$/;

/**
 * GitHub owner —— 图标兜底用。先看 `repository.url`（最准），再看 `io.github.{owner}`。
 *
 * 实测：两种线索能盖住 24/100，加上 registry 自带的 31/100 ⇒ 55% 有真 logo。
 */
function githubOwner(server: Json, name: string): string {
  const repo = isObj(server["repository"])
    ? str(server["repository"]["url"])
    : undefined;
  if (repo) {
    const m = /^https?:\/\/(?:www\.)?github\.com\/([^/?#]+)/i.exec(repo);
    if (m?.[1]) return m[1];
  }
  const GITHUB = "io.github.";
  if (name.startsWith(GITHUB)) return name.slice(GITHUB.length).split("/")[0] ?? "";
  return "";
}

/**
 * 给卡片找一张图标。拿不到就是 `undefined` —— **不编一个**（界面掉回色块）。
 *
 * 两级，照 magpie 的做法（`internal/library/market.go:704`）：
 * 1. registry **自带的** `icons[].src` —— 作者自己声明的那张
 * 2. GitHub 组织头像 —— 我们自己拼的
 *
 * magpie 还有第三级（`brandIcons` 手维护表，整个表只有 1 条），
 * 我们不做：一张手维护表会随 registry 增长腐烂，而它只覆盖 1 个 server。
 *
 * ⚠️ 第一级只认 `https://`：registry 是开放投稿，`data:` / `javascript:`
 * 进 `<img src>` 就是注入面。
 */
function pickIcon(server: Json, name: string): string | undefined {
  const icons = server["icons"];
  if (Array.isArray(icons)) {
    for (const ic of icons) {
      if (!isObj(ic)) continue;
      const src = str(ic["src"]);
      if (src && /^https:\/\//i.test(src)) return src;
    }
  }
  const owner = githubOwner(server, name);
  if (GH_LOGIN.test(owner)) return `https://github.com/${owner}.png?size=96`;
  return undefined;
}

function toEntry(item: unknown, sourceId: string): HubEntry | null {
  if (!isObj(item)) return null;
  const server = item["server"];
  if (!isObj(server)) return null;

  // `name` 是去重键，没有它这条就没意义 —— 直接跳过，不编一个假的
  const name = str(server["name"]);
  if (!name) return null;

  // `description` 会进界面甚至 prompt。缺了给空串而不是丢掉整条：
  // 一个可装的 server 不该因为作者没写描述就从列表里消失。
  const description = str(server["description"]) ?? "";

  // `version` 拿不到时有兜底 —— 但它**必须诚实**：写 "unknown" 而不是 "0.0.0"，
  // 后者看起来像个真版本号（「状态陈旧 / 假成功比明确失败更贵」）。
  const version = str(server["version"]) ?? "unknown";

  const install = pickInstall(server);
  // 既没有 remotes 也没有可用的 packages ⇒ 真的不知道该怎么装，跳过
  if (!install) return null;

  return {
    name,
    author: namespaceAuthor(name),
    icon: pickIcon(server, name),
    repositoryUrl: pickRepositoryUrl(server),
    homeUrl: httpsUrl(server["websiteUrl"]),
    title: str(server["title"]),
    description,
    version,
    install,
    env: collectEnv(server),
    source: sourceId,
    isLatest: readIsLatest(item),
    ...readDigitegoMeta(item),
  };
}

/**
 * ⭐ **优先 remotes**（实测 93% 是远程），没有才看 packages。
 *
 * 为什么是这个顺序：两者都有时（实测 4 条），远程装起来是「粘贴一个 URL」，
 * 本地包要选包管理器、可能还要 node/python 环境 —— 对人成本低得多的那条优先。
 * 而且这跟 registry 自己的推荐一致：它先给出的也是 remotes。
 */
function pickInstall(server: Json): HubInstall | null {
  const remotes = server["remotes"];
  if (Array.isArray(remotes)) {
    for (const r of remotes) {
      const install = toRemote(r);
      if (install) return install;
    }
  }

  const packages = server["packages"];
  if (Array.isArray(packages)) {
    for (const p of packages) {
      const install = toPackage(p);
      if (install) return install;
    }
  }

  return null;
}

function toRemote(raw: unknown): HubInstall | null {
  if (!isObj(raw)) return null;
  const url = str(raw["url"]);
  if (!url) return null;

  // 只认实测见过的两种。别的类型（以后可能加）**不猜** —— 猜 transport
  // 猜错的后果是连不上，而报错位置跟真因（一个没听过的类型名）无关。
  const type = str(raw["type"]);
  if (type === "streamable-http") return { kind: "remote", url, transport: "http" };
  if (type === "sse") return { kind: "remote", url, transport: "sse" };
  return null;
}

function toPackage(raw: unknown): HubInstall | null {
  if (!isObj(raw)) return null;
  const registryType = str(raw["registryType"]);
  const identifier = str(raw["identifier"]);
  if (!registryType || !identifier) return null;

  // 两类参数分开收、保序 —— 顺序串了装不起来：
  // - `runtimeArguments` 是传给启动器（npx/uvx）的，如 `-y -p sculta-3d`
  // - `packageArguments`（旧别名 `arguments`）是传给包的，如 `sculta-mcp`
  // 2026-12-18 实测 dgc registry 的 sculta 条目（schema 2025-12-11）两类都有。
  const runtimeArgs = flattenArguments(raw["runtimeArguments"]);
  const args =
    flattenArguments(raw["packageArguments"]) ?? flattenArguments(raw["arguments"]);

  // 题词安装要这两条线索（#1604 补全）：作者写的启动器（npx/uvx…）和
  // transport.type（stdio）。都是可选字符串：拿不到就不放字段，不编。
  const runtimeHint = str(raw["runtimeHint"]);
  const transportRaw = raw["transport"];
  const transport = isObj(transportRaw) ? str(transportRaw["type"]) : undefined;

  return {
    kind: "package",
    registryType,
    identifier,
    ...(runtimeArgs ? { runtimeArgs } : {}),
    ...(args ? { args } : {}),
    ...(runtimeHint ? { runtimeHint } : {}),
    ...(transport ? { transport } : {}),
  };
}

/**
 * schema 的 `Argument[]`（`runtimeArguments` / `packageArguments`）→ 命令行 token。
 *
 * - `positional` → `[value]`
 * - `named` → `[name]` 或 `[name, value]`
 * - 带 `variables` 模板（占位符要人填）的整项跳过
 * - 其它类型 / 非对象 / 空串 → 跳过
 *
 * 只做这一层：不展开变量、不猜类型。导出给 `model.ts` 的
 * `fromRegistryEntry` 用 —— 那一份吃的是**未归一化**的原始 JSON，拼法得是同一套。
 */
export function flattenArguments(raw: unknown): string[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const out: string[] = [];
  for (const a of raw) {
    if (!isObj(a)) continue;
    if (a["variables"] !== undefined) continue;
    const t = a["type"];
    if (t === "positional") {
      const v = str(a["value"]);
      if (v) out.push(v);
    } else if (t === "named") {
      const name = str(a["name"]);
      if (!name) continue;
      out.push(name);
      const v = str(a["value"]);
      if (v) out.push(v);
    }
  }
  return out.length > 0 ? out : undefined;
}

/**
 * 收集「装之前要填的东西」，**两条来源都收**：
 * `packages[].environmentVariables`（注入进程环境）和 `remotes[].headers`（注入 HTTP 头）。
 *
 * 后者是任务说明里漏掉的一段（说明写「remotes 没有 env」）——
 * 实测 200 条里 25 条 remote 带 headers，`ai.adside/adside` 的 `Authorization`
 * 还是必填 + secret。不处理就等于「界面说不用填，装完 401」。
 */
function collectEnv(server: Json): EnvSpec[] {
  const out: EnvSpec[] = [];

  for (const p of asArray(server["packages"])) {
    for (const v of asArray(isObj(p) ? p["environmentVariables"] : undefined)) {
      const spec = toEnvSpec(v, "env");
      if (spec) out.push(spec);
    }
  }

  for (const r of asArray(server["remotes"])) {
    for (const h of asArray(isObj(r) ? r["headers"] : undefined)) {
      const spec = toEnvSpec(h, "header");
      if (spec) out.push(spec);
    }
  }

  return out;
}

function asArray(v: unknown): unknown[] {
  return Array.isArray(v) ? v : [];
}

function toEnvSpec(raw: unknown, kind: EnvSpec["kind"]): EnvSpec | null {
  if (!isObj(raw)) return null;
  const name = str(raw["name"]);
  if (!name) return null; // 没名字就没法注入，跳过

  return {
    name,
    description: str(raw["description"]),
    // ⚠️⚠️ **缺省是可选，不是必填**。实测：可选项整个不写 `isRequired`。
    // 弄反的后果是界面把可选项标成必填，用户被挡住。
    required: raw["isRequired"] === true,
    // `isSecret` 只认真正的 `true`：类型不对（比如字符串 "true"）时**选保守那侧**
    // —— 当成 secret 只会多引用一次 `${secret:}`，当成明文则是把 token 写进配置。
    secret: raw["isSecret"] === true,
    kind,
  };
}

/**
 * `_meta["io.modelcontextprotocol.registry/official"].isLatest`
 *
 * 三条语义要分清：`true` / `false` / **`undefined`（这个源不提供）**。
 * 把 `undefined` 当 `false` 会让自定义 registry 的条目在去重时**永远输给**
 * 官方源的同名条目 —— 而那可能是个完全不同的 server。
 */
function readIsLatest(item: Json): boolean | undefined {
  const meta = item["_meta"];
  if (!isObj(meta)) return undefined;
  const official = meta["io.modelcontextprotocol.registry/official"];
  if (!isObj(official)) return undefined;
  const v = official["isLatest"];
  return typeof v === "boolean" ? v : undefined;
}

/** dgc 自营 registry 扩展块在 `_meta` 里的键名 */
const DIGITEGO_META = "cn.digitego/registry";
/** dgc 侧 tags 上界（跟 dgc 校验同一组数字）：防恶意 / 脏数据把界面撑垮 */
const TAGS_MAX_COUNT = 8;
const TAG_MAX_LEN = 20;

/**
 * `_meta["cn.digitego/registry"]` → `{ auth?, tags? }`。
 *
 * 这是 dgc 自营 registry 的**私有扩展**（官方 schema 没有）：
 * - `auth` —— 凭据获取方式（`dgc-token` / `api-key` / `OAuth` / `none`）。
 *   **只做展示**，原样保留（大小写敏感：`OAuth` 是大写）；未知值也保留原文，
 *   将来枚举再扩时照常显示，不丢整条。
 * - `tags` —— 分类标签（字符串数组，可选）。解析层再归一一次：
 *   trim → 小写 → 去空 → 去重；非字符串 / 超界（>8 个或单个 >20 字）丢掉。
 *   没有 / 空数组 ⇒ `undefined`（「没打标签」和「零个标签」不能长得不一样）。
 *
 * ⚠️ **整块是外部输入**：`_meta` 缺失、不是对象、类型不对都不能抛 ——
 * 一律当作「未声明」。未知键（`price` 之类）不读也不报。
 */
function readDigitegoMeta(item: Json): { auth?: string; tags?: string[] } {
  const meta = item["_meta"];
  if (!isObj(meta)) return {};
  const ext = meta[DIGITEGO_META];
  if (!isObj(ext)) return {};

  const authRaw = ext["auth"];
  const auth = typeof authRaw === "string" && authRaw.trim() !== "" ? authRaw.trim() : undefined;

  const rawTags = ext["tags"];
  let tags: string[] | undefined;
  if (Array.isArray(rawTags)) {
    const out: string[] = [];
    const seen = new Set<string>();
    for (const raw of rawTags) {
      if (typeof raw !== "string") continue;
      const tag = raw.trim().toLowerCase();
      if (!tag || tag.length > TAG_MAX_LEN || seen.has(tag)) continue;
      seen.add(tag);
      out.push(tag);
      if (out.length >= TAGS_MAX_COUNT) break;
    }
    if (out.length > 0) tags = out;
  }

  return { ...(auth ? { auth } : {}), ...(tags ? { tags } : {}) };
}
