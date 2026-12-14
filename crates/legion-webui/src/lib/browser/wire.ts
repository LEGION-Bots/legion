/**
 * `browser:open` 事件 → 界面 —— **`legion_browser_ex` 的最后一公里**（A 方案）。
 *
 * ## 这条链长这样
 *
 * ```text
 * agent 调 legion_browser_ex({action:"open"})
 *   → legion-ides::browser_tool_ex        （开好浏览器后调 BrowserOpenNotifier）
 *   → src-tauri::browser_notifier         （emit "browser:open"）
 *   → 本文件                                （按归属判：当场开 / 忽略）
 *   → wb.openOrFocusApp("browser-cast")   （右栏亮出投屏口）
 * ```
 *
 * ## ⚠️ 判据：只用「是不是当前会话」，不引入 presence
 *
 * 跟 `doc:show` 的 `applyDocShow` 同一条：`activeAgentId` 回答「用户在看哪个会话」，
 * `presence` 回答「用户在不在电脑前」—— 后者是错的维度，别加（会造出 6 格矩阵，收益为零）。
 *
 * 投屏跟文档有一处不同：**不排队**。文档排队是因为产物是静态的、回来还能看；
 * 浏览器投屏是实时的，后台 agent 那台浏览器此刻的状态过一会儿就变了，排队没有意义。
 * 所以非当前会话 = 忽略 + 留痕（不抢焦点），不进待看队列。
 */

import { ipc, type BrowserClosedEvent, type BrowserOpenEvent, type UnlistenFn } from "$lib/ipc";
import { BROWSER_CAST_APP_ID } from "$lib/workbench/model";

/**
 * 事件名 —— **跨语言契约**，必须跟 `src-tauri/src/browser_notifier.rs` 的
 * `EVT_BROWSER_OPEN` 逐字一致。拼错了两边都静默 ⇒ 两边各有一条钉字面量的测试。
 */
export const BROWSER_OPEN_EVT = "browser:open";

/**
 * 第二个事件名 —— 同样**跨语言契约**，跟 `browser_notifier.rs` 的
 * `EVT_BROWSER_CLOSED` 逐字一致。
 */
export const BROWSER_CLOSED_EVT = "browser:closed";

/** `applyBrowserOpen` 要的几件事 —— 用回调，不直接 import store，为了能单测。 */
export type BrowserOpenDeps = {
  /** 用户现在在看哪个会话（`wb.view.agent?.id`）。每次事件现读，不缓存。 */
  currentAgentId: () => string;
  /**
   * ⭐ 把投屏 app 摆到眼前（`wb.openOrFocusApp`）—— 同 app 不堆 tab，
   * 已经开着就聚焦，而不是每来一条事件开一个。
   */
  openCast: (appId: string) => void;
};

/** 一条事件的结果 —— 两种都要能说出来（静默丢弃最难查）。 */
export type BrowserOpenOutcome = "opened" | "ignored-no-owner" | "ignored-other-agent";

/**
 * 一条事件落到界面 —— **纯逻辑**（不碰 IPC、不碰 store 实例）。
 *
 * | outcome | 含义 |
 * |---|---|
 * | `opened` | 当前会话 ⇒ 亮出投屏 |
 * | `ignored-no-owner` | 事件没带 `agentId`（契约破了）|
 * | `ignored-other-agent` | 别的会话开的 ⇒ 不抢焦点 |
 */
export function applyBrowserOpen(e: BrowserOpenEvent, deps: BrowserOpenDeps): BrowserOpenOutcome {
  const owner = (e.agentId ?? "").trim();
  // 缺 agentId = 契约破了（后端漏带）。不能当成当前会话去改布局。
  if (owner === "") return "ignored-no-owner";

  if (owner === deps.currentAgentId()) {
    deps.openCast(BROWSER_CAST_APP_ID);
    return "opened";
  }

  // 别的会话开的浏览器 —— 不抢焦点。投屏是实时流，不排队。
  return "ignored-other-agent";
}

