/**
 * **每条消息的实测高度缓存** —— 让虚拟列表的 spacer 用「真值」而不是猜。
 *
 * ## 为什么要这个（issue #160，2026-11-01 实测）
 *
 * 原来的 spacer 用**一个全局常量** `AVG_ROW_H = 120` 估算「未渲染部分有多高」。
 * 但真实消息高度的分布**跨度近 90 倍**（同一份 30 轮数据实测）：
 *
 * ```text
 * P10   17 字符 →   约 44px
 * P50  497 字符 →   约 260px
 * P90 2593 字符 →  约 1268px      ← 已经是常量的 10 倍
 * P99 8009 字符 →  约 3884px
 * ```
 *
 * 而且真实均值是 **242**（`AVG_ROW_H` 的 2 倍）。后果是实测出来的：
 *
 * ```text
 * 同一份数据，只改滚动位置：
 *   scrollTop 10219（底）  topSpacer 3600  →  scrollHeight 10885
 *   scrollTop  2000        topSpacer 1920  →  scrollHeight  9665   ← 少 1220
 *   scrollTop   100（顶）  topSpacer    0  →  scrollHeight 11100   ← 多 215
 * ```
 *
 * **`scrollHeight` 在滚动过程中变化了 1435px** —— 滚动条滑块跟着突变，
 * 这就是用户看到的「跳变/闪烁」。
 *
 * ## ⚠️ 为什么不能简单「把 AVG_ROW_H 改成实测均值」
 *
 * 单一均值治不了 90 倍的分布：一条 3884px 的消息和一条 44px 的，
 * 对总量的贡献差 88 倍，任何常量都会在某些位置错得离谱。
 *
 * ## ⭐ 为什么缓存不会触发「测量修正 → 总高变 → 位置漂」的循环
 *
 * `window.ts` 的 `spacerHeightsByCount` 注释里写着这个顾虑，**那是对的** ——
 * 但循环的根源不是「精确测量」，而是「**用当前窗口的测量值**」：
 * 窗口一变 ⇒ 那个均值就变 ⇒ spacer 变 ⇒ 位置漂 ⇒ 又触发窗口变。
 *
 * 本模块记录的是「**这条消息自己真实多高**」，**与当前窗口位置无关**：
 * 一条 572 节点的消息今天量是 1880px，明天还是 1880px。
 * 所以窗口怎么挪，缓存值都不动 ⇒ **不存在环**。
 *
 * 使用约束（组件侧）：**`record()` 只写缓存，不主动重算 spacer。**
 * spacer 只在「窗口移动」时重算，那时用上最新缓存即可。
 * 若 record 里就去改 spacer，就真会形成「量 → 改 → 布局变 → 再量」。
 *
 * ## 越用越准
 *
 * 没缓存的消息用 fallback（且 fallback 会取「已缓存值的均值」，
 * 比写死的 120 更贴近这份数据）。用户滚过的地方逐渐全变成真值。
 */

/** 没有缓存、且一条都没量过时的兜底值（沿用原来的常量，不凭空改） */
export const DEFAULT_ROW_H = 120;

/**
 * 高度值的合理区间（px）。
 *
 * 超出就当作**测量失败**丢弃，宁可当没量过：
 * - `<= 0`：元素隐藏 / 未布局时 `getBoundingClientRect()` 会返回 0
 * - `> 20000`：一屏都装不下，几乎必然是布局异常期量到的
 */
const MIN_VALID_H = 1;
const MAX_VALID_H = 20000;

export class RowHeightCache {
  /** `messageId → 实测高度(px)` */
  private readonly heights = new Map<string, number>();
  /** 已缓存高度的累加和 —— 用来 O(1) 求均值 */
  private sum = 0;
  /** fallback 是否已被定格（定格后不再随缓存变，见 `freezeFallbackFromCache`） */
  private frozen = false;

  /** 当前生效的 fallback（冻结后会变成实测均值） */
  private fallback: number;

  /**
   * @param initialFallback 初始 fallback。`clear()` 时会**恢复成它**，
   *   而不是写死的 `DEFAULT_ROW_H`（调用方可能传了自己的初值）。
   */
  constructor(private readonly initialFallback: number = DEFAULT_ROW_H) {
    this.fallback = initialFallback;
  }

