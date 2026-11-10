/**
 * 消息 footer 的**纯函数层** —— 判据住这里，组件只管渲染。
 *
 * 对应 #292（拆组件）+ #276（「继续」按钮）。
 *
 * ## 为什么要有这个文件
 *
 * `AGENTS.md` §2.4：**状态不能只活在组件里**。
 * 判据：一段逻辑只能在浏览器里点着看、写不出单测 ⇒ 它该被挪出组件。
 *
 * 这个文件里全是**纯函数**（无 DOM、无 IPC、无 store），所以：
 * - `npm test` 秒级可验
 * - 组件里只剩「把函数结果画出来」
 *
 * ## 两个组件（#292 的核心拆分）
 *
 * | 组件 | 是什么 | 显示条件 |
 * |---|---|---|
 * | `<TurnStatus>` | 这一轮**发生了什么事**（耗时 / tokens / 缓存） | **有数据才画** |
 * | `<MessageActions>` | 你能**对它做什么**（复制 / 下载 / 继续） | **done 就画**（跟数据无关） |
 *
 * ⚠️ 拆开的**关键收益**：v1 是把两者当一个东西，条件写成
 * `showTotal && elapsedMs !== undefined` —— **一个门槛管两件事**。
 * 后果是从库里读回来的老消息没有 `elapsedMs` ⇒ 整行不渲染 ⇒
 * **连复制按钮都没有**。
 */

import type { AssistantTurn, ChatMessage } from "$lib/ipc/contract";
import { buildTrace } from "./trace";

/**
 * 这一轮是不是**异常终态**（没答完 / 答坏了）。
 *
 * ⚠️ 三个维度都要看，它们**能同时成立**：
 *
 * | 字段 | 回答什么 |
 * |---|---|
 * | `status === "error"` | 这一轮整体挂了 |
 * | `lastFinish` | 最后一次模型回复怎么停的（`length` = 被截断） |
 * | `iters[].endReason` | 每次迭代怎么结束的（`aborted` / `max_iterations` / `failed`） |
 *
 * ⭐ 只看其中任一个都会漏：
 * - 只看 `status` ⇒ 「跑满迭代」和「被截断」都不是 `error`，漏掉
 * - 只看 `lastFinish` ⇒ 用户按 STOP（`aborted`）时 `lastFinish` 可能没有值
 * - 只看 `endReason` ⇒ 模型被内容策略拦截时迭代是正常结束的
 */
export function isAbnormalFinish(message: AssistantTurn): boolean {
  if (message.status === "error") return true;
  // 被截断 / 被内容策略拦截。
  //
  // ⚠️ **显式穷举，不写 `!== "stop"`** —— `ReplyFinishKind` 只有
  // `"length" | "content_filter"` 两个值，**没有 "stop"**（正常收尾是字段缺席）。
  // 写成 `!== 某值` 等于让将来新增的 finish kind 静默落进「异常」或「正常」，
  // 而它该被显式判断。见 AGENTS.md：「不破是运气不是契约」。
  if (message.lastFinish === "length" || message.lastFinish === "content_filter") {
    return true;
  }
  // 迭代级：中断 / 跑满上限 / 失败
  return message.iters.some((it) => it.endReason !== undefined);
}

/**
 * 要不要显示「继续」按钮。
 *
 * ## 两个条件，缺一不出（煊 2026-11-10 拍板）
 *
 * 1. **必须是最后一条消息**
 * 2. **必须是异常终态**（「失败了才显示其实更合理」）
 *
 * ## ⚠️ 为什么历史消息上不能给
 *
 * 历史消息后面已经有很多轮了。在那条上点「继续」会在他**当时的位置**
 * 和**用户现在的位置**之间凭空插一条指令 —— 用户看到的和 agent 实际的对不上。
 *
 * @param message 目标消息
 * @param isLatest 是不是这个 agent 的最后一条消息
 */
export function shouldShowContinue(
  message: ChatMessage,
  isLatest: boolean,
): boolean {
  if (!isLatest) return false;
  if (message.kind !== "assistant") return false;
  // 还在跑就没有「继续」可言（它没停）
  if (message.status === "streaming") return false;
  return isAbnormalFinish(message);
}

/**
 * 取这次回复的 **markdown 正文** —— **跟界面上显示的那段完全一致**。
 *
 * ## ⭐ 复用 `trace.report`，不自己拼（2026-11-10 修正）
 *
 * 我第一版是「把**所有** iter 的**所有** `text` part 拼起来」。
 * 那是错的 —— 漏掉了一整类：**过渡语也是 `text`**。
 *
 * ```text
 * iter1 = [text("我先看一下 host.rs"), tool(read_file)]   ← 过渡语，进折叠条
 * iter2 = [text("结论是：submit 只收 &str")]               ← 真正的汇报，显示在外面
 * ```
 *
 * 界面上用户**只看到**「结论是…」（过渡语收在 trace 折叠条里）。
 * 我的第一版会复制「我先看一下 host.rs\n\n结论是…」——
 * **用户复到几句他在屏幕上没见过的话**。
 *
 * ⇒ 判据：**所见即所得**。界面上显示哪段，复制就复制哪段。
 *    `buildTrace(message).report` 正是「界面上显示的那段正文」
 *    （`trace.ts` 里那个「最后一段无 tool 的文字 = 汇报」的终态判据）。
 *
 * ⚠️ **不要在这里再写一遍「哪个 part 算正文」的判断** ——
 *    那是 `trace.ts` 的单一事实源。两处判断必然漂移
 *    （典型：将来 trace 改成「支持多个汇报段」，这里忘了跟）。
 *
 * ## 返回 `null` 而不是 `""`
 *
 * `null` = **这条没有可复制的正文**（纯工具轮 / 还在跑 / 最后一段有工具调用）
 * ⇒ 按钮该 disabled。`""` 会让人以为「复制成功但内容是空的」——
 * **静默空复制比不做更糟**。
 */
export function extractReportText(message: ChatMessage): string | null {
  if (message.kind !== "assistant") return null;

  const report = buildTrace(message).report;
  if (report === undefined) return null;

  const text = report.trim();
  return text === "" ? null : text;
}

/**
 * 下载文件名：`legion-turn-<ISO8601 去掉冒号>.md`
 *
 * ⚠️ **冒号在 Windows 文件名里非法** —— 必须换掉，否则下载会静默失败或
 * 被系统改名（实测过改名的坑：用户拿到一个自己没预期的名字）。
 */
export function downloadFileName(at?: string): string {
  const iso = at ?? new Date().toISOString();
  // `2026-11-10T12:34:56.789Z` → `2026-11-10T12-34-56`
  const safe = iso
    .replace(/\.\d+Z?$/, "") // 去掉毫秒和 Z
    .replace(/[:]/g, "-"); // 冒号非法
  return `legion-turn-${safe}.md`;
}

/**
 * 组装要下载的 markdown 文件内容。
 *
 * 极小的 front-matter，只放**看图就知道是什么**的三个字段 ——
 * 不放耗时 / tokens（贴出去的人不需要，且那些数字离开这个界面就没上下文了）。
 */
export function buildMarkdownFile(
  body: string,
  meta: { agentId?: string; at?: string; finish?: string },
): string {
  const lines = ["---"];
  if (meta.agentId) lines.push(`agent: ${meta.agentId}`);
  if (meta.at) lines.push(`created: ${meta.at}`);
  if (meta.finish) lines.push(`finish: ${meta.finish}`);
  lines.push("---", "", body, "");
  return lines.join("\n");
}
