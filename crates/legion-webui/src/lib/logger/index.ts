/**
 * **前端日志** —— 能写就行，不追求不丢。
 *
 * ## 定位（2026-10-19 煊定）
 *
 * > 「前端的错误我们不要要求太高，确实前端死了后端不一定知道，所以抓不到，这是允许的。
 * >  我们只需要有写日志就行，至于关键日志是不是总能不丢失地落盘，我们也做不到完美。
 * >  **有比没有强**就是了。」
 *
 * ⇒ 后端有结构性保证（同步直写 + session 哨兵），**前端只做尽力而为**。
 * 不追求的就不假装能保证 —— 所以这里如实标出局限（见文末）。
 *
 * ## 三条设计约束
 *
 * | 约束 | 为什么 |
 * |---|---|
 * | **只转发 error / warn**（dev 加 info） | 正常情况下 `console.error` 数量≈0 ⇒ 没有 IPC 压力；转发 `console.log` 才是灾难（高频、无信息量、每条一次 IPC） |
 * | **不自己写文件** | 单一写入者（Rust），避免行交错 + 两个时钟 |
 * | **`Error` 必须手动展开** | `message` / `stack` 是**不可枚举属性**，`JSON.stringify(new Error('x'))` → `"{}"`（实测） |
 */

import { ipc } from "$lib/ipc";
import { reportFrontendError } from "$lib/telemetry/errors";

export type LogLevel = "error" | "warn" | "info" | "debug" | "trace";

/**
 * ⭐ **把 `Error` 展开成能过 IPC 的字符串**。
 *
 * 不做这一步的话，最值钱的 `stack` 会**静默消失**：
 *
 * ```js
 * JSON.stringify(new Error("IPC failed"))   // → "{}"
 * ```
 *
 * （`message` / `stack` 是原型上的不可枚举属性，JSON 只抓 own enumerable。）
 */
export function formatError(e: unknown): string {
  if (e instanceof Error) {
    const stack = e.stack ? `\n${e.stack}` : "";
    return `${e.name}: ${e.message}${stack}`;
  }
  if (typeof e === "string") return e;
  try {
    return JSON.stringify(e) ?? String(e);
  } catch {
    return String(e);
  }
}

/** 任意参数 → 一条文本（`console.error('a', {x:1}, err)` 三个参数都要留住）。 */
function formatArgs(args: unknown[]): string {
  return args
    .map((a) => (a instanceof Error ? formatError(a) : typeof a === "string" ? a : safeJson(a)))
    .join(" ");
}

function safeJson(v: unknown): string {
  try {
    return JSON.stringify(v) ?? String(v);
  } catch {
    return String(v);
  }
}

/**
 * 写一条日志 —— **fire and forget**。
 *
 * ⚠️ 三条纪律：
 * 1. **永不抛**（记日志不该把业务搞挂）
 * 2. **不 `await`**（日志慢不该拖业务）
 * 3. **失败也不 `console.error`**（那会触发转发 ⇒ 死循环）
 */
export function log(level: LogLevel, msg: string, fields?: Record<string, unknown>): void {
  try {
    void ipc.call("logWrite", { level, msg, fields }).catch(() => {
      /* 静默：日志写失败不能反过来搞事 */
    });
  } catch {
    /* 同上 */
  }
}

export const logError = (msg: string, fields?: Record<string, unknown>) => log("error", msg, fields);
export const logWarn = (msg: string, fields?: Record<string, unknown>) => log("warn", msg, fields);
export const logInfo = (msg: string, fields?: Record<string, unknown>) => log("info", msg, fields);

// ───────────────────────── 转发 console ─────────────────────────

/** 重入保护 —— 万一哪层还是同步调回 console，至少不会无限递归。 */
let forwarding = false;

type ConsoleMethod = "error" | "warn" | "info";

/**
 * 重写 `console.error` / `console.warn`（dev 下加 `info`）：**原样打印 + 顺手落盘**。
 *
 * ⚠️ 官方 `forwardConsole` 示例只透传**第一个参数**（`(message) => ...`），
 * `console.error('a', {x:1}, err)` 后两个直接丢。这里全量 `formatArgs`。
 *
 * @param includeInfo dev 环境传 `true`
 */
export function installConsoleForwarding(includeInfo = false): void {
  const methods: ConsoleMethod[] = includeInfo ? ["error", "warn", "info"] : ["error", "warn"];

  for (const name of methods) {
    const original = console[name].bind(console);
    console[name] = (...args: unknown[]) => {
      original(...args); // 开发者照旧能在 devtools 里看到
      if (forwarding) return; // 防递归
      forwarding = true;
      try {
        log(name === "info" ? "info" : name, formatArgs(args));
      } finally {
        forwarding = false;
      }
    };
  }
}

/**
 * ⭐ **两个全局钩子** —— 官方文档没提，但不接就抓不到前端崩溃现场。
 *
 * | 钩子 | 抓什么 |
 * |---|---|
 * | `error` | 未捕获的同步错误（`throw` 到顶层） |
 * | `unhandledrejection` | 未处理的 Promise 拒绝（**异步代码崩的主要形态**） |
 *
 * `console.error` 只是开发者**主动写**的（漏一个就少一条），
 * 这两个是**被动兜底** —— 真正让界面白屏/卡死的多半从这里来。
 */
export function installGlobalHooks(): void {
  window.addEventListener("error", (ev) => {
    logError(`uncaught: ${formatError(ev.error ?? ev.message)}`, {
      kind: "window.error",
      filename: ev.filename,
      lineno: ev.lineno,
      colno: ev.colno,
    });
    // 上报 dgc `POST /api/v0/errors`（#1557 / #1228）—— **只送分类**，原文留本地
    void reportFrontendError("window.error", ev.error ?? ev.message);
  });

  window.addEventListener("unhandledrejection", (ev) => {
    logError(`unhandledrejection: ${formatError(ev.reason)}`, { kind: "unhandledrejection" });
    void reportFrontendError("unhandledrejection", ev.reason);
  });
}

/**
 * 一次装好（`main.ts` 里调一次）。
 *
 * 时机很重要：**越早越好** —— 装晚了，启动阶段的错误就漏了。
 */
export function installLogger(): void {
  installConsoleForwarding(import.meta.env.DEV);
  installGlobalHooks();
}

// ───────────────────────── ⚠️ 诚实边界 ─────────────────────────
//
// 1. **IPC 是异步的** —— 崩的那一瞬间，正在传输途中的那条会丢。
//    前端日志只能「尽力而为」，不强保证。
// 2. **Tauri 捕获不到 WebView2 渲染进程崩溃**（`tauri-2.12.3` / `wry-0.57.0`
//    里 `ProcessFailed` 零命中）⇒ 完全死掉那一刻记不到。
// 3. **但崩之前的是全的** —— 只要每条都立即发出去（不攒），落盘由 Rust 同步直写保证。
//
// ⇒ 结论：**有比没有强**（煊的话）。真要精确定位「死在什么时刻」，
//   靠后端的 session 哨兵（有 start 无 end ⇒ 上次异常退出）。
