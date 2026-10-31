/**
 * **虚拟列表的窗口（按条数算，不按像素算）** —— 纯函数，可 vitest。
 *
 * ## 为什么按条数，不按像素
 *
 * 第一版按像素算（`scrollTop ± overscan` → 二分查找 → 依赖精确 `offsets`
 * → 依赖精确 `heights`）。**误差会沿整条链累积**：
 *
 * ```
 * 估算高度偏低 → offsets 偏小 → spacer 虚矮 → 底部撑出一大块空白
 *                                        → 「加载更老」补偿量算不出来
 * ```
 *
 * 而按条数：
 *
 * ```
 * 估一屏能放 10 条  →  窗口 = 上 10 + 视口 10 + 下 10 = 30 条
 * ```
 *
 * **只需要知道「大概在第几条」**。就算估算差 30%，可见区域仍然被 3 倍
 * 大小的窗口完全覆盖 —— 多渲染或漏渲染一两条，**肉眼看不出来**。
 *
 * ⭐ 判据（煊 2026-10-28）：**虚拟列表的作用只有一个 —— 避免性能问题。**
 * 不是为了「精确」。30 条真实消息窗口完全够缓冲。
 *
 * ## 三层都「真的填满」
 *
 * ```
 * ┌─ 上面缓冲（已渲染，滚出去了）─┐   ← 仍然存在
 * ├─────── 视口（用户看到的）─────┤
 * └─ 下面缓冲（预先渲染好）───────┘   ← 不是留空！
 * ```
 *
 * **只有超出这三层，内容才真正销毁。**
 * ⚠️ 下面那层尤其重要：它必须**预先填满**，不能靠一个估算高度的 spacer 撑着。
 */

/** 窗口范围（左闭右开） */
export interface WindowState {
  start: number;
  end: number;
}

/** 窗口参数 */
export interface WindowOpts {
  /** 估算「一屏能放几条」 */
  rowsPerScreen: number;
  /** 视口上下各缓冲几条 */
  bufferRows: number;
}

/** 窗口总大小 = 视口 + 上下缓冲 */
export function windowSize(opts: WindowOpts): number {
  return opts.rowsPerScreen + 2 * opts.bufferRows;
}

/**
 * 初始窗口 —— **贴着末尾**（聊天默认停在最新）。
 *
 * @param total 消息总数
 */
export function initialWindow(total: number, opts: WindowOpts): WindowState {
  const size = windowSize(opts);
  const end = total;
  const start = Math.max(0, end - size);
  return { start, end };
}

/**
 * 窗口**是否还盖得住视口**。
 *
 * 这是整个机制的核心判断 —— 它**不需要**知道每条多高：
 *
 * ```text
 * 窗口在文档里的真实位置 = [topSpacerH, topSpacerH + windowRealH]
 * 视口在文档里的位置     = [scrollTop, scrollTop + viewH]
 *
 * 视口顶 < 窗口顶   ⇒ 用户滚到窗口上方了 ⇒ 要往上扩
 * 视口底 > 窗口底   ⇒ 用户滚到窗口下方了 ⇒ 要往下扩
 * 否则              ⇒ 什么都不用做（这占绝大多数时候）
 * ```
 *
 * ⚠️ **不要**改成「每次滚动都重算窗口」—— 那样窗口会随估算误差持续漂移，
 * 反而更抖。只在**真的盖不住**时才动。
 *
 * @returns -1 = 要往上扩，0 = 不用动，+1 = 要往下扩
 */
export function overflowDirection(
  scrollTop: number,
  viewH: number,
  topSpacerH: number,
  windowRealH: number,
): -1 | 0 | 1 {
  // 留一点余量：视口边缘正好贴着窗口边缘时不算越界
  const EPS = 1;
  if (scrollTop < topSpacerH - EPS) return -1;
  if (scrollTop + viewH > topSpacerH + windowRealH + EPS) return 1;
  return 0;
}

/**
 * 窗口不够用时，往哪个方向扩、扩多少条。
 *
 * @param dir       方向（`overflowDirection` 的结果）
 * @param avgRowH   平均每条多高（**只用来估「差了几条」**，不准也没关系）
 * @param scrollTop 当前位置
 * @param viewH     视口高
 * @param topSpacerH 窗口上方 spacer 的高度
 * @param windowRealH 窗口实际渲染高度
 * @param total     总条数
 */
