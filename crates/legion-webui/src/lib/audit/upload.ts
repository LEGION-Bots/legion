/**
 * 审计上报 —— `POST /v1/audit/events`。
 *
 * ## 为什么不用 SDK
 *
 * ② 用的 aptabase SDK 是给"**尽力而为**"设计的（无落盘、无确认语义）。
 * ① 要的是「**落盘成功才算产出、上报成功才算同步**」—— SDK 给不了这个语义。
 * ⇒ 自己一个 `fetch`，短、可控、可测。
 *
 * ⚠️ **body 形状还没跟 ten 敲定** —— 这里用 `{ events: [...] }` 是**假设**，
 * 发真实样本对齐后可能要改（改的话只动这个文件）。
 */

import type { AuditEvent } from "./types";

/** 上报器：给一批事件，返回**是否整批成功**（失败则原样留着，下次补） */
export type AuditUploader = (events: AuditEvent[]) => Promise<boolean>;

/** 单批上限 —— 别一次把整个队列打出去（留余量，失败重试代价小） */
export const BATCH_SIZE = 50;

export function createHttpUploader(opts: {
  url: string;
  /** 附加头（如 `App-Key`）—— 具体鉴权方式待与 ten 定 */
  headers?: Record<string, string>;
  /** 注入 fetch ⇒ 可测（不真发网络） */
  fetchImpl?: typeof fetch;
}): AuditUploader {
  const doFetch = opts.fetchImpl ?? globalThis.fetch?.bind(globalThis);

  return async (events) => {
    if (!doFetch || events.length === 0) return false;
    try {
      const res = await doFetch(opts.url, {
        method: "POST",
        headers: { "Content-Type": "application/json", ...opts.headers },
        body: JSON.stringify({ events: events.slice(0, BATCH_SIZE) }),
      });
      // ⚠️ 只有明确 2xx 才算成功 —— 其余一律当失败（留在本地补报）
      return res.ok;
    } catch {
      // 网络断了 / 端点没起 —— 静默失败，事件还在本地队列里
      return false;
    }
  };
}
