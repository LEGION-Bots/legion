/**
 * ⭐ **最近打开文档**（#1468）—— `doc_history` 域的界面这一面。
 *
 * ## 分层（AGENTS.md §2.3）
 *
 * | 层 | 在哪 | 怎么测 |
 * |---|---|---|
 * | 去重 / 裁剪 / 排序 | `legion_core::doc_history`（SQLite） | cargo test |
 * | 状态接线 | 本文件（`.svelte.ts`，runes） | 通过 CDP 真交互 |
 * | 渲染 | `components/dock/DocApp.svelte` | 快通道 CDP |
 *
 * 这里没有判断：查哪些、怎么存全在 core，本文件只持 `$state` + 发 IPC。
 *
 * ## 为什么是单例
 *
 * 历史是**按 agent 查**的（当前会话的 activeAgentId），不是某个 tab 的私有状态。
 * 多开 doc tab 时，它们在同一个会话下该看到同一份最近列表 —— 各造一个就是
 * 两份会劈叉的真相。
 */

import { ipc } from "$lib/ipc";
import type { DocHistoryEntry, ViewerId } from "$lib/ipc/contract";

/** 每 agent 展示多少条（跟 core 的 RECENT_CAP=30 对齐；界面只取前若干个）。 */
export const RECENT_LIMIT = 30;

export function createRecentDocsStore() {
  let items = $state<DocHistoryEntry[]>([]);
  let loading = $state(false);
  /** 真环境读库失败要说得出口，不能装成「没有历史」。 */
  let error = $state<string | null>(null);

  return {
    get all(): DocHistoryEntry[] {
      return items;
    },
    get busy(): boolean {
      return loading;
    },
    get lastError(): string | null {
      return error;
    },

    /** 查这个 agent 的最近列表。 */
    async load(agentId: string): Promise<void> {
      if (!agentId) {
        items = [];
        return;
      }
      loading = true;
      error = null;
      try {
        items = await ipc.call("recentDocs", { agentId, limit: RECENT_LIMIT });
      } catch (e) {
        items = [];
        error = e instanceof Error ? e.message : String(e);
      } finally {
        loading = false;
      }
    },

    /**
     * 记一笔（非阻塞 —— 不让"记历史"挡住"打开文档"）。
     * 失败静默：历史是辅助视图，记失败不该弹错误打断用户看文档。
     */
    record(agentId: string, path: string, kind: ViewerId): void {
      if (!agentId) return;
      void ipc
        .call("recordDocOpen", {
          agentId,
          path,
          kind,
          openedAt: Date.now(),
        })
        .catch(() => {
          // 故意不报：见上。真要查，去 console。
          console.warn("[recent-docs] 记一笔最近打开失败：", path);
        });
    },

    clear(): void {
      items = [];
      error = null;
    },
  };
}

export type RecentDocsStore = ReturnType<typeof createRecentDocsStore>;

/** 单例 —— 全 app 一份。见文件头。 */
let singleton: RecentDocsStore | null = null;

export function getRecentDocsStore(): RecentDocsStore {
  if (!singleton) singleton = createRecentDocsStore();
  return singleton;
}
