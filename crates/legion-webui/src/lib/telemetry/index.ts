/**
 * 埋点模块的**组装点**（对外只暴露这个）。
 *
 * ## 现状（2026-10-16）
 *
 * ⭐ **骨架已通**：总线 → 映射 → 统一出口 → transport。
 * ⏳ **真 transport 待接**：等 ten 的 App-Key + 域名（`digitego.cn/api/v0/*`），
 *    届时把 `memoryTransport` 换成 aptabase SDK 的一层包装即可 ——
 *    **本模块之外不用改任何代码**（契约在 `types.ts`）。
 *
 * ⚠️ 为什么现在就能跑：契约先定、实现后接（同 `lib/ipc/` 的手法）。
 */

import type { Bus } from "$lib/events/bus";
import { attachTelemetry } from "./attach";
import { localStorageAdapter } from "./install-id";
import { createReporter, type Reporter } from "./report";
import { memoryTransport, type TelemetryEvent } from "./types";

export { attachTelemetry };
export { createReporter, memoryStorage, type Reporter } from "./report";
export { getInstallId, newInstallId, INSTALL_ID_KEY } from "./install-id";
export { toFirstTime, toTelemetry } from "./map";
export {
  memoryTransport,
  type Props,
  type TelemetryEvent,
  type Transport,
} from "./types";

/** 应用版本（⚠️ 目前写死；接真版本号是下一步 —— 从 tauri 的 app version 拿） */
const APP_VERSION = "0.0.0-dev";

/**
 * 组装一个 reporter（真环境用这个）。
 *
 * ⚠️ **transport 目前是内存版**：收在数组里，控制台能看（开发期用）。
 * 换成真 SDK 就在这一行。
 */
export function createTelemetryReporter(): Reporter {
  const { transport } = memoryTransport();
  return createReporter({
    transport,
    storage: localStorageAdapter(),
    appVersion: APP_VERSION,
  });
}

/**
 * 一键接上总线（App 的 composition root 调这个）。
 *
 * ⭐ 额外返回 `sent`（发出去的事件数组）—— **开发期调试用**：
 * 挂到 window 上就能在 CDP 里断言"到底报了哪些事件"（含红线检查）。
 * 接了真 SDK 之后 `sent` 就没用了（那时去 ten 后台看）。
 */
export function setupTelemetry(bus: Bus): {
  reporter: Reporter;
  detach: () => void;
  sent: TelemetryEvent[];
} {
  const { transport, sent } = memoryTransport();
  const reporter = createReporter({
    transport,
    storage: localStorageAdapter(),
    appVersion: APP_VERSION,
  });
  const detach = attachTelemetry(bus, reporter);
  return { reporter, detach, sent };
}
