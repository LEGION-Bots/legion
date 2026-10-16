/**
 * 审计上报 —— `POST /v1/audit/events`（**已与 ten 实机核对**，2026-10-16）。
 *
 * ## 协议（照 ten 的样例）
 *
 * ```http
 * POST {host}/v1/audit/events
 * Content-Type: application/json
 * body: { "events": [ {...}, {...} ] }      // 批量；他也容错裸数组
 * resp: { "accepted": n, "duplicated": m }
 * ```
 *
 * ## ⚠️⚠️ 重试语义：**4xx 不能无脑重试**（这是个真坑）
 *
 * ten 定的规矩：**单条不合法 = 整批 400**（证据不能静默丢，宁可不收）。
 * 但如果 `4xx` 也"留在队列下次再试" ⇒ **永远失败、永远重试**，
 * 而且那条坏的会**堵住后面所有好的**。
 *
 * ⇒ 分流（本文件的核心）：
 *
 * | 响应 | 判定 | 处理 |
 * |---|---|---|
 * | **2xx** | ✅ 成功 | 标已同步 |
 * | **5xx / 网络错** | ⏳ 环境问题 | **可重试**（留在队列，等会就好） |
 * | **4xx** | ❌ **我们的 bug**（字段写错） | **不可重试** —— 标 `dead`（本地留着可查，不堵队列） |
 *
 * ⚠️ `dead` **不丢数据**：条目还在本地（用户可看、我们能查），只是不自动重试。
 * 修好代码后可以手动重放（将来加个入口）。
 *
 * ## 为什么不用 SDK
 *
 * ② 的 aptabase SDK 是给"**尽力而为**"设计的（无落盘、无确认语义）。
 * ① 要「落盘成功才算产出、上报成功才算同步」—— SDK 给不了。
 */

import type { AuditEvent } from "./types";

/** 一批上报的结果 —— ⚠️ 关键是把"能不能重试"分开 */
export type UploadOutcome =
  /** 成功（2xx） */
  | { kind: "ok" }
  /** 暂时失败 —— 环境问题，值得重试（5xx / 网络错 / 无 fetch） */
  | { kind: "retry" }
  /** 永久失败 —— 我们的 bug（4xx），重试无意义 ⇒ 标 dead */
  | { kind: "dead"; status: number };

/** 上报器：给一批事件，报告结果 */
export type AuditUploader = (events: AuditEvent[]) => Promise<UploadOutcome>;

/** 单批上限 —— 别一次把整个队列打出去（失败重试代价小） */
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
    if (!doFetch) return { kind: "retry" }; // 环境没有 fetch —— 当环境问题
    if (events.length === 0) return { kind: "ok" };

    let res: Response;
    try {
      res = await doFetch(opts.url, {
        method: "POST",
        headers: { "Content-Type": "application/json", ...opts.headers },
        body: JSON.stringify({ events: events.slice(0, BATCH_SIZE) }),
      });
    } catch {
      // 网络断了 / 端点没起 —— 环境问题，留在队列补报
      return { kind: "retry" };
    }

    if (res.ok) return { kind: "ok" };
    // ⭐ 4xx = 我们发的字段不对 ⇒ 重试一万次也还是 400 ⇒ 标 dead（别堵队列）
    if (res.status >= 400 && res.status < 500) {
      return { kind: "dead", status: res.status };
    }
    // 5xx 等 = 服务端/环境问题 ⇒ 值得重试
    return { kind: "retry" };
  };
}
