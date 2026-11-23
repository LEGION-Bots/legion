/**
 * 聊天区「没有可聊的人」时该显示什么 —— **判据本体（纯函数）**。
 *
 * ## 为什么要有这个（煊 2026-11-23）
 *
 * > 无 agent 的时候 聊天区不用显示输入框 应该改用一个 empty 引导页
 * > 比如一个「新建你第一个伙伴」按钮 让用户点击直接打开伙伴 settings
 *
 * 原来那段 `{:else}` 只渲染一行灰字（`chat.noSelection`）——
 * **它把三种完全不同的处境说成了同一句话**：
 *
 * | 真实处境 | 原来的文案 | 用户该做什么 |
 * |---|---|---|
 * | profiles 还没扫完 | 「未选择伙伴」 | 等一下 |
 * | 扫失败了 | 「未选择伙伴」 | 看错误 / 重试 —— 而错误根本没显示 |
 * | 扫完了，一个伙伴都没有 | 「未选择伙伴」 | **去建一个**（唯一出路） |
 * | 有伙伴，但没有一个是「当前」 | 「未选择伙伴」 | 点一个 |
 *
 * ⇒ 前两行是**「不知道」**，第三行是**「确定是空的」**。
 *   把「不知道」塌缩成「空的」，正是这个仓反复踩的那个坑
 *   （`wait_cdp_ready` 把 `None` 读成「还活着」是同一家族）。
 *
 * ## 为什么光改文案不够
 *
 * 四种处境里只有一种（`create`）需要**动作**。文案再准确，
 * 一个字的差别都要求用户自己去别处找那个 `＋` —— 而他刚装完，
 * 不知道「伙伴」这个概念在哪儿配。
 * ⇒ 这一档必须给**按钮**，而且按钮要落在**唯一的那一处创建入口**
 *   （`App.svelte` 的 `openPartnerSettings`，跟侧栏 `＋` 同一个函数）。
 *
 * ## 为什么是纯函数
 *
 * 组件里不判真假：`guideVariant()` 吃三个 store 字段吐一个字符串，
 * 真值表在 `no-agent-guide.test.ts` 里穷举。
 * 这样「有没有第四种状态」是一道**能跑的问题**，不是靠读模板。
 */

/**
 * 聊天区那四种状态。
 *
 * - `loading` —— profiles 还没扫完，**不许说「没有」**
 * - `error`   —— 扫失败了，**必须把原因说出来**（原来它被咽掉了）
 * - `pick`    —— 有伙伴，但当前一个都没选中
 * - `create`  —— 扫完了，确实一个都没有 ⇒ 引导建第一个
 */
export type GuideVariant = "loading" | "error" | "pick" | "create";

/** 判据的输入 —— 三个字段全部来自 `wb`（workbench store），组件不自己推。 */
export interface GuideInput {
  /** `wb.agentsLoaded` —— 扫 profiles 这一趟**结束了吗** */
  agentsLoaded: boolean;
  /** `wb.agentsError` —— 扫失败的原因；成功或未跑完都是 `null` */
  agentsError: string | null;
  /** `wb.agents.length` —— 扫到了几个 */
  agentCount: number;
}

/**
 * ⚠️ **顺序有意义**，四条分支不能重排：
 *
 * 1. `error` 最先 —— 失败时 `agentsLoaded` 也是 `true`（store 里两条一起写），
 *    先判 loaded 会把「失败了」显示成「空的」。
 * 2. 再判 `!loaded` —— 扫的过程中 `agentCount` 就是 0，
 *    先判数量会把「还没扫完」显示成「你一个伙伴都没有」。
 * 3. 最后才分「有几个」。
 */
export function guideVariant({ agentsLoaded, agentsError, agentCount }: GuideInput): GuideVariant {
  if (agentsError) return "error";
  if (!agentsLoaded) return "loading";
  if (agentCount > 0) return "pick";
  return "create";
}
