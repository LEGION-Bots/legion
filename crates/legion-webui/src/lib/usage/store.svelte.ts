/**
 * 侧栏用量摘要 store（薄）：持有 `$state` + 调 IPC `getUsageStats`。
 *
 * 数据源是 Rust 的本地账本（`usage_ledger::stats`）—— 不发网络。
 *
 * - 首次：App 的 onMount 调一次 `load()`
 * - 之后：后端每记一笔请求 / 价表刷新完 ⇒ `domain:changed{usage}` ⇒
 *   `lib/platform/change-wire.ts` 的 handler 再调一次 `load()`
 * - 失败时保留上一次值（跟 account store 同一条纪律：网络抖一下不该
 *   把数字清成「—」）；只是 `error` 记下来（界面暂无错误条，可查日志）
 */

import { ipc } from "$lib/ipc";
import type { UsageStats } from "./model";

function createUsageStore() {
  let stats = $state<UsageStats | null>(null);
  let loaded = $state(false);
  let loading = $state(false);
  let error = $state<string | null>(null);

  async function load(): Promise<void> {
    // 防重入：一次事件 + App 启动可能撞在一起（后端每个请求都会推事件）
    if (loading) return;
    loading = true;
    error = null;
    try {
      stats = await ipc.call("getUsageStats", {});
      loaded = true;
    } catch (e) {
      // ⚠️ 保留旧值（若有）；只有从来没读到过时 stats 仍是 null ⇒ 显示 —
      error = e instanceof Error ? e.message : String(e);
    } finally {
      loading = false;
    }
  }

  return {
    get stats() {
      return stats;
    },
    get loaded() {
      return loaded;
    },
    get loading() {
      return loading;
    },
    get error() {
      return error;
    },
    load,
    /** 测试用：直接换一份（不走 IPC） */
    _set(s: UsageStats | null): void {
      stats = s;
      loaded = true;
    },
    /** 测试用：清回初始态 */
    _reset(): void {
      stats = null;
      loaded = false;
      loading = false;
      error = null;
    },
  };
}

let singleton: ReturnType<typeof createUsageStore> | null = null;

/** 全应用一份（跟 `getAccountStore()` 同一个手法）。 */
export function getUsageStore() {
  singleton ??= createUsageStore();
  return singleton;
}
