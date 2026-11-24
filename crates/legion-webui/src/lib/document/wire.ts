/**
 * `doc:show` 事件 → 界面 —— **`legion_show` 的最后一公里**。
 *
 * ## 这条链现在长这样（2026-11-23）
 *
 * ```text
 * agent 调 legion_show({path:"报告.html"})
 *   → legion-core::document::show          （判据：HTML ⇒ ShowMode::Embedded，不开窗口）
 *   → legion-ides::show_tool               （调 DocPresenter）
 *   → src-tauri::doc_presenter             （emit "doc:show"）
 *   → 本文件                                （按归属过滤）
 *   → docApp.open(path) + 开右栏的文档 tab
 * ```
 *
 * 前面每一段都有自己的测试；这一段断掉的表现是 **agent 说「已打开」而屏幕上什么都没有**
 * —— 所以 `applyDocShow` 做成纯函数，单独钉住。
 *
 * ## ⚠️ 为什么「只在自己正在看的那个 agent 时才动右栏」
 *
 * 后端**从不判断**「用户在看谁」—— 它只把 `agentId` 带上来（同 `agent:stream` 的归属判据：
 * 归属是出口的知识，不是事件内容的知识）。
 *
 * 判断在这里做，理由是**代价不对称**：
 *
 * | 选择 | 错的时候什么样 |
 * |---|---|
 * | 谁展都开（不滤） | 用户在看 t2 写代码，t1 在后台跑出一份报告 ⇒ **t2 的布局被改了**，还说不清是谁干的 |
 * | 只在自己看的时开（当前） | t1 的报告不自动弹 —— 但它的 `toolResult` 就在聊天里，切过去一目了然 |
 *
 * 后者错得轻且可解释。
 */

import { ipc, type DocShowEvent, type UnlistenFn } from "$lib/ipc";

/**
 * 文档 app 的 id。
 *
 * ⚠️ 必须跟 `workbench/fixtures.ts` 里那条 `id` 逐字一致 ——
 * 拼错了不会报错，表现是「内容换了但 tab 没打开」（`openTab` 找不到这个 app，
 * 就按目录里没有它处理）。`wire.test.ts` 有一条对账断言。
 */
export const DOC_APP_ID = "doc-viewer";

/**
 * 事件名 —— **跨语言契约**，必须跟 `src-tauri/src/doc_presenter.rs` 的
 * `EVT_DOC_SHOW` 逐字一致。
 *
 * ⚠️ 拼错了：Rust 编译不报错、前端也收不到，**两边都静默**。
 * ⇒ 两边各有一条钉字面量的测试（那边 `event_name_is_stable`，这边 `wire.test.ts`）。
 */
export const DOC_SHOW_EVT = "doc:show";

/** `applyDocShow` 要的两件事 —— 用回调而不是直接 import store，是为了能单测。 */
export type DocShowDeps = {
  /** 用户**现在**在看哪个 agent（`workbench` store 的 `activeAgentId`）。 */
  currentAgentId: () => string;
  /** 让文档 app 看这一份（`docApp.open`）。
   *
   * ⚠️ 第二个参数是**可写件**（PDF 的副本）—— `null` = 这份不能标注。
   * 不给默认值、不在这里回退到 `path`：那个等号就是 #943（标注写进原件）。
   */
  open: (path: string, editing: string | null) => void;
  /** 把文档 app 摆到用户眼前（开右栏 + 激活/新建 tab）。 */
  showApp: () => void;
};

/** `applyDocShow` 做了什么 —— 三种结果都要能说出来（静默丢弃是最难查的）。 */
export type DocShowOutcome = "opened" | "ignored-empty-path" | "ignored-other-agent";

/**
 * 一条事件落到界面 —— **纯逻辑**（不碰 IPC、不碰 store 实例）。
 *
 * ⚠️ 先后顺序有意义：**先换内容，再摆出来**。反过来的话，用户会先看到
 * 上一份文档、下一帧才变成新的（一闪）。
 */
export function applyDocShow(e: DocShowEvent, deps: DocShowDeps): DocShowOutcome {
  const path = (e.path ?? "").trim();
  if (path === "") return "ignored-empty-path";
  const owner = (e.agentId ?? "").trim();
  if (owner === "" || owner !== deps.currentAgentId()) return "ignored-other-agent";
  deps.open(path, e.editing ?? null);
  deps.showApp();
  return "opened";
}

/**
 * 挂上订阅。**返回 `unlisten`** —— 退出登录 / 换账号时要能拆掉。
 *
 * ⚠️ `listen` 是异步注册的：不 `await` 可能漏掉最早那几条
 * （同 `wireDomainChanges` 那条教训，`App.svelte` 里是 await 的）。
 */
export async function wireDocShow(deps: DocShowDeps): Promise<UnlistenFn> {
  return ipc.listen(DOC_SHOW_EVT, (e) => {
    const outcome = applyDocShow(e, deps);
    if (outcome !== "opened") {
      // ⚠️ 留痕：这两条都是「后端发了、界面没动」—— 不记的话排查时
      //    只能看到「agent 说打开了」，没有任何反证。
      console.warn(`[doc] 忽略展示请求（${outcome}）：`, e);
    }
  });
}
