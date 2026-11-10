/**
 * **每个 agent 各一份输入框草稿**（内存级，不落盘）—— #348。
 *
 * ## 要解决的问题
 *
 * 在 A 的输入框打了字（没发送），切到 B，那段字**跟着过去了**。
 * 根因不是 `MarkdownInput` 的 bug：它的 `initialValue` 按设计**只在创建时读一次**
 * （`untrack`），约定是「父组件在换目标时重建或清空」。而 `ChatPane` 里它是
 * **常驻实例**，切 agent 只换 prop ⇒ 没人清 ⇒ 残留。
 *
 * ## 为什么是「各存一份」而不是「切走就清空」（煊 2026-11-10 拍板 B）
 *
 * > 「必然 B 用户体验至上。」
 *
 * 「切走就清空」只要一行 `{#key}`，但**打了一半切去看一眼别人，回来字没了**
 * —— 这是常见抱怨。所以两个 agent 各存一份，切回来还在（Slack / Discord 那样）。
 *
 * ## ⚠️ 不落盘
 *
 * 重启就没了。跨重启要进 profile / 偏好存储，是另一档成本（要 IPC + 原子写 +
 * 迁移）。本 issue 不做 —— **别顺手加**，那会让「切 agent 的体验修复」
 * 变成一个存储设计问题。
 *
 * ## ⚠️ 为什么不做成响应式（不是 `.svelte.ts`）
 *
 * 草稿只在**切换那一刻**读写一次，没有任何 UI 需要跟着它变。
 * 做成响应式反而会引入「打字过程中被 effect 冲掉」的风险 ——
 * 那正是 `MarkdownInput` 用 `untrack` 要防的事。
 * ⇒ 普通 `Map`，**同步读写，不进响应式图**。
 */

/** 一份草稿的读写器。 */
export type DraftStore = {
  /**
   * 记下某 agent 的草稿。
   *
   * ⚠️ **空串要删键而不是记空串** —— 否则 Map 会随着用户来回切无限长出
   * 一堆空条目（每个 agent 一条），是慢性内存泄漏。
   */
  save(agentId: string, text: string): void;
  /**
   * 取出某 agent 的草稿（**取出即删**）。
   *
   * 为什么取出就删：草稿一旦回到输入框里，它的真相就在 DOM 里了，
   * 这里再留一份就是**两个事实源**（用户接着改，Map 里还是旧的）。
   * 下次切走时 `save` 会重新写入。
   */
  take(agentId: string): string;
  /** 丢掉某 agent 的草稿（发送之后必须调，否则切回来会「复活」已发的内容）。 */
  drop(agentId: string): void;
  /** 当前记了几条（测试用） */
  size(): number;
};

/**
 * 造一个草稿存储。
 *
 * ⚠️ 用工厂而不是模块级单例 —— 单测之间不能共享状态（否则一条用例的
 * 残留会影响下一条，那种 flaky 最难查）。
 */
export function createDraftStore(): DraftStore {
  const byAgent = new Map<string, string>();

  return {
    save(agentId, text) {
      // 空白不算草稿 —— 见上面「空串要删键」
      if (agentId === "" || text.trim() === "") {
        byAgent.delete(agentId);
        return;
      }
      byAgent.set(agentId, text);
    },

    take(agentId) {
      const text = byAgent.get(agentId) ?? "";
      byAgent.delete(agentId); // 取出即删，避免两个事实源
      return text;
    },

    drop(agentId) {
      byAgent.delete(agentId);
    },

    size() {
      return byAgent.size;
    },
  };
}

/**
 * **切换 agent 时要做的两件事** —— 纯函数，好单测。
 *
 * ## ⚠️ 为什么要单独抽出来
 *
 * 这段逻辑有三个容易错的地方，全在组件里 `$effect` 里写就测不到：
 *
 * 1. **首次挂载不能 save** —— 那时没有「上一个 agent」，
 *    强行 save 会往 Map 里写一条空草稿（或者更糟：把新 agent 的
 *    初始内容记到不存在的人头上）。
 * 2. **`from === to` 必须早退** —— `$effect` 会因为无关依赖重跑，
 *    不做这个判断就会「每次重跑都 save 一遍 + take 一遍」，
 *    而 take 是取出即删 ⇒ 草稿被搬进输入框后再存回去，来回收缩。
 * 3. **顺序不能反：先 save 旧的，再 take 新的** ——
 *    反过来会先把新 agent 的草稿灌进输入框，然后 `save(from)` 读到的
 *    **已经是新内容**了，旧草稿永久丢失。
 *
 * @param drafts 草稿存储
 * @param from 切走的 agent id；`undefined` = 首次挂载
 * @param to 切到的 agent id
 * @param currentText 输入框**当前**的内容（切换发生前读的）
 * @returns 要填进输入框的文本（`""` = 留空）
 */
export function switchDraft(
  drafts: DraftStore,
  from: string | undefined,
  to: string,
  currentText: string,
): string {
  // ① 首次挂载：不 save（没有「上一个」），但要 take ——
  //    否则「重启后第一次进某个 agent」会丢掉它上次的草稿…… 不，重启内存就空了，
  //    所以这里 take 也拿不到东西。留着 take 是为了「首屏就切过去」那种路径。
  if (from === undefined) {
    return drafts.take(to);
  }

  // ② 没变：什么都不做（`$effect` 会因为无关依赖重跑）
  if (from === to) {
    return currentText;
  }

  // ③ 先存旧的（此刻 currentText 还是旧的），再取新的 —— 顺序不能反
  drafts.save(from, currentText);
  return drafts.take(to);
}
