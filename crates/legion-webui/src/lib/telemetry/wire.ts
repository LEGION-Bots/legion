/**
 * 埋点的**线格式** —— 把内部 `TelemetryEvent { name, props }` 拼成
 * dgc `POST /api/v0/events` 要的 body（issue #1557）。
 *
 * ## 为什么单独一个文件
 *
 * 同 `env.ts` 的手法：**纯函数、零 IO**（时钟 / 随机数都注入）⇒ 能覆盖
 * 「时间戳长什么样」「sessionId 怎么拼」「systemProps 有哪几个键」这些
 * 一改就悄悄漂的形状（对方只存字符串，漂了不会报错）。
 *
 * ## 字段来源（逐条对照 #1557 的接口文档）
 *
 * | 字段 | 来源 |
 * |---|---|
 * | `timestamp` | **发送那一刻**的 UTC ISO（`docs/telemetry.md` §4.4：协议层盖，不另存一份） |
 * | `sessionId` | **一次运行一个**：epoch 秒 + 8 位随机（aptabase JS SDK 同算法，§4.1） |
 * | `eventName` | `TelemetryEvent.name` |
 * | `systemProps` | 写死的四个：`isDebug` / `locale` / `appVersion` / `sdkVersion` |
 * | `props` | `TelemetryEvent.props`（`install_id` / `app_version` / `os` 都在里面，由 `report.ts` 补） |
 *
 * ⚠️ **`sessionId` 不是 legion 的「会话」**（§4.1 特别标了别让这两个词互相污染）：
 * 它是「一次使用会话」（打开 → 关闭），跟 `install_id` 也不是一回事 ——
 * 后者是跨天稳定的那个锚点（`props.install_id`）。
 */

import type { Props, TelemetryEvent } from "./types";

/** `systemProps.sdkVersion` —— 我们不是官方 aptabase SDK，如实写自己 */
export const SDK_VERSION = "legion-webui";

/** 一条事件在线上长什么样（§4.1 的 `{timestamp, sessionId, eventName, systemProps, props}`） */
export type WireEvent = {
  timestamp: string;
  sessionId: string;
  eventName: string;
  systemProps: {
    isDebug: boolean;
    locale: string;
    appVersion: string;
    sdkVersion: string;
  };
  props: Props;
};

/** 拼线格式要用的环境 —— 由组装点（`telemetry/index.ts`）给 */
export type WireContext = {
  /** 本次运行的 session id（见 {@link newSessionId}） */
  sessionId: string;
  appVersion: string;
  isDebug: boolean;
  /** BCP 47（`zh-CN` / `en-US`） */
  locale: string;
  /** 取「发送那一刻」—— 注入是为了能测 */
  now: () => Date;
};

/**
 * `sessionId` = epoch 秒 + 8 位随机（逐字照 §4.1 的 JS SDK 算法）。
 *
 * ⚠️ 随机数**注入**：不注入就只能断言「是个数字串」——
 * 而这条的判据恰恰是「前缀是秒、后段 8 位、有前导零」。
 *
 * @param nowMs 毫秒时钟（`Date.now()`）
 * @param rand 返回 `[0, 1)` 的随机数（`Math.random`）
 */
export function newSessionId(nowMs: number, rand: () => number = Math.random): string {
  const secs = Math.floor(nowMs / 1000);
  const suffix = Math.floor(rand() * 1e8)
    .toString()
    .padStart(8, "0");
  return `${secs}${suffix}`;
}

/** 一条内部事件 → 线上 body 的一个元素 */
export function toWireEvent(e: TelemetryEvent, ctx: WireContext): WireEvent {
  return {
    timestamp: ctx.now().toISOString(),
    sessionId: ctx.sessionId,
    eventName: e.name,
    systemProps: {
      isDebug: ctx.isDebug,
      locale: ctx.locale,
      appVersion: ctx.appVersion,
      sdkVersion: SDK_VERSION,
    },
    props: e.props,
  };
}

/** 当前界面语言（拿不到就 `unknown` —— 跟 `env.ts` 同一个口径：别用空串冒充「没有」） */
export function currentLocale(): string {
  try {
    return typeof navigator !== "undefined" && navigator.language ? navigator.language : "unknown";
  } catch {
    return "unknown";
  }
}
