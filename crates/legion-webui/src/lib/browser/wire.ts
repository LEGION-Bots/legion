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

import { ipc, type BrowserOpenEvent, type UnlistenFn } from "$lib/ipc";
import { BROWSER_CAST_APP_ID } from "$lib/workbench/model";

/**
 * 事件名 —— **跨语言契约**，必须跟 `src-tauri/src/browser_notifier.rs` 的
 * `EVT_BROWSER_OPEN` 逐字一致。拼错了两边都静默 ⇒ 两边各有一条钉字面量的测试。
 */
export const BROWSER_OPEN_EVT = "browser:open";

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
