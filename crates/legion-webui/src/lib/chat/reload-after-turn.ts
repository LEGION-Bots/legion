/**
 * ⭐ **一条 `domain:changed(chat, agent)` 到手时，要不要重读当前会话？**
 *
 * ## 为什么这是个纯函数
 *
 * 这三个条件里有两个是「宁可不动」的闸，写错任何一个的代价都是**用户能看见的**：
 *
 * | 漏掉哪道闸 | 代价 |
 * |---|---|
 * | 事件没带 agent 也照读 | 编一个目标 = 猜；猜错就重读别人那份 |
 * | 不比对当前会话 | **别的伙伴跑完一轮**，把你看的那份重置回首屏 30 轮（`loadFresh` 丢掉「加载更老」拉进来的历史） |
 * | 不管有没有正在流的那一轮 | 重读会把正在吐的半截抹掉（库里没有半截 —— #156 的老坑） |
 *
 * 把它留在 `App.svelte` 的组件闭包里，这三条就只能靠人眼 review；
 * 抽成纯函数之后真值表能穷举（见 `.test.ts`）。
 *
 * ## ⚠️ 它不知道也不该知道「这一轮是哪一轮」
 *
 * 事件只说「某个 agent 的聊天记录多了一轮」，不带 turnId ——
 * 所以判据只能是「归属对不对」+「我这边能不能安全重读」，
 * **不能**写成「这轮我是不是见过」。后者要靠前端自己攒一份事实，
 * 而那份事实正是这个 bug 里缺失的东西（`chatStore.route` 把它丢了）。
 */

/** 一条 `chat` 变更事件的归属与当前界面状态的对照。 */
export type ReloadDecisionInput = {
  /** 事件里带的 agent（`undefined` = 没说清是谁） */
  eventAgent: string | undefined;
  /** 用户此刻在看的会话（`chat.agentId`，空串 = 没选） */
  viewing: string;
  /** 这个会话内存里有没有正在吐的一轮（`chat.hasLiveStream(viewing)`） */
  hasLiveStream: boolean;
};

/**
 * 要不要重读。
 *
 * ⚠️ 三格都是**必须不读**，只有「归属对上了、且没有半截」才读。
 */
export function shouldReloadAfterTurnEnd(input: ReloadDecisionInput): boolean {
  // ① 没说清是谁 ⇒ 不动（编一个目标就是猜）
  if (!input.eventAgent) return false;
  // ② 没在看任何会话 ⇒ 没有「当前那份」可读
  if (!input.viewing) return false;
  // ③ 别的伙伴跑完了 ⇒ 重读会把用户正在看的这份重置，纯亏
  if (input.eventAgent !== input.viewing) return false;
  // ④ 正在吐的那一轮库里没有半截 ⇒ 重读会抹掉它
  if (input.hasLiveStream) return false;
  return true;
}
