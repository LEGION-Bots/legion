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
   * 拉一页。
   *
   * @param cursor 上一页给的 `nextCursor`；首次调用传 `null` / 省略。
   */
  fetch(cursor?: string | null): Promise<HubPage>;
}
