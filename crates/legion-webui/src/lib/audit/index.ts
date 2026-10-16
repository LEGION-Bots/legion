/**
 * `account.log`（① ）的**组装点**（对外只暴露这个）。
 *
 * ## 现状（2026-10-16）
 *
 * ⭐ **通道已通**：落盘（队列）→ 上报（自定义 HTTP），两者都单测覆盖。
 * ⏳ **端点待起**：ten 的 `/v1/audit/events` —— 没有它时**只落盘、不上报**（安全降级）。
 * ⏳ **事件源待接**：授权表 / 装 MCP / 装 skill 的**领域事件现在还没有**
 *    （那些界面还没做）⇒ 有了之后在 `wire.ts` 里调 `audit.record(...)`。
 *
 * ⚠️ 跟 ② **不是同一个出口**（§6.2）：② 可丢、① 不可丢，故意分开。
 */

import { localStorageAdapter } from "$lib/telemetry/install-id";
import { createAuditRecorder, type AuditRecorder } from "./recorder";
import { localStorageKv } from "./store";
import { createHttpUploader } from "./upload";

export type { AuditAction, AuditEvent, AuditInput, AuditMeta, AuditResult } from "./types";
export { AUDIT_KEY, createAuditStore, localStorageKv, memoryKv, MAX_KEPT } from "./store";
export { BATCH_SIZE, createHttpUploader, type AuditUploader } from "./upload";
export { createAuditRecorder, type AuditRecorder } from "./recorder";

/**
 * 审计上报端点。
 *
 * ⚠️ **空 = 只落盘不上报**（安全降级：宁可攒在本地，也不发到不知道的地方）。
 * ten 的 `/v1/audit/events` 起来后填这里。
 */
const AUDIT_ENDPOINT = "";

/** 组装一个 recorder（真环境） */
export function setupAudit(): AuditRecorder {
  return createAuditRecorder({
    kv: localStorageKv(),
    idStorage: localStorageAdapter(),
    uploader: AUDIT_ENDPOINT
      ? createHttpUploader({ url: AUDIT_ENDPOINT })
      : undefined,
  });
}
