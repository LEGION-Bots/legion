/**
 * 埋点模块的**组装点**（对外只暴露这个）。
 *
 * ## 现状（2026-12-15 · #1557）
 *
 * ⭐ **骨架已通**：总线 → 映射 → 统一出口 → transport。
 * ⭐ **接线已挂**（#1292）：`installTelemetry()` —— `App.svelte` 的 `onMount` 调它，
 *    从此「组装好的 reporter」真的接上了总线，并开始报生命周期三个事件。
 * ⭐ **真 transport 已接**（#1557）：每条事件 → 壳的 `telemetryPost` → `POST /api/v0/events`
 *    （`createDgcTransport`，走壳而不是前端 `fetch` 的原因见那儿）。
 *
 * ⚠️ 为什么走壳：dgc 的 CORS 白名单没放行 `http://tauri.localhost`（Windows 生产的
 *    webview origin）⇒ 前端直接 `fetch` 会被 WebView2 拦掉，而埋点是「可丢」的
 *    —— 它会安静地 0 条。实测记录在 `telemetry_cmds.rs` 文件头。
 *
 * ## ⚠️⚠️ 「模块自洽」≠「链路已通」（#1292 的教训）
 *
 * 这个文件头原来写着「本模块之外不用改任何代码」，于是被读成了「已经接好了」。
 * 事实是：`setupTelemetry()` **全仓零调用点**，`app_started` / `heartbeat` /
 * `app_closed` 一个都没实现 —— 换掉 transport 也一条都发不出去。
 *
 * ⇒ 判据是**调用点**（谁在启动路径上调它），不是这个文件的完成度。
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
import { isDevBuild } from "$lib/platform/build-mode";
import { localStorageAdapter } from "./install-id";
import { bindExit, createLifecycle, type Lifecycle } from "./lifecycle";
import { createReporter, type Reporter } from "./report";
import { type TelemetryEvent, type Transport } from "./types";
import { currentLocale, newSessionId, toWireEvent, type WireContext } from "./wire";

export { pickTelemetryEnv };
export type { TelemetryEnv };

export { attachTelemetry };
export { createReporter, memoryStorage, type Reporter } from "./report";
export {
  APP_CLOSED,
  APP_STARTED,
  bindExit,
  createLifecycle,
  HEARTBEAT,
  HEARTBEAT_INTERVAL_MS,
  type Lifecycle,
  type LifecycleDeps,
  type PageLike,
} from "./lifecycle";
export { getInstallId, newInstallId, INSTALL_ID_KEY } from "./install-id";
export { toFirstTime, toTelemetry } from "./map";
export {
  memoryTransport,
  type Props,
  type TelemetryEvent,
  type Transport,
} from "./types";
export { currentLocale, newSessionId, SDK_VERSION, toWireEvent, type WireContext, type WireEvent } from "./wire";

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
 * 拼出本次运行的**线格式上下文**（`sessionId` 一次运行一个 —— 见 `wire.ts::newSessionId`）。
 */
function wireContext(env: TelemetryEnv): WireContext {
  return {
    sessionId: newSessionId(Date.now()),
    appVersion: env.appVersion,
    isDebug: isDevBuild() === true,
    locale: currentLocale(),
    now: () => new Date(),
  };
}

/**
 * ⭐ **真 transport**（issue #1557）—— 每条事件立刻 `POST /api/v0/events`（经壳的 `telemetryPost`）。
 *
 * ## 三件想清楚的事
 *
 * - **为什么走壳的 IPC 而不是前端 `fetch`**：dgc 的 CORS 白名单里没有
 *   `http://tauri.localhost`（Windows 生产的 webview origin）⇒ WebView2 会拦掉，
 *   而埋点是「可丢」的 ⇒ 会安静地 0 条。实测见 `telemetry_cmds.rs` 文件头。
 * - **不攒批**：事件量很小（启动 1 条 + 每小时 1 跳 + 关窗 1 条 + 少量总线事件），
 *   远低于 120 次/分 的限流。攒批要定时器 + 关窗 flush，换不来东西。
 * - **不重试**：埋点是「可丢」（`docs/telemetry.md` §6.2）；4xx 更不能重投。
 *
 * ⚠️ `sent` 仍然记账 —— **dev 构建挂到 window 上做 CDP 断言用**（见 `installTelemetry`）。
 * 真环境里这份数组没人看，也只是几个对象。
 */
