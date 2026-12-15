/**
 * **反馈的本地待发队列**（`localStorage`）—— 「不可丢」的那一半（#1557 §3）。
 *
 * ```
 * 用户点提交 → ① 先入队（落盘） → ② 尝试发 → 200 才删
 *                                   ↘ 5xx / 断网 / 429 ⇒ 留在队列，下次启动再发（同一 clientId）
 * ```
 *
 * ## 为什么先落盘再发
 *
 * 跟 `lib/audit` 同一条判据：**落盘成功才算产出成功**。反过来（先发再存）的话，
 * 发出去那一瞬进程被杀 = 用户的字没了。
 *
 * ## ⚠️ 局限（同 audit）：localStorage 可能被清
 *
 * 清缓存 / 换机器就没了。它不是「证据」（那是 ① 账户日志的事）；这里要保的只是
 * 「服务端过会儿起来之后还能把这条补上去」。
 */

import type { IdStorage } from "$lib/telemetry/install-id";
import type { FeedbackPayload } from "./payload";

/** 存储键（平台域，带 `legion.` 前缀） */
export const FEEDBACK_QUEUE_KEY = "legion.feedback.queue";

/**
 * 最多攒多少条 —— 防止 localStorage 无限涨。
 *
 * 超了**丢最老的**（留最新的）：20 条没发出去 = 服务端长时间不可用，
 * 这时用户的字越新越值钱；且新提交的那一条不该被拒。
 */
export const MAX_QUEUED = 20;

/** 队列里的一条 = 幂等键 + 已经拼好的 body（**重试时原样重发**，一个字不改） */
export type QueuedFeedback = {
  clientId: string;
  payload: FeedbackPayload;
};

export type FeedbackQueue = {
  all(): QueuedFeedback[];
  add(item: QueuedFeedback): void;
  remove(clientId: string): void;
  depth(): number;
};

export function createFeedbackQueue(kv: IdStorage): FeedbackQueue {
  function read(): QueuedFeedback[] {
    const raw = kv.get(FEEDBACK_QUEUE_KEY);
    if (!raw) return [];
    try {
      const parsed = JSON.parse(raw);
      return Array.isArray(parsed) ? (parsed as QueuedFeedback[]) : [];
    } catch {
      // 存坏了不该炸 —— 当成空（⚠️ 会丢历史，但比崩了好）
      return [];
    }
  }

  function write(items: QueuedFeedback[]): void {
    kv.set(FEEDBACK_QUEUE_KEY, JSON.stringify(items));
  }

  return {
    all: () => read(),
    add(item) {
      const items = read();
      // 同 clientId 不许重复入队（幂等）
      if (items.some((i) => i.clientId === item.clientId)) return;
      items.push(item);
      if (items.length > MAX_QUEUED) {
        const dropped = items.length - MAX_QUEUED;
        items.splice(0, dropped);
        console.warn(`[legion] 反馈待发队列超上限（${MAX_QUEUED}），丢最老的 ${dropped} 条`);
      }
      write(items);
    },
    remove(clientId) {
      write(read().filter((i) => i.clientId !== clientId));
    },
    depth: () => read().length,
  };
}
