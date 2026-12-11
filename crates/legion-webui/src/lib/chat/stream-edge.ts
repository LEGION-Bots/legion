/**
 * 「流式刚结束」这个**边沿**——判据住这里，组件只管调用。
 *
 * 对应 #717，以及 2026-12-11 那次真机复发的补丁。
 *
 * ## 为什么要有这个文件
 *
 * `AGENTS.md` §2.4：一段逻辑只能在浏览器里点着看、写不出单测 ⇒ 它该被挪出组件。
 *
 * 这次要钉的不是「怎么滚」，是**一条判据**：
 *
 * > **边沿必须是「同一会话内」的边沿。**
 * > 跨会话比较状态变化，量到的是「换了个人」，不是「这一轮跑完了」。
 *
 * 判据本身只有几行，但它是 #717 的全部根因，而且**极易回归**
 * （写成 `let wasStreaming = false` 看起来更简单）。所以钉一条测试。
 *
 * ## 病的形状 A（2026-11-19 煊真机报，#717 本体）
 *
 * ```text
 * A 正在流式 → 用户切到 B（B 不流）
 *   ⇒ 拿 A 留下的「在流」去比 B 的「没流」⇒ 造出一个不存在的边沿
 *   ⇒ 触发「turn 结束把本轮提问钉到顶部」
 *   ⇒ B 的视口被拽到中间，而且 B 没有新内容 ⇒ 就停在那儿
 * ```
 *
 * 修法：基线按会话分开存（`Map`）——「同一个 agent 才比」写进数据结构本身。
 *
 * ## ⭐⭐ 病的形状 B（2026-12-11 煊真机又报 —— 光分会话还不够）
 *
 * ```text
 * 用户点侧栏切到 yan（paxc 正在流式）
 *   帧 1：sessionKey="yan"，messages 还是 paxc 的 16 条、里面有一条 streaming
 *          ⇒ 把 paxc 的 true 记成 **yan 的历史**
 *   帧 2：yan 的真数据到了，没在流
 *          ⇒ 基线是帧 1 写进去的 true ⇒ 造出假边沿 ⇒ 视口被顶走
 * ```
 *
 * 根因不是「没分会话」，是**这一帧的观测和这一帧的会话不是一回事**：
 *
 * | 状态 | 谁写 | 决定 |
 * |---|---|---|
 * | `wb.view.agent.id` | `selectAgent()` / 自动选中 | 传给 `ChatView` 的 `resetKey` |
 * | `chat.agentId` | 只有 `loadMessages()`（异步，晚一帧） | `chat.messages` 是谁的 |
 *
 * `loadMessages()` 是 `async`，`App.svelte` 靠一个 `$effect` 跟随器在**后面一帧**
 * 才把 `chat.agentId` 拨过去。中间那一帧：`resetKey` 已经换了、`messages` 还没换。
 * 而 `noteStreaming` 的 `sessionKey` 来自前者、`streaming` 来自后者 ——
 * **两个不同的源喂进同一个判据**，它只能忠实地把别人的状态记进这个会话的档。
 *
 * ⇒ 所以判据要加半句：**边沿必须是同一会话内的边沿，而且这一帧的观测必须属于这个会话。**
 *   缺后半句时，`Map` 只是把「错的数」记到了「对的键」上，一样是假边沿。
 *
 * ⚠️ 这道闸门是**整帧跳过**（连基线都不写），不是「写一个别的值」：
 * 帧 1 若写了 `false`，帧 2 的真数据就没法跟「合法的历史」区分；
 * 不写 ⇒ 帧 2 是这个会话第一次被观测，天然无边沿（见 `noteStreaming` 的 `?? false`）。
 *
 * ## ⚠️ 为什么用 `Map` 而不是 `Record` / 一个布尔
 *
 * 一个布尔 = 跨会话共享 = 病的形状 A。
 * `Record<string, boolean>` 也行，`Map` 好在键没有原型链上的坑
 * （agent id 万一是 `constructor` / `__proto__` 就热闹了），且删除/存在性判断无歧义。
 *
 * ⚠️ **必须是非响应式的**（普通 `let`）：放在 `$effect` 里读写的话，
 * 写它会让那个 effect 自己重跑 —— 自锁环。这一点跟它替代掉的那个
 * `wasStreaming` 普通变量同理。
 */

/** 每个会话「上一次看到的流式状态」。不是 `$state`，别交给 Svelte 代理。 */
export type StreamBaseline = Map<string, boolean>;

/**
 * 记一笔某个会话的流式状态，回答「这次是不是**刚结束**」。
 *
 * @param baseline 按会话的基线（跨次调用共享，**只在本函数里写**）
 * @param sessionKey 要记**哪个会话**的基线 —— 用 `ChatView` 的 `resetKey`（= agent id）
 * @param observedKey 这次观测（`nowStreaming` 是从它算出来的那份 `messages` 里读的）
 *   **属于谁** —— 用 `chat.agentId`。跟 `sessionKey` 不一致 = 错配帧，整帧丢弃。
 * @param nowStreaming 这一帧量到的流式状态
 * @returns 这次调用是否跨过了 `true → false` 这条边沿；错配帧永远 `false`
 *
 * ⚠️ **副作用是故意的**：调用即记基线。所以调用点必须每帧都调，
 * 不能「先判断要不要调」—— 那样基线就不更新了。
 * （错配帧是唯一例外：它不写，因为写什么都是错的。）
 *
 * ## 切回一个「在别处跑完了」的会话，仍然会触发
 *
 * 那是**想要的**：用户没看过那段内容，钉到本轮提问处比停在最后一行更有用
 * （这正是「钉到顶部」这个功能存在的原因）。
 * ⇒ 所以这里**不加**「切会话后的第一次渲染不做」那道闸门 ——
 *   它会把「切回一个真跑完了的会话」也一起掐掉。
 *   该拦的是**假装成这个会话的别人的数据**，不是「切会话」这个动作本身。
 */
export function noteStreaming(
  baseline: StreamBaseline,
  sessionKey: string,
  observedKey: string,
  nowStreaming: boolean,
): boolean {
  /*
   * ⚠️⚠️ 错配帧：观测属于别人，这一帧什么都不能写。
   *
   * 判据是 `!==` 而不是「非空才比」：`sessionKey` 缺省是 `""`（`resetKey` 的默认值），
   * 拿空串当「不检查」的哨兵会让「还没有会话」这一态静默绕过闸门。
   * 两个键都是字符串，等值比较本来就是唯一正确的语义。
   */
  if (observedKey !== sessionKey) return false;

  // 第一次见到的会话：`false` 是自然基线 —— 不能拿别的会话的状态当它的历史
  const was = baseline.get(sessionKey) ?? false;
  baseline.set(sessionKey, nowStreaming);
  return was && !nowStreaming;
}