export function shiftWindow(
  current: WindowState,
  dir: -1 | 0 | 1,
  avgRowH: number,
  scrollTop: number,
  viewH: number,
  topSpacerH: number,
  windowRealH: number,
  total: number,
  opts: WindowOpts,
): WindowState {
  if (dir === 0) return current;

  const size = windowSize(opts);
  const avg = Math.max(1, avgRowH);

  if (dir === -1) {
    // 滚到窗口上方：差了多少像素 → 估个条数
    const deficit = topSpacerH - scrollTop;
    const rows = Math.max(1, Math.ceil(deficit / avg));
    const start = Math.max(0, current.start - rows);
    // ⚠️ 保持窗口大小（往上扩出去的，从下面砍掉）
    const end = Math.max(start + 1, Math.min(total, start + size));
    return { start, end };
  }

  // 滚到窗口下方
  const deficit = scrollTop + viewH - (topSpacerH + windowRealH);
  const rows = Math.max(1, Math.ceil(deficit / avg));
  const end = Math.min(total, current.end + rows);
  const start = Math.min(current.start + rows, Math.max(0, end - size));
  return { start, end };
}

/**
 * 上下 spacer 的高度 —— **只用估算，不追求精确**。
 *
 * ⚠️ 这里刻意**不**读任何「已测量的真实高度」：
 * spacer 的职责只是「让滚动条长度大致对」，它的误差不影响窗口是否盖住视口
 * （那是 `overflowDirection` 用真实 DOM 位置判断的）。
 *
 * 一旦让 spacer 混入精确测量值，就会出现「测量修正 → 总高变 → 位置漂」的循环。
 */
export function spacerHeightsByCount(
  state: WindowState,
  total: number,
  avgRowH: number,
): { top: number; bottom: number } {
  const avg = Math.max(1, avgRowH);
  const top = state.start * avg;
  const bottom = Math.max(0, (total - state.end) * avg);
  return { top, bottom };
}

/**
 * 上下 spacer 的高度 —— **按每条消息的实测高度求和**（issue #160）。
 *
 * 跟 `spacerHeightsByCount`（单一均值）的区别，以及为什么单一均值治不了：
 * 见 `rowHeight.ts` 文件头（真实高度跨度近 90 倍，实测 `scrollHeight`
 * 在滚动中漂了 1435px ⇒ 滚动条跳 ⇒ 用户看到「闪」）。
 *
 * ## ⚠️ 为什么这个版本不会引发「测量 → 总高变 → 位置漂」的环
 *
 * `heightOf` 返回的是「**这条消息自己**多高」，**跟窗口当前在哪无关** ——
 * 窗口怎么挪，同一条消息的高度都是同一个数 ⇒ 求和结果只跟 `state` 有关，
 * 不会因为「上次算了多少」而反向影响这次。
 *
 * （`spacerHeightsByCount` 那条警告针对的是「拿当前窗口的实测均值当常量」，
 * 那才会漂。按条缓存是另一回事。）
 *
 * @param heightOf 取某条消息的高度；没量过的话由调用方给 fallback
 */
export function spacerHeightsByIds(
  state: WindowState,
  ids: readonly string[],
  heightOf: (id: string) => number,
): { top: number; bottom: number } {
  const safeEnd = Math.min(state.end, ids.length);
  const safeStart = Math.min(Math.max(0, state.start), safeEnd);

  // ⚠️ `Math.max(0, NaN)` 是 **NaN**，不是 0 —— 直接用会把整个 spacer 变成 NaN，
  //    高度是 NaN 的元素布局直接崩（而且不报错，只是「什么都没了」）。
  //    一次测量异常就能把整页搞坏，所以这里逐个兜。
  const h = (id: string): number => {
    const v = heightOf(id);
    return Number.isFinite(v) && v > 0 ? v : 0;
  };

  let top = 0;
  for (let i = 0; i < safeStart; i++) top += h(ids[i]);

  let bottom = 0;
  for (let i = Math.max(0, safeEnd); i < ids.length; i++) bottom += h(ids[i]);
  return { top, bottom };
}

/**
 * 估算「一屏能放几条」。
 *
 * @param viewH     视口高度
 * @param avgRowH   平均每条高度（估算即可）
 * @param minRows   至少按几条算（防止视口很矮时窗口过小）
 */
export function estimateRowsPerScreen(
  viewH: number,
  avgRowH: number,
  minRows = 3,
): number {
  const avg = Math.max(1, avgRowH);
  return Math.max(minRows, Math.ceil(viewH / avg));
}

/**
 * **加载更老之后，`scrollTop` 该补多少。**
 *
 * 按条数窗口里这件事反而简单了：新插入的部分全部在上方 spacer 里
 * （它们还没被渲染），所以补偿量 = **新插入条数 × 平均条高 ≈ 上方 spacer 的增量**。
 *
 * ⚠️ 更稳的做法是**渲染后用锚点实测校正**（见组件里）。
 * 这里只给粗补值。
 */
export function prependShift(insertedRows: number, avgRowH: number): number {
  return Math.max(0, insertedRows) * Math.max(1, avgRowH);
}
