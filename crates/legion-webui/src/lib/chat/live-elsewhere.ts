/**
 * ⭐ **「它在跑，但这一轮的内容不在我手上」** —— 那条状态胶囊的判据。
 *
 * ## 这个文件解决什么（2026-12-04，煊真机报）
 *
 * 被传呼中心唤醒的 agent 会在后台起一轮。用户切过去看，**聊天区是空的、
 * 一条新消息都没有** —— 而它其实正在跑。
 *
 * 根因不在这一层（在 `chatStore.route` 的 `if (!byAgent[owner]) return;`：
 * 从没打开过的会话，它的事件整批丢掉，包括 `turnStart`）。而落库在
 * **一轮结束后**才发生（`chat_log_hook` 的 `Stage::TurnEnd`）⇒ 用户切过来
 * 那一刻，内存里没有骨架、库里也没有这一轮。**两头都空。**
 *
 * ⇒ 唯一还能说出真相的地方是 `liveAgents`（`$lib/avatar/live-agents`）：
 * 它自己是那条不受 `byAgent` 早退影响的订阅，所以它知道「这个 agent 在忙」。
 *
 * ## 判据只有一格
 *
 * | `liveBusy` | `hasLiveStream` | 结果 | 为什么 |
 * |---|---|---|---|
 * | false | * | **false** | 没在跑，没得说 |
 * | true | true | **false** | 内存里有正在吐的那一轮 ⇒ 用户看得见正文，别再叠一条「正在运行」 |
 * | true | false | **true** | ⭐ 就是这一格：在跑，但内容拿不到 |
 *
 * ⚠️ **不要把它写成「`liveBusy` 就显示」**：那样每次用户自己发消息都会多出
 * 一条与正在生成的气泡重复的状态胶囊（`turnStart` 一到 `hasLiveStream` 就是
 * true，中间只差几毫秒 —— 但那几毫秒正好是用户盯着屏幕看的时候）。
 *
 * ## ⚠️ 它**不**表示「这一轮没在跑」
 *
 * `false` 有两种截然不同的原因：**真没在跑** 和 **在跑但看得见正文**。
 * 界面上这两种给的是同一个结果（不加胶囊），但日志/排查时别把它们混成一句。
 * 需要分清的地方读 `liveBusy` 本身，别读这个函数。
 */
export function showsLiveElsewhere(input: {
  liveBusy: boolean;
  hasLiveStream: boolean;
}): boolean {
  return input.liveBusy && !input.hasLiveStream;
}
