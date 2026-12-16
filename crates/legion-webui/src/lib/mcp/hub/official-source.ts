import type { HubPage, HubQuery, HubSource } from "./source";
import type { HubEntry } from "./types";
import { normalizeRegistryResponseDetailed } from "./normalize";

/**
 * ⭐ **MCP Registry 源**（官方 spec 形状）—— 默认地址指向 `registry.modelcontextprotocol.io`。
 *
 * ## ⚠️ 它现在是**通用**的「按官方 spec 形状的 registry 源」
 *
 * 2026-12-16：社区官方 registry 下线（煊），默认清单里的内置源换成了
 * **dgc 自营 registry**（issue #1573）；用户自定义的订阅源
 * 也走同一个类 —— 只要 `baseUrl` 兼容这套 spec 形状。
 * → 每个订阅源传自己的 `id` / `name` / `baseUrl`（见 `store.svelte.ts`）。
 *
 * ## ⚠️ `version=latest` 不能省（实测，2026-11-10，官方 registry）
 *
 * ```
 * ?limit=100                → 100 条，只有 59 个唯一 name（41% 是旧版本）
 * ?limit=100&version=latest → 100 条，100 个唯一 name ✅
 * ```
 *
 * ⚠️ `latest=true` / `onlyLatest=true` 这些**看着像**的参数**全部无效**
 * （返回跟不带参数一模一样）。只有 `version=latest` 有效。
 *
 * **后果**：分页拉取时不带它，最新版会藏在后面的页里 ——
 * 用户看到旧版本，而且**不会自愈**（下次刷新还是按游标顺序来）。
 *
 * ## 规模和可达性（官方 registry 实测，2026-11-10）
 *
 * 1200+ 唯一 server / 每页 100 条 77 KB / 2.2 秒 ⇒ **必须增量拉**。
 * 国内联通线直连 1.2–2.0 秒（3 连测全通）——但那条不能推广成「全国都通」，
 * 所以失败时的错误提示要说人话（「可能被网络挡了」），不能只说「请求失败」。
 */

const BASE = "https://registry.modelcontextprotocol.io/v0/servers";

/**
 * ⭐ **dgc 自营 MCP registry 的读面地址**（issue #1573）—— **构建期从环境变量注入**，
 * 仓库源码里**不写字面量**。
 *
 * 值的来路（`.gitea/workflows/release.yaml`）：
 *   Gitea 仓库变量 `vars.DGC_MCP_REGISTRY_URL`
 *     → 工作流 env `VITE_DGC_MCP_REGISTRY_URL`
 *     → `npm run build` 时 vite 把 `VITE_*` 烙进 `import.meta.env`
 *     → 这里的 `dgcRegistryUrl()`。
 *
 * ⚠️ **不暴露**（煊 2026-12-16：自营地址不要暴露，会被攻击）：
 * - 不写进 `registries.toml`（`Registry::builtin()` 的 `url` 是 `None`）
 * - 不过 IPC（`listMcpRegistries` 返回的 `builtin.url` 是 `null`）
 * - 不上订阅页（内置那行不显示地址）
 * - **不入仓库源码**（构建期注入，见上）
 *
 * 前端见到 `id == "builtin"` 且 `url == null` 时，用这个函数拼 baseUrl
 * （见 `store.svelte.ts` 的 `activeSources()`）。
 *
 * 没注入（空串）⇒ 源照建、`fetch()` 抛「没配置地址」—— 不静默当「源里没东西」。
 * dev / 快通道要真打 dgc registry：shell 里 `export VITE_DGC_MCP_REGISTRY_URL=<地址>`，
 * 或写进 `crates/legion-webui/.env`（已 gitignore）。
 *
 * 形状对齐官方 MCP registry spec（`/v0.1/servers` 是 spec 规定的路径，别改）。
 * 免鉴权、公开只读。2026-12-16 上线。
 */
export function dgcRegistryUrl(): string {
  return (import.meta.env.VITE_DGC_MCP_REGISTRY_URL ?? "").trim().replace(/\/+$/, "");
}

/** 每页条数。100 是实测「77 KB / 2.2s」的平衡点 —— 再大单页就慢得难受 */
const PAGE_SIZE = 100;

/** 单次请求超时。实测最慢 2.0 秒，给 15 秒余量（弱网 / 首次 TLS 握手） */
const TIMEOUT_MS = 15_000;

export interface OfficialRegistryOptions {
  /**
   * 基地址。
   *
   * ⚠️ 允许覆盖不是「多余的灵活」—— 它是**自建仓的入口**：
   * 订阅源列表里的每个 `url` 都从这里进来（dgc 自营 / 用户自加）。
   */
  baseUrl?: string;
  /**
   * 源 id（= 订阅源 `registry.id`）。
   *
   * `HubEntry.source` 记它 —— 界面靠它区分「这条从哪个源来的」、
   * `markMcpRegistryFetched` 也靠它回写「上次拉取」。
   * 缺省 `"official"`（旧单源时代的默认）。
   */
  id?: string;
  /** 错误提示里用的显示名（如「精选」「公司内网」）；缺省「官方 MCP Registry」 */
  name?: string;
  /** 覆盖 fetch 实现（单测注入假 HTTP，不碰真网络） */
  fetchImpl?: typeof fetch;
}

