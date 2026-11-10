import type { HubEntry } from "./types";

/**
 * 「从哪拿可装的东西」—— **唯一扩展点**。
 *
 * 判据：**换数据源时前端一行都不用改**。所以这里只承诺两件事：
 * 有个稳定 `id`（界面按源筛选、`HubEntry.source` 记它），
 * 以及一个 `fetch()` 交出**已经归一化**的 `HubEntry[]`。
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
  fetch(): Promise<HubEntry[]>;
}
