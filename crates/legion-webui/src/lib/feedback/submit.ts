/**
 * **用户反馈的提交 / 补发**（`POST /api/v0/feedback`，`#1557 §3` → `#1234`）。
 *
 * 这个文件是**有 IO 的那半**：校验 + 拼 body 在 `payload.ts`（纯），
 * 队列在 `queue.ts`（localStorage）。
 *
 * ## 一条反馈的一生（照 #1557 §3 的「建议的客户端形状」）
 *
 * ```text
 * 点提交 → 校验 → 入队（落盘） → 发一次
 *                                 ├─ 2xx ⇒ 删队列 → 「已提交」✅
 *                                 ├─ 400 ⇒ 删队列 → 「内容不合要求」（重试没意义）
 *                                 ├─ 401 ⇒ 留在队列 → 「配置有问题」（停发）
 *                                 ├─ 429 ⇒ 留在队列 → 「稍后自动重试」
 *                                 └─ 5xx / 断网 ⇒ 留在队列 → 「已留在本机，稍后自动重试」
 * ```
 *
 * ⚠️ 重试用的是**同一个 `clientId`**（payload 原样重发）—— 服务端幂等，
 * 不会落两条（响应 `duplicate: true`）。
 *
 * ⚠️ 补发时机：**应用启动时**（`App.svelte` 调 {@link flushFeedbackQueue}）+
 * 每次新提交时。没有定时器 —— 反馈不是实时通道，下次开应用补上就够了。
 */

import { ipc } from "$lib/ipc";
import { resolveTelemetryEnv } from "$lib/telemetry";
import { getInstallId, localStorageAdapter } from "$lib/telemetry/install-id";
import { currentLocale, newSessionId } from "$lib/telemetry/wire";
import {
  buildFeedbackPayload,
  classifyFeedbackStatus,
  newClientId,
  validateFeedback,
  type FeedbackInput,
  type FeedbackInvalidReason,
  type FeedbackOutcome,
} from "./payload";
import { createFeedbackQueue, type QueuedFeedback } from "./queue";

/** `submitFeedback` 的返回值 —— 界面照它出 toast（**成功 / 失败必须明说**） */
export type SubmitFeedbackResult =
  | { kind: "sent" }
  /** 已落盘、会稍后自动重试（`retry` = 5xx/断网；`rate-limited` = 429；`auth` = 401 配置错） */
  | { kind: "queued"; why: "retry" | "rate-limited" | "auth" }
  /** 没入队的：本地校验没过（`empty`/`too-long`/`contact-too-long`）或服务端 400 */
  | { kind: "invalid"; why: FeedbackInvalidReason | "rejected" };

function queue() {
  return createFeedbackQueue(localStorageAdapter());
}

/** 发一条（不删队列 —— 删不删由调用方按 outcome 决定） */
async function sendOne(item: QueuedFeedback): Promise<FeedbackOutcome> {
  try {
    const reply = await ipc.call("telemetryPost", { endpoint: "feedback", body: item.payload });
    return classifyFeedbackStatus(reply.status);
  } catch {
    // 网络层失败（DNS / 连接 / 超时）—— 留在队列
    return "retry";
  }
}

/**
 * ⭐ **提交一条反馈**（FeedbackSection 里「提交」按钮调这个）。
 *
 * ⚠️ 它**不抛** —— 所有失败都变成返回值的一个 `kind`，界面照它说人话。
 */
export async function submitFeedback(input: FeedbackInput): Promise<SubmitFeedbackResult> {
  const v = validateFeedback(input);
  if (!v.ok) return { kind: "invalid", why: v.reason };

  const env = await resolveTelemetryEnv();
  const payload = buildFeedbackPayload(input, {
    clientId: newClientId(),
    sessionId: newSessionId(Date.now()),
    installId: getInstallId(localStorageAdapter()),
    osName: env.os,
    appVersion: env.appVersion,
    locale: currentLocale(),
    now: () => new Date(),
  });

  const item: QueuedFeedback = { clientId: payload.clientId, payload };
  const q = queue();
  q.add(item); // ⭐ 先落盘：发出去那一瞬进程被杀也不丢

  const outcome = await sendOne(item);
  if (outcome === "ok") {
    q.remove(item.clientId);
    return { kind: "sent" };
  }
  if (outcome === "invalid") {
    // 400：数据错 —— 重试没意义（服务端不认这条），删掉
    q.remove(item.clientId);
    console.warn("[legion] 反馈被服务端判为不合法（400），不再重试");
    return { kind: "invalid", why: "rejected" };
  }
  return { kind: "queued", why: outcome };
}

/**
 * **补发队列**里没送出去的（应用启动时调一次）。
 *
 * 顺序发、遇到**第一个送不出去的**就停这一轮：后面的大概率撞同一个毛病
 * （断网 / 限流 / key 失效是全局的）。返回**这次送出去几条**（调试 / 测试用）。
 */
export async function flushFeedbackQueue(): Promise<number> {
  const q = queue();
  let sent = 0;
  for (const item of q.all()) {
    const outcome = await sendOne(item);
    if (outcome === "ok") {
      q.remove(item.clientId);
      sent += 1;
      continue;
    }
    if (outcome === "invalid") {
      q.remove(item.clientId);
      console.warn("[legion] 反馈待发队列里有一条被服务端判为不合法（400），已移除");
      continue;
    }
    break; // retry / rate-limited / auth —— 停这一轮
  }
  return sent;
}

/** 队列里还压着几条（调试 / 界面提示用） */
export function pendingFeedbackCount(): number {
  return queue().depth();
}