  /**
   * 记一条消息的实测高度。
   *
   * @returns 值是否真的变了（`false` = 没变或非法值被丢弃）。
   *          调用方可以用它决定「要不要做点别的」，但**不要**用它去重算 spacer
   *          （见文件头「为什么缓存不会触发循环」）。
   */
  record(mid: string, h: number): boolean {
    if (!mid || !Number.isFinite(h) || h < MIN_VALID_H || h > MAX_VALID_H) {
      return false;
    }
    const prev = this.heights.get(mid);
    if (prev === h) return false;
    if (prev === undefined) {
      this.sum += h;
    } else {
      this.sum += h - prev;
    }
    this.heights.set(mid, h);
    return true;
  }

  /** 取一条的缓存值（没量过返回 `undefined`） */
  get(mid: string): number | undefined {
    return this.heights.get(mid);
  }

  /**
   * 没量过一条时用什么高度。
   *
   * ⚠️⚠️ **必须是稳定值，不能是「已缓存均值」。**
   *
   * 实测（2026-11-01）：第一版取已缓存均值，结果 `scrollHeight` 的漂移
   * 从 1435px **恶化到 3868px**。原因是这个均值**随着滚动自己在变**：
   *
   * ```text
   * 刚开始：缓存空     → fallback = 120
   * 滚了一会儿：缓存满 → fallback = 242
   * ```
   *
   * 于是「未渲染那一大段」的估算总高也跟着变 ⇒ 总量跟着变 ⇒ 比原来跳得更狠。
   * **估算值一旦参与求和，它自己就必须是不动的东西。**
   */
  fallbackHeight(): number {
    return Math.max(MIN_VALID_H, this.fallback);
  }

  /**
   * ⭐ **把当前实测均值定格成 fallback**（会话加载完成后调**一次**）。
   *
   * ## 解决的是什么
   *
   * 实测（2026-11-01）：缓存空时，`topH` 用 fallback（120/条）、
   * `botH` 用实测（242/条）—— **两把尺子**，总量必然飘：
   *
   * ```text
   * 缓存空：  scrollHeight 在 10885 ~ 14753 之间漂  3868px   ← 比不改还差
   * 缓存满：  scrollHeight 在 14720 ~ 14753 之间漂    33px   ← 0.2%，基本不跳
   * ```
   *
   * 但「缓存满」要求用户先滚一遍，**第一次打开还是会跳**。
   * 所以：首屏那批消息一渲染出来（通常已有一屏的量），立刻用它们的均值
   * 把 fallback 定格 ⇒ 剩下未渲染的部分也按「这份数据的真实尺度」估 ⇒
   * 一开始就只剩分布误差，不再有「120 vs 242」的量级误差。
   *
   * ## 为什么这不是「又变回动态均值」
   *
   * 定格之后 `record()` **不再改它**。它只在会话加载完成那一刻取一次值，
   * 之后整个会话内是个常量 ⇒ 未渲染部分的总高仍然是稳定的。
   *
   * （`RowHeightCache.frozen` 就是这个状态。）
   */
  freezeFallbackFromCache(): number {
    if (this.frozen || this.heights.size === 0) return this.fallbackHeight();
    this.fallback = Math.max(MIN_VALID_H, this.sum / this.heights.size);
    this.frozen = true;
    return this.fallback;
  }

  /** fallback 是否已被定格（调试 / 打点用） */
  get isFrozen(): boolean {
    return this.frozen;
  }

  /** 一段消息的总高度：有缓存用缓存，没缓存用 fallback */
  sumOver(ids: readonly string[]): number {
    if (ids.length === 0) return 0;
    const fb = this.fallbackHeight();
    let total = 0;
    for (const id of ids) {
      total += this.heights.get(id) ?? fb;
    }
    return total;
  }

  /** 已量过多少条（打点 / 调试用） */
  get size(): number {
    return this.heights.size;
  }

  /** 换成另一个会话 / 重新加载时清空（高度跟着数据走，不能跨会话复用） */
  clear(): void {
    this.heights.clear();
    this.sum = 0;
    // ⚠️ 定格也要复位：新会话的消息高度是另一份分布，
    //    留着上个会话的均值就是「用别人的尺子量自己」。
    this.frozen = false;
    this.fallback = this.initialFallback;
  }
}
