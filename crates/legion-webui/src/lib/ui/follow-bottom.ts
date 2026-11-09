/**
 * ⭐ **通用「跟底」action** —— 容器内容变高时自动滚到底部。
 *
 * ```svelte
 * <div class="ev-scroll" use:followBottom>...</div>
 * ```
 *
 * ## 它做什么（就三件）
 *
 * 1. 用户**一动手**（wheel / touchstart / keydown）⇒ 取消跟底
 * 2. 用户**滚回底部** ⇒ 恢复跟底
 * 3. 内容变高 && 跟底中 ⇒ 滚到底（**瞬移，不做平滑**）
 *
 * 判据全文在 `follow-bottom.logic.ts` 的模块文档（那条「区分用户滚 vs 内容长高」）。
 *
 * ## ⚠️⚠️ 使用前提：容器必须有**确定高度**
 *
 * 滚动容器的 `clientHeight` 必须是**被约束的**，不是被内容撑开的：
 *
 * ```css
 * .parent  →  display: flex; flex-direction: column; height: 180px;
 * .scroll  →  flex: 1; min-height: 0; overflow-y: auto;
 * ```
 *
 * ⚠️ 上面这段**故意不写完整的 CSS**（不写块注释记号）——
 *    在块注释里再出现一次「星号 + 斜杠」，会把外层注释**提前关掉**，
 *    后面的注释内容全变成代码 ⇒ 整个文件语法崩掉。
 *    （2026-11-09 刚踩：在 CSS 示例里写了句注释，那个结束记号把外层注释关了，svelte-check 报 79 个语法错误。）
 *
 * **没高度 ⇒ 永不溢出 ⇒ 滚动条都不存在 ⇒ 这个 action 看起来"完全没生效"。**
 *
 * 到时候会以为 action 写坏了，其实是布局问题。这个坑必须先说在前面。
 *
 * ## ⚠️ 别在 CSS 里给这个容器加 `scroll-behavior: smooth`
 *
 * 判据：**「滚」是给用户看的过程，「跳」是状态切换。** 跟底是状态切换，要瞬移。
 * 加了 smooth 之后，流式时每一帧都发起一次平滑滚动 ⇒ 动画互相打断 ⇒ 抖动。
 *
 * ## 为什么用 MutationObserver 而不是 ResizeObserver
 *
 * `ChatView` 那边用 `ResizeObserver` 观察**内容包裹层**（`.chat`）—— 那是对的，
 * 因为它有一个包住所有消息的容器。
 *
 * ⚠️ 但通用场景不一定有包裹层：`{#each}` 的直接子元素就是滚动容器的孩子
 * （`ev-scroll` 就是这样）。硬加一层包裹层会改 `flex gap` 的语义。
 *
 * ⇒ 这里用 **`MutationObserver`（childList + subtree + characterData）**：
 * - `childList`：追加/删除节点（比如新的一步）
 * - `characterData`：**文本内容变化**（流式吐字就是这种，节点没增删）
 *
 * 然后下一帧测量 + 滚。不依赖任何 DOM 结构。
 *
 * ⚠️ 两个都要：只监听 `childList` 会漏掉流式文本更新（节点没变、只变字）。
 *
 * ## 为什么还要 ResizeObserver
 *
 * 容器自己的尺寸会变（面板展开/折叠、窗口缩放、侧栏开合）。
 * `display: none → block` 时 `clientHeight` 从 0 变正 —— 这时候内容早就在了，
 * 但没有任何 `Mutation` ⇒ 得靠 `ResizeObserver` 补这一下。
 *
 * ## 边界：为什么这不是「万能滚动 action」
 *
 * **故意不做**这些（方向相反或特定于业务）：
 * - 触顶加载更老（往上，分页）
 * - 加载时保持视觉位置（**锚点补偿**）—— 往上锚定 vs 往下追，**方向相反**
 * - 惯性刹车（macOS 滚动 + overflow 切换）
 *
 * > 判据：**方向相反的能力不合并。** 塞一起会变成新的负担。
 *
 * `ChatView.svelte` 里那套（含锚点补偿 + 惯性刹车）**不迁移**到这里 ——
 * 为了"统一"去改 24 处踩过坑的代码，风险大于收益。
 */

import { distanceToBottom, nextPinnedIntent } from "./follow-bottom.logic";

export type FollowBottomOptions = {
  /** 距底多少像素算「到底了」（默认见 `DEFAULT_BOTTOM_EPS`） */
  bottomEps?: number;
  /**
   * 初始是否跟底（默认 `true`）。
   *
   * ⚠️ 初始值的语义：**"用户想看最新的"是默认意图**。
   * 第一次内容出现时就会滚到底。
   */
  initial?: boolean;
};

