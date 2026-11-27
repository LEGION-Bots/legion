/**
 * 「待看」队列的 **store 薄层** —— 只持 `$state`，规则全在 `pending.ts`。
 *
 * 按 AGENTS.md §2.3：状态转移逻辑在纯函数模块（vitest 覆盖），
 * 本文件只把 `$state` 接上去。**这里一个判断都不许有。**
 *
 * ## 为什么是单例
 *
 * 跟 `getUserPresenceStore` 同一个理由：`App.svelte`（订阅 `doc:show`）
 * 和右栏（渲染「N 份待看」）必须看到**同一份队列**。
 * 各造一个 ⇒ 「badge 说 3 份、点开只有 1 份」那种不一致，用户查不出来。
 */

import { countOf, drop, enqueue, groupByAgent, type PendingDoc } from "./pending";

export function createPendingDocsStore() {
  let docs = $state<PendingDoc[]>([]);

  return {
    /** 当前快照（只读）。 */
    get all(): PendingDoc[] {
      return docs;
    },

    /** 待看几条。`agentId` 省略 = 全部。 */
    count(agentId?: string): number {
      return countOf(docs, agentId);
    },

    /** 按 agent 分组（界面用）。 */
    get grouped(): Array<{ agentId: string; docs: PendingDoc[] }> {
      return groupByAgent(docs);
    },

    /** 入队（同一份只留最新那条）。 */
    enqueue(doc: PendingDoc): void {
      docs = enqueue(docs, doc);
    },

    /**
     * 出队 —— **用户真的看到它了**（或它已经当场打开了）。
     *
     * ⚠️ 幂等：找不到也不报错。调用方（`openDoc` 之后）不需要先问「在不在」。
     */
    drop(agentId: string, path: string): void {
      docs = drop(docs, agentId, path);
    },

    /** 清空（退出登录 / 换账号用）。 */
    clear(): void {
      docs = [];
    },
  };
}

export type PendingDocsStore = ReturnType<typeof createPendingDocsStore>;

/** 单例 —— **全 app 一份**。见文件头「为什么是单例」。 */
let singleton: PendingDocsStore | null = null;

export function getPendingDocsStore(): PendingDocsStore {
  if (!singleton) singleton = createPendingDocsStore();
  return singleton;
}
