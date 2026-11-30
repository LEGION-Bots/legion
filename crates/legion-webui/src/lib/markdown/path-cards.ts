/**
 * ⭐ **本地文件链接 ⇒ 卡片**（`[]()` 那一半，#1285）
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么不在渲染器里出占位（跟 `![]()` 那条不一样）
 * ══════════════════════════════════════════════════════════════
 *
 * `![]()` 的卡片是**同步**决定的（扩展名不是图片 ⇒ 出卡），渲染器输出
 * `FILE_CARD_MARK` 占位就完事。
 *
 * 而「这个链接该不该出卡」判的是 **文件在不在** —— 那是异步 IPC。
 * 更要紧的是 `https://…` 与 `/abs/不存在.pdf` 的**区别**：
 *
 * | 写法 | 该长什么样 |
 * |---|---|
 * | `https://github.com/...` | 普通链接（绝不变成卡片） |
 * | `/abs/报告.pdf`（在） | 卡片 |
 * | `/abs/不存在.pdf`（不在） | 普通链接，点一下明确报「打不开」|
 *
 * ⇒ 渲染期不可能知道，只能「DOM 挂载后异步增强」（仓库里第 4 次用这个模式，
 * 前三个：`FILE_CARD_MARK` / `MERMAID_MARK` / `VIDEO_*_MARK`）。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 这条路径是事故高发区（#558 / #705 / #680）
 * ══════════════════════════════════════════════════════════════
 *
 * 三条都用上了、一条没绕开：
 *
 * 1. **不新建 mount 路径** —— 换卡走 `img-fallback.replaceWithCard()`，
 *    卡片进同一个 `mountedCards` 登记表 ⇒ `sweepDetached` 统一收尸（#558）。
 * 2. **幂等** —— `{@html}` 每帧重建子树，本函数每帧重跑：已处理过的锚点带
 *    `data-path-card` 标记直接跳过，不会越换越多。
 * 3. **判断「是不是路径」不许自己再写一份** —— 复用 `classifyLinkHref()`
 *    （Windows 盘符 / `%XX` 解码 / `file://`，37 条测试守着）。
 *    自己写一个 `startsWith("/")` 就是第二份真相，`C:\x` 立刻漏。
 *
 * ══════════════════════════════════════════════════════════════
 * 存在性查询：批量 + 缓存（N4 判据：10 个路径 ≤ 2 次 IPC）
 * ══════════════════════════════════════════════════════════════
 *
 * 一条消息 10 个交付文件，逐个查就是 10 次 IPC，而且流式期间**每帧**重跑。
 * 所以：
 *
 * · **一次调用查完本批所有未见过的路径**（`pathsExist` 的入参就是数组）
 * · **命中缓存的不查** —— 流式重扫时同一批路径已经查过 ⇒ 0 次 IPC
 * · 缓存有 TTL（60s）：文件是在会话中间才生成的也能在下一轮变卡片
 * · **IPC 失败（reject）也记一笔**（5s 的短 TTL）—— 否则每帧都会重发一次
 *   注定失败的请求；短 TTL 保证工具修好之后能自愈，而不是永久黑名单
 */

import { type AttachmentMenu } from "$lib/editor/attachment";
import { replaceWithCard } from "$lib/markdown/img-fallback";
import { classifyLinkHref } from "$lib/markdown/link-click";
import { cardLabel, shortenPath } from "$lib/markdown/path-label";
import { parseVideoFileSrc } from "$lib/markdown/video-file";

/**
 * 这些子树里的 `<a>` **不归本模块管**（它们各有自己的占位/交互）。
 *
 * · `data-video-embed` / `data-video-file` —— 视频卡（#719 / #962），
 *   播放器就是它自己；再换成本地文件卡等于把播放按钮吃了
 * · `data-mermaid` —— 图（将来图里有链接也不该变卡）
 * · `data-attachment-card` —— 已经是卡片了
 * · `data-code-copy` —— 代码块里的按钮
 */
const SKIP_SELECTOR = [
  "[data-video-embed]",
  "[data-video-file]",
  "[data-mermaid]",
  "[data-attachment-card]",
  "[data-code-copy]",
].join(",");

/** 处理状态挂在锚点上（幂等的唯一依据） */
export type PathCardState = "pending" | "missing" | "unknown";

/**
 * `pathsExist` 的结果缓存。
 *
 * ⚠️ 模块级（不是函数级）：`{@html}` 每帧会新建一棵子树 ⇒ 函数级缓存等于没有。
 */
type CacheEntry = { at: number; v: boolean | null; ttl: number };
const cache = new Map<string, CacheEntry>();