export class OfficialRegistrySource implements HubSource {
  readonly id: string;

  /** 错误文案里的名字（「连不上 <name>」）—— 自定义源也要说清是哪个源 */
  private readonly name: string;

  /**
   * 官方 registry **支持**服务端搜索（`?search=`）。
   *
   * ## ⚠️ 但它**只搜 name**（2026-11-21 实测 100 条逐条比对）
   *
   * | 查询 | 结果 |
   * |---|---|
   * | `search=github` | 100 条，**100 条的 name 里都含 github**（title/desc 0 条）|
   * | `search=fact-checked`（只在 `academy.apexai` 的 description 里） | **0 条** |
   * | `search=database postgres` | 0 条（不是 AND，是整串子串匹配）|
   * | `search=GitHub` / `github` | 都是 100 条 ⇒ 大小写不敏感 |
   *
   * 所以界面上的 placeholder 写的是「按名称搜索」。
   * 写成「搜索 MCP 服务器」会让人以为描述也能搜 —— 那是 **本平台不支持的承诺**。
   */
  readonly serverSearch = true;

  private readonly baseUrl: string;
  private readonly doFetch: typeof fetch;

  constructor(opts: OfficialRegistryOptions = {}) {
    this.id = opts.id ?? "official";
    this.name = opts.name ?? "官方 MCP Registry";
    this.baseUrl = opts.baseUrl ?? BASE;
    this.doFetch = opts.fetchImpl ?? globalThis.fetch.bind(globalThis);
  }

  async fetch(q?: HubQuery): Promise<HubPage> {
    /*
     * ⚠️ `baseUrl` 是空串（构建期没注入 `VITE_DGC_MCP_REGISTRY_URL`）时，
     * 别让它跌进 `new URL("")` —— 那会抛出一句 `Invalid URL`（看不懂）。
     * 也不能静默当「这个源里没有东西」—— 如实说没配地址。
     */
    if (!this.baseUrl) {
      throw new Error(
        this.name + " 没配置地址（构建时没注入 VITE_DGC_MCP_REGISTRY_URL）",
      );
    }
    const url = this.buildUrl(q);

    let raw: unknown;
    try {
      const res = await this.doFetch(url, {
        headers: { accept: "application/json" },
        signal: AbortSignal.timeout(TIMEOUT_MS),
      });

      if (!res.ok) {
        /**
         * ⚠️ 不把 HTTP 错误吞成空数组 —— 那等于说「这个源里什么都没有」，
         * 用户会以为生态是空的，而不是「网没通」。
         */
        throw new Error(
          this.name + " 返回 HTTP " + res.status + " " + res.statusText +
          "（" + url + "）",
        );
      }

      raw = await res.json();
    } catch (e) {
      /**
       * ⚠️ 网络层失败要说人话。
       *
       * 实测：国内部分线路会被挡（我们这条联通线是通的，但不保证所有）。
       * 报「请求失败」用户没法定位；要能分清「被挡了」和「服务挂了」。
       */
      const msg = e instanceof Error ? e.message : String(e);
      if (msg.includes("TimeoutError") || msg.includes("aborted")) {
        throw new Error(
          "连接" + this.name + " 超时（" + TIMEOUT_MS / 1000 + " 秒）——" +
          "网络可能不通，或这个源被挡住了",
        );
      }
      throw new Error("连不上" + this.name + "：" + msg);
    }

    /*
     * 归一化交给 P1 那个纯函数（有单测）。
     * ⚠️ 这里**不重复实现**一遍解析 —— 一份逻辑两处写，迟早漂移。
     */
    const result = normalizeRegistryResponseDetailed(raw, this.id);

    const meta = isObj(raw) && isObj(raw["metadata"]) ? raw["metadata"] : {};
    const next = meta["nextCursor"];

    return {
      entries: result.entries,
      nextCursor: typeof next === "string" && next.length > 0 ? next : null,
      received: result.stats.received,
    };
  }

  private buildUrl(q?: HubQuery): string {
    const u = new URL(this.baseUrl);
    // ⚠️⚠️ 必须有它，理由见文件头
    u.searchParams.set("version", "latest");
    u.searchParams.set("limit", String(PAGE_SIZE));
    /*
     * ⚠️ **空串不能写进 URL**（2026-11-21 实测）：
     * `?search=` 和「不带 search」服务端行为一样，但那只今天 ——
     * 一旦它改成「空串 = 搜空字符串 = 0 条」，搜索框一清空就变空白页。
     * 判据：**不把「不筛」写成「筛一个空值」**。
     */
    const term = (q?.query ?? "").trim();
    if (term.length > 0) u.searchParams.set("search", term);
    const cursor = q?.cursor;
    if (cursor) u.searchParams.set("cursor", cursor);
    return u.toString();
  }
}

function isObj(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/**
 * ⭐ **内置源的定义** —— 编译进二进制，用户删不掉。
 *
 * 判据：「不可删」的意思是**不能从订阅列表里删掉**，不是「断网也能用」。
 * 断网那半截由 P3 的「旧缓存 + 明说这是旧的」处理。
 */
export const OFFICIAL_SOURCE_ID = "official";
