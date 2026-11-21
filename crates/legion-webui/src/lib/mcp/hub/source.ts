import type { HubEntry } from "./types";

/**
 * 一页数据。
 *
 * ⚠️ **为什么要分页**（2026-11-10 实测）：
 * 官方 registry 有 **1200+ 个唯一 server**，每页 100 条要 77 KB / 2.2 秒，
 * 全量拉完 30 秒以上 ⇒ 前端一次性拉完不可接受。
 *
 * 判据（煊）：照 magpie 的做法 —— **「显示更多」增量拉**。
 */
export interface HubPage {
  entries: HubEntry[];
  /**
   * 下一页的游标。`null` = **没有更多了**。
   *
   * ⚠️ 别用空数组表示「到底了」：那和「这一页恰好没数据」分不开。
   */
  nextCursor: string | null;
  /**
   * 这一页在源里有多少条原始记录（归一化前）。
   *
   * ⚠️ 跟 `entries.length` **不是一回事** —— 归一化会跳过坏记录。
   * 两个数不一样说明源里有脏数据，值得记日志。
   */
  received?: number;
}

/**
 * 一次拉取的入参。
 *
 * ⚠️ 用**对象**而不是 `(cursor, query)` 两个位置参数：
 * 位置参数加到第三个就会有人传错顺序，而且「省略 cursor 只传 query」
 * 写不出来（`fetch(null, "x")` 这种到处都是）。
 */
export interface HubQuery {
  /** 上一页给的 `nextCursor`；首次传 `null` / 省略 */
  cursor?: string | null;
  /**
   * 搜索词。空串 / 省略 = 不搜。
   *
   * ⚠️ **`loadMore` 必须把它带上**（2026-11-21 实测）：
   * 官方 registry 的 `cursor` **不编码查询词** —— 同一个 cursor，
   * 带 `search=github` 拉到的是 github 相关，不带就退回全量：
   *
   * ```
   * ?search=github&cursor=X  → ai.smithery/smithery-ai-github, app.tuper/github-repos …
   * ?           cursor=X  → ai.smithery/smithery-ai-national-weather-service …
   * ```
   *
   * 翻页时忘了带 ⇒ 第 2 页开始**静默混进全量数据**，界面看不出任何异常。
   */
  query?: string;
}

/**
 * 「从哪拿可装的东西」—— **唯一扩展点**。
 *
 * 判据：**换数据源时前端一行都不用改**。所以这里只承诺三件事：
 * 有个稳定 `id`（界面按源筛选、`HubEntry.source` 记它）、
 * 一个 `fetch(cursor)` 交出**已经归一化**的 `HubPage`、
 * 以及游标能一路续到底。
 *
 * ⚠️ 归一化归 `source` 的实现方做，不归调用方 —— 因为「原始响应长什么样」
 * 是各个源的私事（官方 registry 是 `{servers:[...]}`，内网可能完全另一套）。
 * 调用方拿到的永远是我们自己的形状。
 *
 * ⚠️ `fetch()` **允许失败、允许慢**（网络）。调用方要能表达错误态 ——
 * 别用「返回空数组」表示失败，那等于告诉用户「这个东西库里没有」。
 */
export interface HubSource {
  id: string;

  /**
   * ⭐ **这个源支不支持服务端搜索**。
   *
   * 判据：**只有源自己知道**。写在调用方就是猜 —— 猜错的后果是
   * 用户搜一个只在第 500 条里存在的词，界面回「没有」（因为本地只筛了已加载的 100 条）。
   *
   * - `true` ⇒ `fetch({ query })` 由源负责筛，返回的 `entries` 已经是结果
   * - `false` / 省略 ⇒ 调用方在拿到结果后用本地 `searchEntries` 兜底
   *
   * ⚠️ 两种模式**不能同时用**：服务端搜完再过一遍本地筛，会把
   * 「名字命中但描述里没有这个词」的结果全删掉 —— 那等于把搜索打了个对折。
   */
  readonly serverSearch?: boolean;

  /**
   * 拉一页。
   *
   * @param q 游标 + 搜索词；省略 = 第一页、不搜。
   */
  fetch(q?: HubQuery): Promise<HubPage>;
}