/** 正常结果 / 失败结果各自的有效期 */
const TTL_OK_MS = 60_000;
const TTL_FAIL_MS = 5_000;

/** 缓存上限（长会话里 agent 会提到成百上千个路径） */
const CACHE_MAX = 500;

/** 查缓存；过期即视为没有 */
function cached(path: string, now: number): { hit: true; v: boolean | null } | { hit: false } {
  const e = cache.get(path);
  if (!e) return { hit: false };
  if (now - e.at > e.ttl) {
    cache.delete(path);
    return { hit: false };
  }
  return { hit: true, v: e.v };
}

/**
 * 清空缓存 —— **只给测试**。
 *
 * 生产不调（跟 `attachedCardCount` 同一个理由：它是判据的入口，不是功能）。
 */
export function resetPathCardCache(): void {
  cache.clear();
}

export type PathCardOptions = {
  /** 批量存在性查询（`ipc.call("pathsExist", { paths })`） */
  exists: (paths: string[]) => Promise<(boolean | null)[]>;
  /** 右键菜单；不传 = 卡片不可点也无菜单（文档阅读面不该有） */
  menu?: AttachmentMenu;
  /** 卡片可交互（点开 / 悬停预览）；默认 true（气泡） */
  interactive?: boolean;
  /** 注入时钟（测试用） */
  now?: () => number;
};

export function attachPathCards(
  root: HTMLElement,
  opts: PathCardOptions,
): { dispose: () => void; sweep: () => void } {
  const now = opts.now ?? Date.now;
  let disposed = false;

  /** 本批：把它们换成卡片（或标记为已知不在） */
  const apply = (batch: Array<{ el: HTMLAnchorElement; path: string }>): void => {
    for (const { el, path } of batch) {
      /**
       * ⚠️ 期间被 `{@html}` 冲掉了（流式还在跑）⇒ 这个锚点已经不在了，
       * 换卡等于往幽灵节点上写东西。下一次 sweep 会拿新的锚点重来。
       */
      if (!el.isConnected) continue;
      if (el.dataset.pathCard !== "pending") continue;

      const got = cached(path, now());
      if (!got.hit) continue;

      if (got.v === true) {
        replaceWithCard(el, {
          name: cardLabel(el.textContent ?? "", path),
          href: path,
          size: "",
          interactive: opts.interactive ?? true,
          caption: shortenPath(path),
          menu: opts.menu,
        });
      } else {
        // `false` = 确定不在；`null` = 不知道（权限…）。两者都留链接，语义分开记。
        el.dataset.pathCard = got.v === false ? "missing" : "unknown";
      }
    }
  };

  /** 查一批没见过的路径，然后统一 apply */
  const resolve = async (batch: Array<{ el: HTMLAnchorElement; path: string }>): Promise<void> => {
    const missing = [...new Set(batch.map((b) => b.path))].filter((p) => !cached(p, now()).hit);

    if (missing.length > 0) {
      let got: (boolean | null)[] | null = null;
      try {
        got = await opts.exists(missing);
      } catch (e) {
        /**
         * ⚠️ 失败**不是**「文件不存在」—— 那是把工具故障读成否定结论。
         * 全部按 `null`（不知道）记，UI 上留成普通链接。
         */
        console.error("[pathsExist]", e);
      }

      const at = now();
      missing.forEach((p, i) => {
        const v = got ? (got[i] ?? null) : null;
        cache.set(p, { at, v, ttl: got ? TTL_OK_MS : TTL_FAIL_MS });
      });
      if (cache.size > CACHE_MAX) cache.clear();
    }

    if (disposed) return;
    apply(batch);
  };

  const sweep = (): void => {
    if (disposed) return;

    const batch: Array<{ el: HTMLAnchorElement; path: string }> = [];
    for (const a of root.querySelectorAll<HTMLAnchorElement>("a[href]")) {
      // 幂等：处理过的不再进批（`{@html}` 重建后是新节点，自然会重来一遍）
      if (a.dataset.pathCard) continue;
      if (a.closest(SKIP_SELECTOR)) continue;

      const target = classifyLinkHref(a.getAttribute("href"));
      if (target.kind !== "path" || !target.target) continue;
      // 视频文件归播放器（同 SKIP_SELECTOR 那条注释，这里是兜底）
      if (parseVideoFileSrc(target.target)) continue;

      a.dataset.pathCard = "pending" satisfies PathCardState;
      batch.push({ el: a, path: target.target });
    }

    if (batch.length > 0) void resolve(batch);
  };

  return {
    sweep,
    dispose: () => {
      disposed = true;
    },
  };
}