function createDgcTransport(sent: TelemetryEvent[], ctx: WireContext): Transport {
  return (e) => {
    sent.push(e);
    void ipc
      .call("telemetryPost", { endpoint: "events", body: [toWireEvent(e, ctx)] })
      .then((r) => {
        if (r.status >= 300) {
          // 可丢 —— 但**要出声**：静默兜底会让「埋点整条没通」永远没人发现
          console.warn(`[legion] 埋点被拒（${r.status}），本条丢弃：${r.body.slice(0, 120)}`);
        }
      })
      .catch((err) => {
        console.warn("[legion] 埋点上报失败（可丢）", err);
      });
  };
}

/**
 * 组装一个 reporter（真环境用这个）。
 *
 * transport = 真 dgc 端点（#1557）。单测不走这儿——它们用 `memoryTransport`。
 */
export async function createTelemetryReporter(): Promise<Reporter> {
  const env = await resolveTelemetryEnv();
  const sent: TelemetryEvent[] = [];
  return createReporter({
    transport: createDgcTransport(sent, wireContext(env)),
    storage: localStorageAdapter(),
    ...env,
  });
}

/**
 * 一键接上总线（App 的 composition root 调这个）。
 *
 * ⭐ 额外返回 `sent`（发出去的事件数组）—— **开发期调试用**：
 * 挂到 window 上就能在 CDP 里断言"到底报了哪些事件"（含红线检查）。
 */
export async function setupTelemetry(bus: Bus): Promise<{
  reporter: Reporter;
  detach: () => void;
  sent: TelemetryEvent[];
  /** 实际用上的环境（调试 / CDP 断言用 —— 一眼看出是真是降级） */
  env: TelemetryEnv;
}> {
  const sent: TelemetryEvent[] = [];
  // ⚠️ **先 await 拿到环境，再挂总线** —— 反过来的话，环境到达前
  //    发生的总线事件会带着降级值发出去（而埋点事件一旦发出就追不回来了）。
  //    代价是 App 启动多等一次本机 IPC（毫秒级）。
  const env = await resolveTelemetryEnv();
  const reporter = createReporter({
    transport: createDgcTransport(sent, wireContext(env)),
    storage: localStorageAdapter(),
    ...env,
  });
  const detach = attachTelemetry(bus, reporter);
  // ⭐ 把 install_id 同步给壳 —— Rust panic 上报（`telemetry_cmds::report_panic`）
  //    读不到 localStorage，只能拿一份拷贝。失败不影响任何事（panic 上报就不带那个键）。
  void ipc.call("telemetrySetInstallId", { installId: reporter.installId() }).catch(() => {});
  return { reporter, detach, sent, env };
}