/** 给外部用的句柄（`use:followBottom` 的返回值） */
export type FollowBottomHandle = {
  /** 手动跳到底部，并恢复跟底 */
  jumpToBottom(): void;
  /** 现在是不是跟底中 */
  readonly pinned: boolean;
};

/**
 * {}Svelte action。
 *
 * ⚠️ 返回值里带 `update` / `destroy`，{}Svelte 会在参数变化/卸载时调。
 */
export function followBottom(
  el: HTMLElement,
  options: FollowBottomOptions = {},
): { update(next: FollowBottomOptions): void; destroy(): void } {
  const bottomEps = options.bottomEps;

  /** 跟底意图（用户想不想看最新） */
  let pinned = options.initial ?? true;

  /**
   * 上一次看到的 `scrollTop`。
   *
   * ⭐ 这是「区分用户滚 vs 内容长高」的**唯一依据**，别删也别想当然地
   * 换成"距底距离"（换了会在流式时反复翻转，见 logic 模块的文档）。
   */
  let lastScrollTop = el.scrollTop;

  /** 我们自己在滚的时候，别把这次 scroll 误判成"用户动了" */
  let selfScrolling = false;

  let rafId = 0;

  // ── 滚到底（瞬移） ──
  function snapToBottom(): void {
    selfScrolling = true;
    el.scrollTop = el.scrollHeight;
    lastScrollTop = el.scrollTop;
    // ⚠️ 不同步清 `selfScrolling` —— scroll 事件是异步派发的，
    //    在事件里看到它才算数（见 onScroll）。
  }

  /** 合并到下一帧（流式时 characterData 每帧都在变，不合并会疯狂滚） */
  function scheduleSnap(): void {
    if (rafId) return;
    rafId = requestAnimationFrame(() => {
      rafId = 0;
      if (!pinned) return;
      snapToBottom();
    });
  }

  function onScroll(): void {
    const st = el.scrollTop;

    // 我们自己刚滚的那一下 —— 不算用户意图
    if (selfScrolling) {
      selfScrolling = false;
      lastScrollTop = st;
      return;
    }

    const dist = distanceToBottom(el);
    pinned = nextPinnedIntent({
      prevScrollTop: lastScrollTop,
      scrollTop: st,
      dist,
      pinned,
      eps: bottomEps,
    });
    lastScrollTop = st;
  }

  /**
   * 用户**一动手**就取消跟底。
   *
   * 判据：「想不想看历史」看的是「有没有动手」，不是「位置在哪」——
   * 位置判定会被我们自己的滚底干扰。
   *
   * ⚠️ **不要加 `pointerdown`** —— 点内容是为了选字/复制/展开，
   * 那不代表"我想往上翻"。
   */
  function onUserInput(): void {
    pinned = false;
  }

  const INPUT_EVENTS = ["wheel", "touchstart", "keydown"] as const;

  el.addEventListener("scroll", onScroll, { passive: true });
  for (const ev of INPUT_EVENTS) {
    el.addEventListener(ev, onUserInput, { passive: true });
  }

  /**
   * 内容变化 ⇒ 下一帧跟底。
   *
   * ⚠️ 必须 `subtree: true` —— 追加的节点可能嵌在深层。
   * ⚠️ 必须 `characterData: true` —— 流式吐字不改节点结构，只改文本。
   */
  const mo = new MutationObserver(() => {
    if (!pinned) return;
    scheduleSnap();
  });
  mo.observe(el, {
    childList: true,
    subtree: true,
    characterData: true,
  });

  /**
   * 容器尺寸变化（展开/折叠/窗口缩放）。
   *
   * `display: none → block` 时 `clientHeight` 从 0 变正，但内容没变过
   * ⇒ MutationObserver 不触发 ⇒ 得靠这个补上「终于能滚了」那一下。
   */
  const ro = new ResizeObserver(() => {
    if (!pinned) return;
    scheduleSnap();
  });
  ro.observe(el);

  // 初始：如果本来就有内容，先落到底
  if (pinned && el.scrollHeight > el.clientHeight) {
    snapToBottom();
  }

  return {
    update(next: FollowBottomOptions): void {
      // 只认 `initial`（bottomEps 是建的时候的常量，改它没意义）
      if (next.initial !== undefined && next.initial !== pinned) {
        pinned = next.initial;
        if (pinned) scheduleSnap();
      }
    },
    destroy(): void {
      el.removeEventListener("scroll", onScroll);
      for (const ev of INPUT_EVENTS) {
        el.removeEventListener(ev, onUserInput);
      }
      mo.disconnect();
      ro.disconnect();
      if (rafId) cancelAnimationFrame(rafId);
    },
  };
}
