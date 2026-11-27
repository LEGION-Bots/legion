/**
 * `doc:show` 事件 → 界面 —— **`legion_show` 的最后一公里**。
 *
 * ## 这条链现在长这样（2026-11-27 更新）
 *
 * ```text
 * agent 调 legion_show({path:"报告.html"})
 *   → legion-core::document::show          （判据：HTML ⇒ ShowMode::Embedded，不开窗口）
 *   → legion-ides::show_tool               （调 DocPresenter）
 *   → src-tauri::doc_presenter             （emit "doc:show"）
 *   → 本文件                                （按归属分流：当场开 / 入队）
 *   → wb.openDoc(path, editing)  或  pending.enqueue(...)
 * ```
 *
 * 前面每一段都有自己的测试；这一段断掉的表现是 **agent 说「已打开」而屏幕上什么都没有**
 * —— 所以 `applyDocShow` 做成纯函数，单独钉住。
 *
 * ## ⚠️⚠️ 2026-11-27（#1116）：这里原来有个**产物凭空消失**的 P1
 *
 * 以前的判据是「**只有用户正在看这个 agent 的会话时才动右栏，否则什么都不做**」。
 * 理由是「代价不对称」（见下面那张表）。但那个理由只对了一半：
 *
 * | 情形 | 以前 | 现在 |
 * |---|---|---|
 * | 用户在看 t1，t1 展文档 | 当场开 | 当场开（不变） |
 * | 用户在看 t2，t1 展文档 | **丢掉** | **入队**，不抢焦点 |
 * | 用户在别处 / 不在电脑前 | **丢掉** | **入队** |
 *
 * 「不抢焦点」是对的（别改用户正在看的布局），但**「丢掉」不是**：
 * 用户回来以后那份产物没了，而 agent 拿到的回执照样是绿的。
 * 实测日志 11 条 `ignored-other-agent`，横跨 er / leevirs / ade / hemo 四个 agent。
 *
 * ⇒ 现在改成**入队**（`queued`），用户回来在右栏看到「有 N 份待看」，
 * 点开就是原文，agent 不需要重发一次。
 *
 * ## ⚠️ 为什么「用户在场/离开」这个感知**不参与**这个判据
 *
 * 看着像该用（`presence` 都现成了），但它是**错的维度**：
 *
 * | 感知 | 回答的问题 |
 * |---|---|
 * | `presence`（present/away/unknown） | 用户**在不在电脑前** |
 * | `activeAgentId`（本文件用的） | 用户在**看哪个会话** |
 *
 * 用户盯着 t1 的会话，t1 展文档 ⇒ 当场开就对了，**哪怕他三秒后切走**。
 * 用户离开电脑 ⇒ `activeAgentId` 还是他离开前那个 ⇒ 照样当场开，
 * 回来就看见 —— 那正是"要成功"的样子，不需要额外排队。
 *
 * 真正需要入队的是**另一个维度**：这份文档不属于当前会话。
 * 那时不管用户在不在，**都不能抢焦点**，但**也不能丢**。
 *
 * ⇒ 加 `presence` 进来只会制造第二份判据（而且要处理 present/away/unknown × 
 * 是不是当前会话 = 6 格的矩阵），收益为零。**别加。**
 *
 * ## 2026-11-25：`open` + `showApp` 两跳合成一跳（`openDoc`）
 *
 * 多开之前是「先 `docApp.open` 换内容，再 `openOrFocusApp` 把它摆出来」——
 * 两个动作、两处状态。多开之后「哪一份」活在 **tab** 上，所以只剩一个动作：
 * `openDoc(path, editing)`。顺序（先建好 tab 再激活）收进 workbench store。
 */

import { ipc, type DocShowEvent, type UnlistenFn } from "$lib/ipc";
import { DOC_VIEWER_APP_ID } from "$lib/workbench/model";
import type { PendingDoc } from "./pending";

/**
 * 文档 app 的 id。
 *
 * ⚠️ 事实源在 `workbench/model.ts`（`appIdOfTarget` 也要它），这里只是
 * **重导出**给老引用。`wire.test.ts` 有一条对账断言钉着它跟目录里那条一致。
 */
export const DOC_APP_ID = DOC_VIEWER_APP_ID;

/**
 * 事件名 —— **跨语言契约**，必须跟 `src-tauri/src/doc_presenter.rs` 的
 * `EVT_DOC_SHOW` 逐字一致。
 *
 * ⚠️ 拼错了：Rust 编译不报错、前端也收不到，**两边都静默**。
 * ⇒ 两边各有一条钉字面量的测试（那边 `event_name_is_stable`，这边 `wire.test.ts`）。
 */
