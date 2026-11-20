/**
 * 「流式刚结束」这个**边沿**——判据住这里，组件只管调用。
 *
 * 对应 #717。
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
 * 判据本身只有三行，但它是 #717 的全部根因，而且**极易回归**
 * （写成 `let wasStreaming = false` 看起来更简单）。所以钉一条测试。
 *
 * ## 病的形状（2026-11-19 煊真机报）
 *
 * ```text
 * A 正在流式 → 用户切到 B（B 不流）
 *   ⇒ 拿 A 留下的「在流」去比 B 的「没流」⇒ 造出一个不存在的边沿
 *   ⇒ 触发「turn 结束把本轮提问钉到顶部」
 *   ⇒ B 的视口被拽到中间，而且 B 没有新内容 ⇒ 就停在那儿
 * ```
 *
 * ## ⚠️ 为什么用 `Map` 而不是 `Record` / 一个布尔
 *
 * 一个布尔 = 跨会话共享 = 这个 bug。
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
 * 记一笔当前会话的流式状态，回答「这次是不是**刚结束**」。
 *
 * @param baseline 按会话的基线（跨次调用共享，**只在本函数里写**）
 * @param sessionKey 会话身份 —— 用 `ChatView` 的 `resetKey`（= agent id）
 * @param nowStreaming 这一帧量到的流式状态
 * @returns 这次调用是否跨过了 `true → false` 这条边沿
 *
 * ⚠️ **副作用是故意的**：调用即记基线。所以调用点必须每帧都调，
 * 不能「先判断要不要调」—— 那样基线就不更新了。
 *
 * ## 切回一个「在别处跑完了」的会话，仍然会触发
 *
 * 那是**想要的**：用户没看过那段内容，钉到本轮提问处比停在最后一行更有用
 * （这正是「钉到顶部」这个功能存在的原因）。
 * ⇒ 所以这里**不加**「切会话后的第一次渲染不做」那道闸门。
 */
export function noteStreaming(
  baseline: StreamBaseline,
  sessionKey: string,
  nowStreaming: boolean,
): boolean {
  // 第一次见到的会话：`false` 是自然基线 —— 不能拿别的会话的状态当它的历史
  const was = baseline.get(sessionKey) ?? false;
  baseline.set(sessionKey, nowStreaming);
  return was && !nowStreaming;
}
