/**
 * ⭐ **报错上报** —— `POST /api/v0/errors`（#1557 → #1228）。
 *
 * ## 红线（`docs/telemetry.md` §2）：**只报分类，不报原文**
 *
 * | ❌ 永不进 payload | ✅ 进 payload 的 |
 * |---|---|
 * | 错误消息原文 | `errorType`（错误类名：`TypeError`） |
 * | 错误栈原文 | `message`（分类串：`uncaught TypeError`） |
 * | 文件名 / 路径 | —— |
 * | 用户输入 / 聊天内容 | —— |
 *
 * 原文**只留本地**（`logError` 写进 `~/.legion/logs`，用户报障时让他发日志）。
 * 「顺便把原文带上方便 debug」是这条线最容易走歪的地方 —— 一旦带，从「日志」
 * 变成「监控」。
 *
 * ⚠️ 判据不是「我小心没带」，是**结构性的**：`classifyError` 的入参只有错误
 * 对象，出参是**固定模板拼出来的分类串** —— 原文根本没有进 payload 的路。
 * 回归测试里拿一条含路径 + 密钥的 `TypeError` 断言「那几段一个字都不在里面」。
 *
 * ## 什么时候报
 *
 * `$lib/logger` 的两个全局钩子（`window.error` / `unhandledrejection`）调
 * {@link reportFrontendError}。**不是** `logError()` 的每个调用点 —— 那是开发者
 * 主动写的、语义明确；这两个钩子是被动兜底，抓的才是「漏网的崩溃」。
 *
 * ## 为什么要去重（`shouldReportError`）
 *
 * 一个坏掉的状态（某定时器每 100ms 抛一次）能把报错刷成几百条/分 ——
 * dgc `errors` 端点限流 120 次/分/IP，且埋点数据「可丢」。
 * ⇒ 同一分类**同一进程只报一次**，且总条数封顶。
 *
 * ## 失败语义
 *
 * 可丢：发不出去只 `console.warn`，**绝不抛**（埋点坏了不该拖垮应用）。
 * 走壳的 `telemetryPost` 而不是前端 `fetch`（原因见 `telemetry_cmds.rs` 文件头）。
 */

import { ipc } from "$lib/ipc";
import { isDevBuild } from "$lib/platform/build-mode";
import { resolveTelemetryEnv } from "./index";
import { getInstallId, localStorageAdapter } from "./install-id";
import { newSessionId } from "./wire";

/** 两个被动钩子（`logger/index.ts::installGlobalHooks` 里那一对） */
export type ErrorKind = "window.error" | "unhandledrejection";

/** 分类结果 —— 三个字段全是**模板拼的**，没有一个来自错误原文 */
export type ErrorClassification = {
  errorType: string;
  message: string;
  severity: "error";
};

/** 一条 `POST /api/v0/errors` 的 body（#1557 §2） */
export type ErrorPayload = {
  timestamp: string;
  sessionId: string;
  severity: "error" | "fatal";
  errorType: string;
  message: string;
  systemProps: {
    osName: string;
    appVersion: string;
    isDebug: boolean;
  };
  props: {
    install_id: string;
    where: "webui";
    hook: ErrorKind;
  };
};

/** 拼 payload 要用的环境（注入 ⇒ 可测） */
export type ErrorPayloadContext = {
  sessionId: string;
  osName: string;
  appVersion: string;
  isDebug: boolean;
  installId: string;
  /** `timestamp` 取「发的那一刻」（注入 ⇒ 可测） */
  now: () => Date;
};

/**
 * ⭐ 浏览器自己发的**固定文案**错误 —— `window.error` 事件的 `ev.error` 为 `null`，
 * 钩子只能拿到 `ev.message`。逐字白名单映射成可辨认的分类。
 *
 * 为什么需要这张表：这类事件**没有 Error 对象、没有 name** ⇒ 以前全被压成
 * `uncaught unknown`。而 `ResizeObserver loop`（实测本机日志 12-09~12-16 共 56 条）
 * 是最大的一坨，跟别的一混就定位不了。
 *
 * ⚠️ **只认逐字相等**：同一个通道里 `ev.message` 也可能是 `throw "某个用户字符串"`
 * 的原文 —— 所以近似匹配、前缀匹配、截取一律不做；对不上就是 `unknown`。
 * 白名单串本身是浏览器规范/实现的固定输出，不是用户数据。
 */
const BROWSER_FIXED_MESSAGES: ReadonlyArray<readonly [message: string, errorType: string]> = [
  ["ResizeObserver loop completed with undelivered notifications.", "ResizeObserverLoop"],
  ["ResizeObserver loop limit exceeded", "ResizeObserverLoop"],
  ["Script error.", "ScriptError"],
];