export const DOC_SHOW_EVT = "doc:show";

/** `applyDocShow` 要的几件事 —— 用回调而不是直接 import store，是为了能单测。 */
export type DocShowDeps = {
  /** 用户**现在**在看哪个 agent（`workbench` store 的 `activeAgentId`）。 */
  currentAgentId: () => string;
  /**
   * ⭐ **把这一份摆到用户眼前**（`workbench` store 的 `openDoc`）。
   *
   * 至于「新开一格还是聚焦已有的那格」，那是 store 的判据 ——
   * 这里只管把 `(哪一份, 写哪一份)` 交下去。
   *
   * ⚠️ 第二个参数是**可写件**（PDF 的副本）—— `null` = 这份不能标注。
   * 不给默认值、不在这里回退到 `path`：那个等号就是 #943（标注写进原件）。
   */
  openDoc: (path: string, editing: string | null) => void;
  /**
   * ⭐ **放进「待看」**（#1116）—— 不是当前会话时走这条，**不抢焦点**。
   *
   * ⚠️ 为什么是回调而不是在这里直接调 store：`applyDocShow` 是纯函数
   * （不碰 IPC、不碰 store 实例），那才测得出「哪种事件该动界面、哪种不该」。
   */
  enqueue: (doc: PendingDoc) => void;
  /** 现在几点（毫秒）。**注入而不是 `Date.now()`** —— 否则测试要跟真实时间赛跑。 */
  now: () => number;
};

/**
 * `applyDocShow` 做了什么 —— **四种结果都要能说出来**（静默丢弃是最难查的）。
 *
 * | outcome | 含义 | agent 那边 |
 * |---|---|---|
 * | `opened` | 当场摆到眼前了 | 用户看得见 |
 * | `queued` | 进「待看」了（不是当前会话） | 用户**现在还看不见**，回来能看 |
 * | `ignored-empty-path` | 路径是空的 | 参数错了 |
 * | `ignored-no-owner` | 事件里没有 `agentId`（契约破了） | 界面的 bug |
 *
 * ⚠️ `ignored-no-owner` 和 `ignored-other-agent` 以前是**同一个字符串** ——
 * 那让「契约破了」和「正常排队」在日志里长得一模一样，排查时无法区分。
 * 现在 `ignored-other-agent` 已经不存在了：那种情况**变成了 `queued`**。
 */
export type DocShowOutcome =
  | "opened"
  | "queued"
  | "ignored-empty-path"
  | "ignored-no-owner";

/**
 * 一条事件落到界面 —— **纯逻辑**（不碰 IPC、不碰 store 实例）。
 */
export function applyDocShow(e: DocShowEvent, deps: DocShowDeps): DocShowOutcome {
  const path = (e.path ?? "").trim();
  if (path === "") return "ignored-empty-path";

  const owner = (e.agentId ?? "").trim();
  // ⚠️ 缺 `agentId` = 契约破了（后端漏带）。**不能**当成「用户在看的那份」——
  //    那会用一个不知道谁展的文档改掉用户的布局。
  //    以前它和 `queued` 共用一个字符串，日志里分不开；现在分开。
  if (owner === "") return "ignored-no-owner";

  // 第二个参数不写默认值、不回退到 path —— 见 `DocShowDeps.openDoc` 的注释。
  const editing = e.editing ?? null;

  if (owner === deps.currentAgentId()) {
    deps.openDoc(path, editing);
    return "opened";
  }

  // ⭐ **不是当前会话 ⇒ 入队，不碰布局**（#1116 的正中间）。
  //    不调 `openDoc`：那会 `wbOpen = true` + 激活 tab = 把用户正在看的东西顶掉。
  deps.enqueue({ agentId: owner, path, editing, at: deps.now() });
  return "queued";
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
    // ⚠️ 留痕：`ignored-*` 都是「后端发了、界面没动」—— 不记的话排查时
    //    只能看到「agent 说打开了」，没有任何反证。
    //    `queued` 也记：它是「东西没丢，但用户还没看见」，是排查的起点。
    if (outcome === "ignored-empty-path" || outcome === "ignored-no-owner") {
      console.warn(`[doc] 忽略展示请求（${outcome}）：`, e);
    } else if (outcome === "queued") {
      console.info(`[doc] 进待看（不是当前会话）：`, e);
    }
  });
}