/**
 * ⭐ **一键接线** —— `App` 的 composition root 只调这一个（issue #1292）。
 *
 * ## 它把四件事绑在一起
 *
 * | 事 | 不做的后果 |
 * |---|---|
 * | `setupTelemetry(bus)` | 总线事件没人听 ⇒ 一条埋点都没有（#1292 的原始症状） |
 * | `lifecycle.start()` | 没有 `app_started` ⇒ **DAU 算不出来** |
 * | `bindExit(window, stop)` | 没有 `app_closed` ⇒ 时长算不出来 |
 * | 定时心跳 | 常驻不关的机器当天「看不见」 ⇒ 11-29 那个反例 |
 *
 * ## 为什么不在 `main.ts` 里接
 *
 * `main.ts` 里有三个入口（Tauri 主窗口 / 外部 viewer / `?skip-login` 快通道），
 * 而**只有主窗口该报启动** —— viewer 是「看一份文档」的副窗口，把它算进 DAU
 * 就是虚增。`App.svelte` 恰好只在主窗口挂载（`Root` / `App` / `ViewerApp` 三选一
 * 在 `main.ts` 就分好了），所以接线点放这里。
 *
 * ## ⚠️ 为什么 `start()` 在最后一步
 *
 * 前面每一步都可能失败（IPC 超时、localStorage 被禁）。若先报 `app_started`
 * 再失败，后台会看到「启动过、但没有任何后续」的装置 —— 那是假数据。
 *
 * 反过来，**没 start 就不报**是结构性的：`createLifecycle` 的 `stop` 在没
 * `start` 过时什么都不做（见 `lifecycle.ts`）。
 *
 * ## 返回：卸载函数（`onMount` 的清理）
 *
 * ⚠️ 在 `await` 还没回来时就被卸载（登录页切走 / HMR）也要正确收尾 ——
 * `disposed` 标记挡住「晚到的接线」，否则会留下一份永远不 detach 的订阅。
 *
 * @param bus 领域事件总线（`getBus()`）
 * @returns 卸载函数：解绑退出钩子 → 报 `app_closed` → 退订总线
 */
export function installTelemetry(bus: Bus): () => void {
  let disposed = false;
  let teardown: (() => void) | null = null;

  void (async () => {
    try {
      const { reporter, detach, sent, env } = await setupTelemetry(bus);

      const lifecycle = createLifecycle({
        report: (name, props) => reporter.report(name, props),
        now: () => Date.now(),
        setTimer: (fn, ms) => setInterval(fn, ms),
        clearTimer: (handle) => clearInterval(handle as ReturnType<typeof setInterval>),
      });

      const unbindExit = bindExit(window, lifecycle.stop);
      lifecycle.start();

      /*
       * ⭐ **dev 构建才把事件数组挂到 window 上**（CDP 断言用）。
       *
       * 它让「事件真的发出去了、字段对不对」可以被外部验证 —— 不然接真
       * transport 之前整条链路是黑盒，只能靠单测推断。
       *
       * ⚠️ release 不挂：那是把内部状态摆在任何能开 devtools 的人面前，
       * 而它对这个应用没有任何用户价值。
       */
      if (isDevBuild() === true) {
        window.__legionTelemetry = { reporter, sent, env, lifecycle };
      }

      const dispose = () => {
        unbindExit();
        // ⚠️ 先报退出再退订：反过来的话，最后那条 `app_closed` 之前的事件
        //    还能进来，但退出之后进来的就再也没人听（无害但会让人误判顺序）。
        lifecycle.stop();
        detach();
        if (window.__legionTelemetry?.reporter === reporter) {
          delete window.__legionTelemetry;
        }
      };

      if (disposed) {
        dispose();
        return;
      }
      teardown = dispose;
    } catch (e) {
      /*
       * ⚠️ 埋点接线失败**绝不向上抛** —— `docs/telemetry.md` §2 那条
       * 「坏了不该拖垮应用」。但**要出声**：静默兜底会让「埋点整条没接上」
       * 永远没人发现，那正是 #1292 花了半天才查出来的形状。
       */
      console.warn("[legion] 埋点接线失败，本次运行不上报", e);
    }
  })();

  return () => {
    disposed = true;
    teardown?.();
    teardown = null;
  };
}

declare global {
  interface Window {
    /** dev 构建下的埋点调试出口（见 `installTelemetry`）——**release 里不存在** */
    __legionTelemetry?: {
      reporter: Reporter;
      sent: TelemetryEvent[];
      env: TelemetryEnv;
      lifecycle: Lifecycle;
    };
  }
}