/**
 * 取错误类名（`TypeError` / `RangeError` …）。
 *
 * ⚠️ Error 只认 `name`，绝不碰 `message` / `stack`；字符串只有命中上面那三个
 * **浏览器固定文案**才给类型。拿不到就 `null`，由调用方降级成固定分类 ——
 * 不认识的值**不猜**。
 *
 * 限制长度（≤40 字符）：`name` 理论上可被设成任意字符串（自定义 Error），
 * 不设上限等于留了一条「把长文本塞进 name」的泄漏口。
 */
function errorNameOf(value: unknown): string | null {
  if (value instanceof Error && value.name) return value.name.slice(0, 40);
  if (typeof value === "string") {
    for (const [msg, errorType] of BROWSER_FIXED_MESSAGES) {
      if (value === msg) return errorType;
    }
    return null;
  }
  if (typeof value === "object" && value !== null) {
    const n = (value as { name?: unknown }).name;
    if (typeof n === "string" && n.length > 0) return n.slice(0, 40);
  }
  return null;
}

/**
 * 把一个抛出来的东西分类 —— **纯函数**，也是红线的闸门。
 *
 * ```text
 * window.error        + TypeError("秘密 path...")  → { errorType: "TypeError", message: "uncaught TypeError" }
 * window.error        + ResizeObserver 固定文案    → { errorType: "ResizeObserverLoop", message: "uncaught ResizeObserverLoop" }
 * unhandledrejection  + 非 Error（字符串）        → { errorType: "unknown",   message: "unhandledrejection unknown" }
 * ```
 */
export function classifyError(kind: ErrorKind, value: unknown): ErrorClassification {
  const name = errorNameOf(value);
  const errorType = name ?? "unknown";
  const message = kind === "window.error" ? `uncaught ${errorType}` : `unhandledrejection ${errorType}`;
  return { errorType, message, severity: "error" };
}

/** 同一进程最多报多少条**不同分类** —— 防一个坏状态刷爆限流 */
export const MAX_DISTINCT_ERRORS = 20;

/**
 * 这条该不该报（**幂等 + 封顶**）—— 纯逻辑，注入集合 ⇒ 可测。
 *
 * 同一个分类（`errorType|message`）只报**第一次**；不同分类最多 `max` 种。
 */
export function shouldReportError(
  seen: Set<string>,
  key: string,
  max: number = MAX_DISTINCT_ERRORS,
): boolean {
  if (seen.has(key)) return false;
  if (seen.size >= max) return false;
  seen.add(key);
  return true;
}

/** 分类 + 环境 → 线上 body（纯函数） */
export function toErrorPayload(
  cls: ErrorClassification,
  ctx: ErrorPayloadContext,
  hook: ErrorKind,
): ErrorPayload {
  return {
    timestamp: ctx.now().toISOString(),
    sessionId: ctx.sessionId,
    severity: cls.severity,
    errorType: cls.errorType,
    message: cls.message,
    systemProps: {
      osName: ctx.osName,
      appVersion: ctx.appVersion,
      isDebug: ctx.isDebug,
    },
    props: {
      install_id: ctx.installId,
      where: "webui",
      hook,
    },
  };
}

// ───────────────────────── 运行时（有 IO） ─────────────────────────

/** 本进程的去重表 / session id（第一次报错时才生成） */
const seenKeys = new Set<string>();
let sessionId: string | null = null;

function runSessionId(): string {
  if (sessionId === null) sessionId = newSessionId(Date.now());
  return sessionId;
}

/** 只在测试里用：把模块级状态清回初始 */
export function resetErrorReportingForTest(): void {
  seenKeys.clear();
  sessionId = null;
}

/**
 * ⭐ 报一条前端未捕获错误（`logger/index.ts` 的两个全局钩子调这里）。
 *
 * **永不再抛** —— 包括 `classifyError` 本身抛（`value` 的 `name` 是 getter 且会抛
 * 的极端情形）也吞掉；报错上报失败不能反过来变成新的报错。
 */
export async function reportFrontendError(kind: ErrorKind, value: unknown): Promise<void> {
  try {
    const cls = classifyError(kind, value);
    const key = `${cls.errorType}|${cls.message}`;
    if (!shouldReportError(seenKeys, key)) return;

    const env = await resolveTelemetryEnv();
    const payload = toErrorPayload(
      cls,
      {
        sessionId: runSessionId(),
        osName: env.os,
        appVersion: env.appVersion,
        isDebug: isDevBuild() === true,
        installId: getInstallId(localStorageAdapter()),
        now: () => new Date(),
      },
      kind,
    );

    const reply = await ipc.call("telemetryPost", { endpoint: "errors", body: payload });
    if (reply.status >= 300) {
      console.warn(`[legion] 报错上报被拒（${reply.status}）—— 本条丢弃`);
    }
  } catch (e) {
    console.warn("[legion] 报错上报失败（可丢）", e);
  }
}
