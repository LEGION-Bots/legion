/**
 * ⭐ **`chat.agentId` 该跟谁** —— `App.svelte` 那个跟随器的**全部判据**（issue #886）
 *
 * 抽成纯函数的原因：这个判据是「两个状态源会不会劈叉」的唯一守门人，
 * 它值得被穷举，而不是埋在 `$effect` 里只靠集成测试间接摸。
 *
 * # 为什么需要它
 *
 * 「当前伙伴」存在两个地方，而只有一个地方会被写：
 *
 * | 状态 | 谁写 | 决定 |
 * |---|---|---|
 * | `wb.view.agent`（← `activeAgentId`） | `loadAgents()` 的自动选中、`selectAgent()` | 侧栏高亮、右栏、上报平台 |
 * | `chat.agentId` | `loadMessages()` | **消息投递**（`chatStore` 的 `send` 没它就 return） |
 *
 * 修之前 `loadMessages()` 只有两条调用路（启动链、点侧栏），**创建 agent 两条都不走**
 * ⇒ 建完第一个 agent 后界面看起来全对、发消息静默丢弃。真事：一位新用户付完钱
 * 发不了第一句话，服务端当天 0 次对话请求。
 *
 * # 判据
 *
 * 不变量：**只要 `wb.view.agent` 有值、且跟 `chat.agentId` 不一致，就该补一次。**
 *
 * 写成「比对两个值」而不是「在创建流程里补一行」，是为了让**任何**以后新加的
 * 「改 `activeAgentId` 的路径」都自动被覆盖 —— 这个 bug 的形状是两个真相源会劈叉，
 * 补一个入口只修一个入口。
 *
 * @param viewAgentId `wb.view.agent?.id` —— 界面认为的「当前伙伴」
 * @param chatAgentId `chat.agentId` —— 聊天**实际**绑在谁身上
 * @returns 要绑定/重新拉取的 agentId；`null` = 什么都不用做
 */
export function agentToSyncChat(
  viewAgentId: string | undefined,
  chatAgentId: string,
): string | null {
  // 界面上没有当前伙伴（全新安装 = `profiles/` 为空）⇒ 没有可绑的对象。
  // ⚠️ 这里**不**回落成 ""：空串会让调用方以为「绑好了」，而实际上没有。
  if (!viewAgentId) return null;

  // 已经一致 ⇒ 幂等（切人时会被调用两次：一次 `selectAgent` 改 view，一次 effect 收尾）
  if (viewAgentId === chatAgentId) return null;

  return viewAgentId;
}
