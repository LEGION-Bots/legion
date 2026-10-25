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
import { ipc } from "$lib/ipc";
import { attachTelemetry } from "./attach";
import {
  FALLBACK_OS,
  FALLBACK_VERSION,
  pickTelemetryEnv,
  type TelemetryEnv,
} from "./env";
import { localStorageAdapter } from "./install-id";
import { createReporter, type Reporter } from "./report";
import { memoryTransport, type TelemetryEvent } from "./types";

export { pickTelemetryEnv };
export type { TelemetryEnv };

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

/**
 * 从壳拿环境信息（版本 + OS）—— **这里只负责调 IPC**，判断在 `pickTelemetryEnv`。
 *
 * ## 为什么可能失败
 *
 * 三种运行环境里有一条拿不到：
 *
 * | 环境 | adapter | `osInfo` |
 * |---|---|---|
 * | Tauri 窗口 | tauri | ✅ 真命令 |
 * | 快通道（`npm run dev`） | mock | ✅ 夹具（值故意是 `"mock"`） |
 * | **外部浏览器 viewer** | http | ❌ **不支持**（那边只有文档展示） |
 *
 * 埋点的原则是 **坏了不该拖垮应用**（见 `report.ts` 的「投递失败不抛」），
 * 所以这里**降级而不是抛出**；但**降级要出声**
 * （`console.warn`）—— 静默兜底会让「环境不全」永远没人发现。
 *
 * ⚠️ 用 `allSettled` 而不是 `all`：两个命令互不依赖，
 * 版本拿不到不该连累 OS（反之亦然）。
 */
export async function resolveTelemetryEnv(): Promise<TelemetryEnv> {
  const [version, platform] = await Promise.allSettled([
    ipc.call("getVersion", {}),
    ipc.call("osInfo", {}),
  ]);

  // 降级要**出声** —— 静默兜底会让「环境不全」永远没人发现
  if (version.status === "rejected") {
    console.warn("[legion] 拿不到应用版本，埋点降级为", FALLBACK_VERSION, version.reason);
  }
  if (platform.status === "rejected") {
    console.warn("[legion] 拿不到平台信息，埋点降级为", FALLBACK_OS, platform.reason);
  }

  return pickTelemetryEnv(version, platform);
}

/**
 * 组装一个 reporter（真环境用这个）。
 *
 * ⚠️ **transport 目前是内存版**：收在数组里，控制台能看（开发期用）。
 * 换成真 SDK 就在这一行。
 */
export async function createTelemetryReporter(): Promise<Reporter> {
  const { transport } = memoryTransport();
  const env = await resolveTelemetryEnv();
  return createReporter({
    transport,
    storage: localStorageAdapter(),
    ...env,
  });
}

/**
 * 一键接上总线（App 的 composition root 调这个）。
 *
 * ⭐ 额外返回 `sent`（发出去的事件数组）—— **开发期调试用**：
 * 挂到 window 上就能在 CDP 里断言"到底报了哪些事件"（含红线检查）。
 * 接了真 SDK 之后 `sent` 就没用了（那时去 ten 后台看）。
 */
export async function setupTelemetry(bus: Bus): Promise<{
  reporter: Reporter;
  detach: () => void;
  sent: TelemetryEvent[];
  /** 实际用上的环境（调试 / CDP 断言用 —— 一眼看出是真是降级） */
  env: TelemetryEnv;
}> {
  const { transport, sent } = memoryTransport();
  // ⚠️ **先 await 拿到环境，再挂总线** —— 反过来的话，环境到达前
  //    发生的总线事件会带着降级值发出去（而埋点事件一旦发出就追不回来了）。
  //    代价是 App 启动多等一次本机 IPC（毫秒级）。
  const env = await resolveTelemetryEnv();
  const reporter = createReporter({
    transport,
    storage: localStorageAdapter(),
    ...env,
  });
  const detach = attachTelemetry(bus, reporter);
  return { reporter, detach, sent, env };
}
