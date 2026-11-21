import type { HubPage, HubQuery, HubSource } from "./source";
import type { HubEntry } from "./types";
import { normalizeRegistryResponseDetailed } from "./normalize";

/**
 * ⭐ **官方 MCP Registry** —— `registry.modelcontextprotocol.io`。
 *
 * ## ⚠️ 这是「基础仓」，不是我们的仓
 *
 * 定位（煊 2026-11-10）：官方 registry 用来**填充生态**，
 * 不然装 MCP 那栏空空如也。等上线后跟 ten 建自己的官方仓专门放我们的 MCP，
 * **在那之前先蹭着这个**。
 *
 * ⇒ 所以它必须是**可替换的**：换源时前端一行都不用改（`HubSource` 接口保证）。
 *
 * ## ⚠️⚠️ `version=latest` 不能省（实测，2026-11-10）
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
 * ## 国内可达性（实测，关梯子后）
 *
 * 广州联通直连：HTTP 200，**1.2–2.0 秒**，连测 3 次全通。
 * ⚠️ 一条线路的一次实测，不能推广成「全国都通」——
 * 所以失败时的错误提示要说人话（「可能被网络挡了」），不能只说「请求失败」。
 *
 * ## 规模（实测）
 *
 * 1200+ 唯一 server / 每页 100 条 77 KB / 2.2 秒 ⇒ **必须增量拉**。
 */

const BASE = "https://registry.modelcontextprotocol.io/v0/servers";

/** 每页条数。100 是实测「77 KB / 2.2s」的平衡点 —— 再大单页就慢得难受 */
const PAGE_SIZE = 100;

/** 单次请求超时。实测最慢 2.0 秒，给 15 秒余量（弱网 / 首次 TLS 握手） */
const TIMEOUT_MS = 15_000;

export interface OfficialRegistryOptions {
  /**
   * 基地址。
   *
   * ⚠️ 允许覆盖不是「多余的灵活」—— 它是**自建仓的入口**：
   * 上线后我们的仓如果兼容同一套协议，换个 URL 就能接上，不用改代码。
   */
  baseUrl?: string;
  /** 覆盖 fetch 实现（单测注入假 HTTP，不碰真网络） */
  fetchImpl?: typeof fetch;
}

export class OfficialRegistrySource implements HubSource {
  readonly id = "official";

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
    this.baseUrl = opts.baseUrl ?? BASE;
    this.doFetch = opts.fetchImpl ?? globalThis.fetch.bind(globalThis);
  }

  async fetch(q?: HubQuery): Promise<HubPage> {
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
          "官方 MCP Registry 返回 HTTP " + res.status + " " + res.statusText +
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
          "连接官方 MCP Registry 超时（" + TIMEOUT_MS / 1000 + " 秒）——" +
          "网络可能不通，或这个源被挡住了",
        );
      }
      throw new Error("连不上官方 MCP Registry：" + msg);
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
