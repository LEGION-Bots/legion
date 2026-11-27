/**
 * 「待看」队列 —— **agent 展示的文档，用户当时没看见的那些**（issue #1116）。
 *
 * # 它解决的那件事
 *
 * `doc:show` 到达界面时，如果那份文档不属于**用户此刻正在看的会话**，
 * 以前是直接丢掉（`wire.ts` 的 `ignored-other-agent`）。后果：
 *
 * ```text
 * agent 说「已打开在右栏」 → 用户回来一看，什么都没有 → 谁也不知道丢在哪
 * ```
 *
 * 现在改成**入队**：不抢焦点、不切 tab，等用户自己回来看。
 *
 * # ⚠️ 为什么队列**不按 agent 分家**
 *
 * tab 是 per-agent 的（切会话看到各自那套），但队列**必须跨会话可见** ——
 * 否则「t1 展了 3 份、用户这三小时一直在 t2」就等于没展。
 * 用户要能在一个地方看到「有 N 份待看，分别是谁展的」。
 *
 * ⇒ 扁平列表，每条自带 `agentId`。展示时按 agent 分组是**界面的事**。
 *
 * # ⚠️ 为什么队列不并进 `tabs`
 *
 * tab 是「泊位」（有位置、能关、能被激活），待看是「还没被用户接住的交付」。
 * 塞进 `tabs` 会让用户切过去时看到一堆陌生的 tab —— 那本身就是打扰
 * （判据 5：不打扰，用户回来自己决定先看哪份）。
 *
 * 而且 `Tab` 的形状被 6 个测试盯着，加第三个语义进去会污染它。
 *
 * # 纯函数，不碰时钟
 *
 * `at` 由调用方给（`Date.now()`）。理由同 `model.ts`：纯函数模块不该藏可变状态，
 * 也不该在测试里跟真实时间赛跑。
 */

/** 一条待看。 */
export type PendingDoc = {
  /** 谁展的（用户切到那个会话时用得上） */
  agentId: string;
  /** 原件路径（绝对路径） */
  path: string;
  /**
   * 可写件（PDF 的副本）；`null` = 这份不该被改。
   *
   * ⚠️ 跟 `DocShowEvent.editing` 同一条纪律：**不许退化成 `path`**
   * （那就是 #943，标注写进用户原件）。
   */
  editing: string | null;
  /** 入队时刻（毫秒）。只用来排序 / 显示「多久以前」。 */
  at: number;
};

/**
 * 入队。**同一份（`agentId` + `path` 都相等）只留一条**，后来的顶掉前面的。
 *
 * ⚠️ 为什么去重：agent 一趟话里经常「写完又改、又 show」同一个路径。
 * 每次留一条 ⇒ 用户回来看到 3 条一模一样的待看，还得自己猜哪份最新。
 * 顶掉 = 「这条还在待看里，而且是最新的」—— 这也是真相。
 *
 * ⚠️ 去重的判据是 `agentId` + `path`，**不是只要 path**：
 * t1 和 t2 各自展示 `/tmp/report.html` 是两件不同的事（谁展的决定了切到哪去看）。
 */
export function enqueue(list: readonly PendingDoc[], doc: PendingDoc): PendingDoc[] {
  const rest = list.filter((d) => !(d.agentId === doc.agentId && d.path === doc.path));
  return [...rest, doc];
}

/**
 * 出队（用户看到了 / 已经当场打开了）。
 *
 * 找不到也**不报错** —— 出队是幂等的：调用方（`openDoc` 之后）不需要知道
 * 队列里原来有没有它。
 */
export function drop(
  list: readonly PendingDoc[],
  agentId: string,
  path: string,
): PendingDoc[] {
  return list.filter((d) => !(d.agentId === agentId && d.path === path));
}

/** 待看几条。`agentId` 省略 = **全部**（界面显示「有 N 份待看」用的是这个）。 */
export function countOf(list: readonly PendingDoc[], agentId?: string): number {
  if (agentId === undefined) return list.length;
  return list.filter((d) => d.agentId === agentId).length;
}

/**
 * 「多久以前」—— **结构化**，文案留给界面。
 *
 * ⚠️ 这里不回字符串：本模块是纯逻辑，不碰 i18n（同一个值在中/英下是两句话，
 *    而且「3 分钟」这种复数在英文里还得分单复数 —— 那是界面的活）。
 */
export type Ago =
  | { unit: "now" }
  | { unit: "min"; n: number }
  | { unit: "hour"; n: number }
  | { unit: "day"; n: number };

/**
 * `at` 到 `now` 之间多久。
 *
 * ⚠️ **负数当「刚刚」**：`at > now` 只可能来自两处 —— 时钟回拨，或者
 *    跨进程的时间基准不一样。那时显示「-3 分钟前」比显示「刚刚」更糟。
 */
export function agoOf(at: number, now: number): Ago {
  const ms = Math.max(0, now - at);
  const min = Math.floor(ms / 60_000);
  if (min < 1) return { unit: "now" };
  if (min < 60) return { unit: "min", n: min };
  const hour = Math.floor(min / 60);
  if (hour < 24) return { unit: "hour", n: hour };
  return { unit: "day", n: Math.floor(hour / 24) };
}

/**
 * 按 agent 分组，组内按入队时刻**新的在前**。
 *
 * ⚠️ 组之间也按「最新那条」倒序 —— 用户回来先想知道「谁刚给我东西了」。
 */
export function groupByAgent(
  list: readonly PendingDoc[],
): Array<{ agentId: string; docs: PendingDoc[] }> {
  const byAgent = new Map<string, PendingDoc[]>();
  for (const d of list) {
    const arr = byAgent.get(d.agentId);
    if (arr) arr.push(d);
    else byAgent.set(d.agentId, [d]);
  }
  const groups = [...byAgent.entries()].map(([agentId, docs]) => ({
    agentId,
    docs: [...docs].sort((a, b) => b.at - a.at),
  }));
  groups.sort((a, b) => (b.docs[0]?.at ?? 0) - (a.docs[0]?.at ?? 0));
  return groups;
}
