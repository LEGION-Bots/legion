/**
 * 审计事件的**本地落盘**（① 的那一份）。
 *
 * ## ⭐ 它一举两用（`docs/telemetry.md` §6.1）
 *
 * ```
 * 本地那份 = 【给用户看的】 + 【待上报的队列】      ← 同一份数据
 * ```
 *
 * ## 可靠性模型：**先落盘，再上报**（顺序不能反）
 *
 * ```
 * ① append（落盘）      ← ★ 落盘成功才算"产出成功"
 * ② 尝试上报
 * ③ 成功 → markUploaded；失败 → 留在 pending，下次补报
 * ```
 *
 * ⚠️ **不用另做离线队列** —— 落盘那份就是队列。
 *
 * ## ⚠️ 存储的局限（诚实说明）
 *
 * 现在用 `localStorage` —— 它**可能被清理**（清缓存 / 换机器）。
 * ⇒ **作为"证据"它不够硬**。真要加强，得走壳落**文件系统**（那是另一件事）。
 * 当前定位：**能撑住"崩溃/断网不丢"，撑不住"用户清数据"**。
 */

import type { AuditEvent } from "./types";

/** 存储键（平台域） */
export const AUDIT_KEY = "legion.audit.log";

/** 保留上限 —— 防止 localStorage 无限涨（超了丢最老的**已同步**条目） */
export const MAX_KEPT = 500;

/** 极简 KV（注入 ⇒ 可测；真实现见 `localStorageAdapter`） */
export type KvStore = {
  get(key: string): string | null;
  set(key: string, value: string): void;
};

/** 落盘条目 = 事件 + 同步状态（状态跟事件放一起，一个文件搞定） */
type Entry = AuditEvent & {
  /** 已同步（云端有了） */
  uploaded?: true;
  /**
   * ⚠️ **永久失败**（4xx —— 我们发的字段不对）。
   * 不再自动重试（重试无意义且堵队列），但**数据不丢**（还在本地，可手动重放）。
   */
  dead?: true;
};

export type AuditStore = {
  /** ⭐ 落盘（**必须成功**才算产出 —— 调用方按返回值处理） */
  append(e: AuditEvent): void;
  /** 待上报的（既没 `uploaded` 也没 `dead` 的） */
  pending(): AuditEvent[];
  /** 上报成功后标记（幂等：重复标记无害） */
  markUploaded(ids: string[]): void;
  /** ⚠️ 标"永久失败"（4xx）—— 停止自动重试，数据仍留在本地 */
  markDead(ids: string[]): void;
  /** 永久失败的（调试 / 界面提示用） */
  deadOnes(): AuditEvent[];
  /** 全部（**给用户看的那份**，按时间正序） */
  all(): AuditEvent[];
  /** 清空（调试 / 用户主动清） */
  clear(): void;
};

export function createAuditStore(kv: KvStore): AuditStore {
  function read(): Entry[] {
    const raw = kv.get(AUDIT_KEY);
    if (!raw) return [];
    try {
      const parsed = JSON.parse(raw);
      return Array.isArray(parsed) ? (parsed as Entry[]) : [];
    } catch {
      // 存坏了不该炸 —— 当成空（⚠️ 会丢历史，但比崩了好）
      return [];
    }
  }

  function write(entries: Entry[]): void {
    kv.set(AUDIT_KEY, JSON.stringify(entries));
  }

  /** 裁剪：超上限时优先丢**已同步**的老条目（保未上传的 —— 那是欠的账） */
  function trim(entries: Entry[]): Entry[] {
    if (entries.length <= MAX_KEPT) return entries;
    const kept = entries.slice(-MAX_KEPT);
    // 万一裁掉的里面有没上传的，补回来（宁可超一点也不能丢账）
    const dropped = entries.slice(0, entries.length - MAX_KEPT).filter((e) => !e.uploaded);
    return dropped.length ? [...dropped, ...kept] : kept;
  }

  /** 去掉内部状态位，还原成裸事件 */
  const bare = ({ uploaded: _u, dead: _d, ...ev }: Entry): AuditEvent => ev;

  return {
    append(e) {
      write(trim([...read(), e]));
    },
    pending() {
      return read()
        .filter((e) => !e.uploaded && !e.dead)
        .map(bare);
    },
    markUploaded(ids) {
      const set = new Set(ids);
      write(read().map((e) => (set.has(e.event_id) ? { ...e, uploaded: true as const } : e)));
    },
    markDead(ids) {
      const set = new Set(ids);
      write(read().map((e) => (set.has(e.event_id) ? { ...e, dead: true as const } : e)));
    },
    deadOnes() {
      return read()
        .filter((e) => e.dead)
        .map(bare);
    },
    all() {
      return read().map(bare);
    },
    clear() {
      write([]);
    },
  };
}

/** 内存实现（测试 / 降级） */
export function memoryKv(init: Record<string, string> = {}): KvStore {
  const map = new Map(Object.entries(init));
  return { get: (k) => map.get(k) ?? null, set: (k, v) => void map.set(k, v) };
}

/** localStorage 实现（真环境） */
export function localStorageKv(): KvStore {
  return {
    get: (k) => {
      try {
        return globalThis.localStorage?.getItem(k) ?? null;
      } catch {
        return null;
      }
    },
    set: (k, v) => {
      try {
        globalThis.localStorage?.setItem(k, v);
      } catch {
        /* 存储不可用不该拖垮业务（⚠️ 但这就等于"没有落盘"，见文件头的局限说明） */
      }
    },
  };
}