/**
 * 挂上订阅。**返回 `unlisten`** —— 退出登录 / 换账号时能拆掉。
 *
 * ⚠️ `listen` 是异步注册的：不 `await` 可能漏掉最早那条（同 `wireDocShow`）。
 */
export async function wireBrowserOpen(deps: BrowserOpenDeps): Promise<UnlistenFn> {
  return ipc.listen(BROWSER_OPEN_EVT, (e) => {
    const outcome = applyBrowserOpen(e, deps);
    // 留痕：ignored-* 都是「后端发了、界面没动」—— 不记的话排查时
    // 只能看到「agent 开了浏览器」，没有任何反证。
    if (outcome === "ignored-no-owner") {
      console.warn("[browser] 忽略开屏通知（缺 agentId，契约破了）：", e);
    } else if (outcome === "ignored-other-agent") {
      console.info("[browser] 别的会话开了浏览器，不抢焦点：", e);
    }
  });
}

/* ─────────────── 反向：agent 把浏览器关了 ─────────────── */

/** `applyBrowserClosed` 要什么 —— 同样用回调，为了能单测。 */
export type BrowserClosedDeps = {
  /**
   * 把**那个 agent** 的 browser-cast tab 销掉。返回真销了（`false` = 本来就没这个 tab）。
   *
   * ⚠️ 必须能处理**不是当前会话**的 agent（`browser:closed` 不判当前会话）。
   */
  closeCastTab: (agentId: string) => boolean;
};

/** 一条关闭事件的结果 —— 每个分支都要能说出来。 */
export type BrowserClosedOutcome = "closed-tab" | "no-tab" | "ignored-no-owner";

/**
 * agent 关了浏览器 ⇒ 把它的投屏 tab 销掉。**纯逻辑**（不碰 IPC、不碰 store 实例）。
 *
 * | outcome | 含义 |
 * |---|---|
 * | `closed-tab` | 销掉了那个会话的投屏 tab |
 * | `no-tab` | 浏览器关了、但那边本来就没开投屏（正常，不是错）|
 * | `ignored-no-owner` | 事件没带 `agentId`（契约破了）|
 *
 * ## ⚠️ 这里**不**回叫 `castCloseTab`
 *
 * 浏览器已经退了，再发一条「退实例」的命令有两层坏处：
 * ① 语义上多了一次无用的 IPC（`quit` 虽然幂等，但那是巧合，不是判据）；
 * ② **真会误杀的竞态**：事件在界面这边异步落地，agent 完全可能已经重新
 *    `open` 了一个新实例 —— 一条晚到的 `castCloseTab` 按 profile 反查后
 *    退掉的就是**新那个**。所以这里只销 tab（销 tab 会让 CastApp 卸载，
 *    卸载的 cleanup 自己会发 `castClose` 停帧源）。
 */
export function applyBrowserClosed(e: BrowserClosedEvent, deps: BrowserClosedDeps): BrowserClosedOutcome {
  const owner = (e.agentId ?? "").trim();
  // 缺 agentId = 不知道销哪个会话的 tab。宁可不销，也不能猜一个。
  if (owner === "") return "ignored-no-owner";
  return deps.closeCastTab(owner) ? "closed-tab" : "no-tab";
}

/**
 * 挂上反向订阅。**返回 `unlisten`**。
 *
 * ⚠️ 同样得 `await`：不 `await` 可能漏掉最早那条（同 `wireBrowserOpen`）。
 */
export async function wireBrowserClosed(deps: BrowserClosedDeps): Promise<UnlistenFn> {
  return ipc.listen(BROWSER_CLOSED_EVT, (e) => {
    const outcome = applyBrowserClosed(e, deps);
    if (outcome === "ignored-no-owner") {
      console.warn("[browser] 忽略关屏通知（缺 agentId，契约破了）：", e);
    } else if (outcome === "no-tab") {
      // 正常路径：agent 关浏览器时那个会话根本没开投屏 —— 不是错，但不留痕
      // 的话排查时只能看到「事件发了、界面没动」，没有任何反证。
      console.info("[browser] 浏览器已关，但那个会话没开投屏 tab：", e);
    }
  });
}
