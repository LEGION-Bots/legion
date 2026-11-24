/**
 * 视频站的「点开才加载」播放器（#719）
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么是「占位 + DOM 增强」
 * ══════════════════════════════════════════════════════════════
 * `renderBubbleMarkdown` 是**同步纯函数**，而 iframe 不能在这儿建 —— 不是因为
 * 异步，是因为**不该在渲染时就建**（见下面 click-to-load）。
 *
 * 所以照抄仓库里已有的那套（`FILE_CARD_MARK`+`attachFileCards` /
 * `MERMAID_MARK`+`attachMermaidFigures`）：渲染层出**占位**，DOM 挂载后换成真控件。
 * 判据：**同一个问题用同一个解法**，别为这件事开第三条架构。
 *
 * ══════════════════════════════════════════════════════════════
 * ⭐⭐ 安全：iframe.src **只从这个文件拼出来**
 * ══════════════════════════════════════════════════════════════
 * 单子里写得很清楚：绝不把任意 URL 塞进 `iframe.src`。做法是两级 ——
 *
 * ① **host 用精确集合**，不用 `endsWith` / `includes`：
 *
 * ```ts
 * "evilbilibili.com".endsWith("bilibili.com")        // false —— 这个骗不到
 * "xbilibili.com".endsWith("bilibili.com")           // true  ← ⚠️ 这个能骗到
 * ```
 * ⇒ 两个都不安全，用 `new URL()` 解析后 `hostname` 精确匹配 `Set`。
 *
 * ② **embedUrl 是我们拼的，不是用户给的**：白名单常量域名 + 过严格正则的 id
 *    + 纯数字的分P。原 URL 里**除了这些，一个字都不进 iframe.src**
 *    （query 里其他参数、fragment、用户名密码全部丢弃）。
 *
 * ⚠️ 点击那一刻**重新 parse 一次**（从 `data-video-href`），不是把拼好的
 *    `embedUrl` 存在 DOM 里再读回来 —— 那样「唯一入口」就破了：改写 DOM 属性
 *    的人可以直接指定任意 src。现在已经过一遍白名单，改属性也只能改出一个
 *    仍然合法的 URL。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ Tauri CSP（单子里说「最容易到交付才发现」的那条）
 * ══════════════════════════════════════════════════════════════
 * **已量**：`crates/legion-webui/src-tauri/tauri.conf.json` 里 `security.csp`
 * 是 `null` ⇒ 没有 CSP 注入 ⇒ `frame-src` 这条风险**当前不成立**
 * （iframe 不会被拦）。`npm run dev` 和打包版在这一层一致，不会出现
 * 「浏览器 dev 里能播、打包后不能」。
 *
 * ⚠️ **但 `csp: null` 是将来会咬人的那种状态**：哪天有人把 CSP 加回来，
 *    iframe 会**静默白屏**（不是报错，是一片空白 —— 最难查的那种）。
 *    ⇒ 加 CSP 时必须同时放行这两条：
 *      · `frame-src https://player.bilibili.com https://www.youtube-nocookie.com`
 *    ⇒ 判据：**改 CSP 的人不会想到这个文件，所以这条警告也得进 PR 正文。**
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么 click-to-load（不是渲染时就建 iframe）
 * ══════════════════════════════════════════════════════════════
 * 一页 50 条消息 × 每条一个 iframe = 50 个第三方页面同时加载：
 *   · 每条都往 b 站 / youtube 报到 ⇒ **泄露 IP + referrer**
 *   · 50 份播放器脚本，内存和首屏网络都吃不消
 * ⇒ 用户点了才建。代价是多一次点击。
 *
 * ══════════════════════════════════════════════════════════════
 * ⭐ 第二刀（2026-11-24）：卡片不再是白卡
 * ══════════════════════════════════════════════════════════════
 * 第一刀交付后实测发现卡片是**一整块 16:9 的白板**：一页五条视频长得一模一样，
 * 用户看不出点开是哪个。这是两个病，不是一���：
 *
 * | 病 | 方 |
 * |---|---|
 * | 426px 的空白方块把一屏占满 | **形态**问题 ⇒ 改成横向卡（左缩略图 + 右文字） |
 * | 卡上一个字都没有 | **内容**问题 ⇒ 只有站方 API 给得了标题 |
 *
 * ⇒ 封面只是标题的视觉替身；真正缺的是**识别信息**。
 *
 * ## 封面 / 标题从哪来
 *
 * 走 `video_meta` 命令（Rust 侧抓站方 API）—— 前端 fetch 不到：b 站那个接口
 * 的响应头里**没有 `Access-Control-Allow-Origin`**（2026-11-24 实测）。
 *
 * ## ⚠️ 懒加载是两层的
 *
 * | 层 | 什么时候 | 为什么 |
 * |---|---|---|
 * | **iframe**（播放器） | 用户**点击** | 见上面 click-to-load |
 * | **meta**（封面 + 标题） | 卡片**滚到可见** | 打开聊天不该发任何外部请求 |
 *
 * 第二层用 `IntersectionObserver`（`rootMargin: 200px` 提前备货）。
 * 两层都不做，就是「打开聊天 = 一屏 N 个 b 站请求」。
 *
 * ⚠️ 同一会话内同一条视频**只抓一次** —— 缓存在 `video-meta.ts` 的 Map。
 */

import type { VideoMeta } from "$lib/ipc";
import { createVideoMetaCache, type VideoMetaGetter } from "$lib/markdown/video-meta";

/**
 * 占位标记：`attachVideoEmbeds()` 靠它认出「这个占位要换成播放器卡片」。
 *
 * ⚠️ 定义在这里（而不是 `render-bubble.ts`）是因为**消费方在本文件** ——
 * 生产者（render-bubble）import 它，方向是单向的，不会成环。
 */
export const VIDEO_EMBED_MARK = "data-video-embed";

/**
 * 已经换成卡片的标记（幂等用）。
 *
 * 流式期间 `{@html}` 每帧重建 DOM，占位会重新长出来 ⇒ `sweep()` 必须能
 * **反复跑**。换过的卡片不再带 `VIDEO_EMBED_MARK`（下面 replaceWith 时
 * 建的是新元素），所以天然不会被重复处理；这个属性是给「点了播放之后」的
 * 卡片留的，防止点击后又被 sweep 换回去。
 */
export const VIDEO_READY_MARK = "data-video-ready";

export type VideoProvider = "bilibili" | "youtube";

/** `parseVideoUrl` 的产物。**这是 embedUrl 的唯一来源。** */
export interface VideoRef {
  provider: VideoProvider;
  /** 校验通过的站内 id（BVxxxxxx / av<数字> / YouTube 11 位） */
  id: string;
  /** ⭐ 我们拼出来的 embed 地址 —— 只有白名单域名 + 上面的 id + 数字分P */
  embedUrl: string;
  /** 原链接（给「在原站打开」用，也是点击时重新 parse 的输入） */
  originalUrl: string;
}

/**
 * YouTube 的 host —— **精确集合**。
 *
 * 不收 `youtube-nocookie.com`（它只是我们 embed 的目标，不是用户会贴的链接），
 * 也不收各种 `*.youtube.com` 通配（子域没有穷举完就是漏洞）。
 */
const YOUTUBE_HOSTS = new Set([
  "youtube.com",
  "www.youtube.com",
  "m.youtube.com",
  "music.youtube.com",
  "youtu.be",
  "www.youtu.be",
]);

/**
 * bilibili 的 host —— 精确集合。
 *
 * ⚠️ **不含 `b23.tv`**：短链要发 HTTP 请求才能拿到真地址，而客户端在这里
 * 不该做网络请求（同 click-to-load 的判据：能不能不报外网就不报）。
 * 短链因此降级成普通链接 —— 这是明确的取舍，不是漏掉。
 */
const BILIBILI_HOSTS = new Set(["bilibili.com", "www.bilibili.com", "m.bilibili.com"]);

/** YouTube video id：11 位，字母数字 + `_` `-` */
const YT_ID = /^[A-Za-z0-9_-]{11}$/;

/**
 * bilibili BV 号：`BV` + 10 位。
 *
 * 字符集是官方的 base58 变体 —— **不含 `0` `O` `I` `l`**（防混淆）。用宽松的
 * `[A-Za-z0-9]` 也能匹配大多数，但那会让 `BV0000000000` 这类明显不存在的号
 * 通过校验，白让用户点一次才失败。
 *
 * ⚠️ 跟 `legion-core/src/video.rs` 的 `is_bv_id` 是**同一个判据的两个副本**
 *    （那边写成逐字符判定、这边写成正则）。**改一处必须改两处**。
 */
const BV_ID = /^BV[1-9A-HJ-NP-Za-km-z]{10}$/;

/** bilibili av 号：`av` + 数字 */
const AV_ID = /^av[0-9]{1,12}$/i;

/**
 * 把一个 URL 认成「支持的视频」，认不出就是 `null`。
 *
 * **纯函数**，不碰 DOM、不发请求 —— 所以能在 vitest（node 环境、无 jsdom）里测。
 *
 * ⚠️ 返回 `null` 是**正常路径**，不是错误：绝大多数链接都不是视频。
 *    调用方照旧渲染成 `<a>` 就对了。
 */
export function parseVideoUrl(raw: string): VideoRef | null {
  const s = (raw ?? "").trim();
  if (!s) return null;

  let u: URL;
  try {
    u = new URL(s);
  } catch {
    // 相对路径 / 畸形输入 —— 不是视频，交给原来的链接渲染
    return null;
  }

  // 只要 http(s)。`javascript:` / `data:` / `file:` 在这里就断掉
  if (u.protocol !== "https:" && u.protocol !== "http:") return null;
  // 视频站不会带端口；带了就是别的服务（或伪造），不认
  if (u.port) return null;

  const host = u.hostname.toLowerCase();

  if (YOUTUBE_HOSTS.has(host)) return parseYoutube(u, s);
  if (BILIBILI_HOSTS.has(host)) return parseBilibili(u, s);
  return null;
}

function parseYoutube(u: URL, originalUrl: string): VideoRef | null {
  const host = u.hostname.toLowerCase();
  const segs = u.pathname.split("/").filter(Boolean);

  let id = "";
  if (host === "youtu.be" || host === "www.youtu.be") {
    // https://youtu.be/<id>?t=30
    id = segs[0] ?? "";
  } else if (u.pathname === "/watch") {
    // https://www.youtube.com/watch?v=<id>
    id = u.searchParams.get("v") ?? "";
  } else if (segs.length === 2 && ["shorts", "embed", "live", "v"].includes(segs[0])) {
    // /shorts/<id> · /embed/<id> · /live/<id> · /v/<id>
    id = segs[1];
  }

  if (!YT_ID.test(id)) return null;

  return {
    provider: "youtube",
    id,
    /**
     * ⭐ 用 `youtube-nocookie.com` 而不是 `www.youtube.com`：
     * 后者在加载时就会种 cookie（即使用户没点播放，嵌入页本身也在跑）。
     * 既然整个设计目标是「别偷偷往外报到」，这一步也得跟上。
     *
     * `rel=0` = 播完不推荐其他频道（同一条精神）。
     */
    embedUrl: `https://www.youtube-nocookie.com/embed/${id}?rel=0`,
    originalUrl,
  };
}

function parseBilibili(u: URL, originalUrl: string): VideoRef | null {
  // /video/BV1xx411c7mD · /video/av12345
  const m = /^\/video\/([^/]+)\/?$/.exec(u.pathname);
  if (!m) return null;

  const rawId = m[1];
  const isBv = BV_ID.test(rawId);
  const isAv = !isBv && AV_ID.test(rawId);
  if (!isBv && !isAv) return null;

  /**
   * 分P：只接受**纯数字**，且限 1~999。
   *
   * ⚠️ 除了这个数字，query 里其他参数（`spm_id_from` / `vd_source` /
   * 各种分享追踪串）**全部丢弃** —— 它们既没用于播放，又可能带别人的
   * 追踪 id 进 iframe.src。
   */
  const pRaw = u.searchParams.get("p") ?? "";
  const p = /^[0-9]{1,3}$/.test(pRaw) ? Number(pRaw) : 1;
  const page = p >= 1 && p <= 999 ? p : 1;

  // BV 走 bvid=；av 走 aid=（player 要的是数字，不带 `av` 前缀）
  const param = isBv ? `bvid=${rawId}` : `aid=${rawId.slice(2)}`;

  return {
    provider: "bilibili",
    id: rawId,
    /**
     * `autoplay=0` —— 用户点的是「加载播放器」，不是「立刻出声」。
     * 一页可能点开好几个，全部自动播会吵成一片。
     *
     * `danmaku=0` —— 弹幕默认关。它是第三方内容流，且在小尺寸卡片里挤成一团。
     */
    embedUrl: `https://player.bilibili.com/player.html?${param}&p=${page}&autoplay=0&danmaku=0`,
    originalUrl,
  };
}

/**
 * 时长 → `12:03` / `1:02:03`。
 *
 * ⚠️ 非正数 / NaN / Infinity 一律返回**空串**（调用方据此不渲染那一格）。
 *    **不许用 `0:00` 冒充** —— 那是一个看起来正常的假值。
 */
export function formatDuration(secs: number | undefined): string {
  if (secs === undefined || !Number.isFinite(secs) || secs <= 0) return "";
  const total = Math.round(secs);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

/** 卡片上的文案（由调用方每次取最新的 —— 切语言后旧快照会留在闭包里）。 */
export interface VideoEmbedLabels {
  /** 播放按钮的无障碍标签 / 可见提示 */
  play: string;
  /** 「在原站打开」 */
  openOriginal: string;
}

export interface VideoEmbedOptions {
  /**
   * 取元信息。省略 = 走 IPC + 会话缓存（`createVideoMetaCache()`）。
   *
   * ⚠️ 留这个口子是为了测试能注入假 getter（不用 mock IPC 模块）。
   */
  getMeta?: VideoMetaGetter;
}

export interface VideoEmbedHandle {
  /** 把占位换成卡片。**幂等** —— `{@html}` 每次更新都要重跑。 */
  sweep: () => number;
  dispose: () => void;
}

/**
 * 把 `root` 里的视频占位换成「点击播放」卡片。
 *
 * ## 为什么监听器挂在 `root` 上（而不是每张卡片一个）
 *
 * 卡片是 `sweep()` 建出来的，`{@html}` 更新会把它们连根冲掉 —— 每张卡挂一个
 * 监听器就得配套一套销毁逻辑（跟 `disposeFileCards` 那种「按 root.contains 判
 * 还在不在」的麻烦是同一件事）。
 *
 * 委托一个监听器给 root：root 自己的生命周期就是这段的生命周期，`dispose`
 * 一次搞定，且对**之后新长出来的卡片**天然生效。
 *
 * ## 为什么不用 `addEventListener` 判 `interactive`
 *
 * `interactive` 的语义是「附件卡片能不能点开文件」（见 `MarkdownBody.svelte`）。
 * 视频能不能播跟它不是一回事 —— **笔记里也该能播**（同 mermaid 那条判据）。
 * 所以本函数不接 `interactive` 参数。
 */
export function attachVideoEmbeds(
  root: HTMLElement,
  getLabels: () => VideoEmbedLabels,
  opts: VideoEmbedOptions = {},
): VideoEmbedHandle {
  const getMeta = opts.getMeta ?? createVideoMetaCache();

  const onClick = (ev: MouseEvent) => {
    const target = ev.target as HTMLElement | null;
    const cover = target?.closest?.(".lg-video-cover") as HTMLElement | null;
    if (!cover || !root.contains(cover)) return;

    const card = cover.closest(".lg-video-embed") as HTMLElement | null;
    if (!card) return;

    // ⭐ 唯一入口：重新 parse，不从 DOM 读现成的 src
    const ref = parseVideoUrl(card.getAttribute("data-video-href") ?? "");
    if (!ref) return;

    ev.preventDefault();
    ev.stopPropagation();

    const iframe = document.createElement("iframe");
    iframe.className = "lg-video-frame";
    iframe.src = ref.embedUrl;
    iframe.title = card.getAttribute("data-video-title") || ref.originalUrl;
    iframe.setAttribute("loading", "lazy");
    /**
     * `referrerpolicy` —— 不带 referrer 过去。播放器不需要知道我们从哪来，
     * 而这个值会一直跟着请求。
     */
    iframe.setAttribute("referrerpolicy", "no-referrer");
    /**
     * `allow` 只给播放需要的三项。**不给** camera / mic / geolocation ——
     * 播放器没有任何正当理由用它们，给了就是白送的权限。
     */
    iframe.setAttribute("allow", "fullscreen; encrypted-media; picture-in-picture");
    iframe.setAttribute("allowfullscreen", "");
    /**
     * `sandbox` —— 主要收益是**挡住 `top.location` 跳转**（第三方页面把整个
     * webview 导航走）。不设的话，跨域 iframe 虽然读不到我们的 DOM，
     * 但能把顶层窗口顶走。
     *
     * `allow-same-origin` 必须给（播放器要读写自己的 storage），
     * 它和 `allow-scripts` 同时存在会让沙箱对**那个域自己**失效 —— 这是
     * 业界通行取舍，不是疏漏：真正的隔离靠的是跨域 + 不出现 `allow-top-navigation`。
     */
    iframe.setAttribute("sandbox", "allow-scripts allow-same-origin allow-presentation");

    cover.replaceWith(iframe);
    // 卡片进「已播放」态：sweep 不再动它（见 VIDEO_READY_MARK 的注释）
    card.setAttribute(VIDEO_READY_MARK, "");
  };

  root.addEventListener("click", onClick);

  /**
   * 观察器 —— 卡片滚到可见才去抓封面 / 标题（第二层懒加载）。
   *
   * ⚠️ `rootMargin: 200px` = 提前 200px 开始抓。用户滚到位的时候封面已经在了，
   *    不会「滚过去先看到一块空」。
   *
   * ⚠️ 环境里**没有** `IntersectionObserver` 时**什么都不抓**（保持占位）。
   *    不是「退化成立即全抓」—— 那样等于在没验证过的环境里偷偷发 N 个请求。
   *    Tauri 的 WebView2 / WKWebView 都有它。
   */
  const observer =
    typeof IntersectionObserver === "undefined"
      ? null
      : new IntersectionObserver(
          (entries) => {
            for (const e of entries) {
              if (!e.isIntersecting) continue;
              const el = e.target as HTMLElement;
              // 只抓一次 —— 抓完就撤掉观察（缓存在 getMeta 里，这里不重复打）
              observer?.unobserve(el);
              void loadMeta(el);
            }
          },
          { rootMargin: "200px" },
        );

  /**
   * 抓一张卡的元信息并贴上去。
   *
   * ⚠️ 异步回来后**必须检查 `isConnected`** —— 流式期间 `{@html}` 每帧重建
   *    DOM，这块卡可能已经不在文档里了。往一个孤儿节点上贴 `<img>` 不会报错，
   *    只是白干，而且会让人误以为「封面有时候显示有时候不显示」。
   */
  async function loadMeta(card: HTMLElement): Promise<void> {
    const ref = parseVideoUrl(card.getAttribute("data-video-href") ?? "");
    if (!ref) return;
    const meta = await getMeta(ref);
    if (!meta || !card.isConnected) return;
    applyMeta(card, meta, getLabels());
  }

  const sweep = (): number => {
    const pending = Array.from(
      root.querySelectorAll<HTMLElement>(`[${VIDEO_EMBED_MARK}]`),
    ).filter((el) => !el.hasAttribute(VIDEO_READY_MARK));

    let n = 0;
    for (const ph of pending) {
      const ref = parseVideoUrl(ph.getAttribute("data-video-href") ?? "");
      // 认不出就**原样留着** —— 占位里本来就是「文字 + 原链接」的降级形态，
      // 不动它等于「跟没有这个功能时一模一样」。
      if (!ref) continue;
      const card = buildCard(ref, ph, getLabels());
      ph.replaceWith(card);
      observer?.observe(card);
      n++;
    }
    return n;
  };

  return {
    sweep,
    dispose: () => {
      root.removeEventListener("click", onClick);
      observer?.disconnect();
    },
  };
}

/**
 * 建一张**横向**播放器卡片。
 *
 * ```
 * ┌──────────┬───────────────────────────────┐
 * │          │ 标题（最多两行）               │
 * │  封面    │ UP 主 · 12:03 · bilibili      │
 * │  ▶(半透明)│                               │
 * └──────────┴───────────────────────────────┘
 * ```
 *
 * ## ⚠️ 为什么是横向而不是 16:9 大卡
 *
 * 第一版是 16:9 铺满气泡宽（820px ⇒ 426px 高）。实测反馈：「一张白卡，真的
 * 不知道是什么」。两个病：**太高**（一屏放不下两条）和**没信息**。
 * 横卡把高度压到 88px 左右，同时腾出右侧给标题。
 *
 * ## ⚠️ 播放按钮**覆盖**在封面上（2026-11-24 煊拍）
 *
 * 半透明压在图上，而不是排在旁边。好处是**两种状态长得一样**：
 * 有封面时它是图上的遮罩，没封面时它是色块上的遮罩 —— 用户永远看得出
 * 「这块能播」。排在旁边就没有这层保证了。
 *
 * ## 标题优先级：**链接文字 > 站方标题**
 *
 * ⚠️ 用户自己写的 `[bilibili 热门第一条](...)` 是**他的意图**，站方标题是
 * 站方的话术。前者优先。只有链接文字是「裸 URL 本身」（毫无信息量）时，
 * 才轮到站方标题。
 */
function buildCard(ref: VideoRef, placeholder: HTMLElement, labels: VideoEmbedLabels): HTMLElement {
  /**
   * ⚠️⚠️ 根元素必须是 `<span>`，**不能用 `<div>`**（2026-11-24 真机撞出来的）。
   *
   * 占位住在 `<p>` 里（markdown 一行 = 一个 paragraph）：
   *
   * ```html
   * <p>[标题](<span data-video-embed>…</span>)</p>
   * ```
   *
   * `<div>` 是**块级**，不允许进 `<p>`（HTML 内容模型）—— 浏览器会把 `<p>` 当场
   * 闭合，正文和卡片全错位。快通道真机实测的 DOM：
   *
   * ```html
   * <p>[再看一次同一条](<div class="lg-video-embed">…</div>
   * ```
   *
   * ⇒ 用 `<span>`（phrasing content，合法进 `<p>`），**块级布局交给 CSS 的
   *    `display: block`**。盒子模型不该由标签名决定。
   *
   * ⚠️ 同一条判据对 iframe 也适用 —— 它是 phrasing content（合法），但默认是
   *    inline 的替换元素，会吃到基线间隙 ⇒ CSS 里也给 `display: block`。
   */
  const card = document.createElement("span");
  card.className = "lg-video-embed";
  card.setAttribute("data-provider", ref.provider);
  card.setAttribute("data-video-href", ref.originalUrl);

  /**
   * ⚠️ `data-video-title` 有两个消费方 —— 卡片的 hover 提示，和建出来的
   * iframe 的 `title`（读屏器念的）。放一处，两个地方读同一个源。
   */
  const rawLabel = (placeholder.textContent ?? "").trim();
  // 裸 URL 的 label 就是 URL 本身 —— 当标题显示毫无信息量，丢掉
  const userTitle = rawLabel && rawLabel !== ref.originalUrl ? rawLabel : "";
  if (userTitle) card.setAttribute("data-video-title", userTitle);

  const cover = document.createElement("button");
  cover.type = "button";
  cover.className = "lg-video-cover";
  /**
   * 无障碍标签带上标题 —— 读屏器只念「播放」是不够的，一页可能有五条视频，
   * 用户分不出点的是哪个。
   */
  cover.setAttribute(
    "aria-label",
    userTitle ? `${labels.play} · ${userTitle}` : labels.play,
  );

  // ── 左：缩略图槽（封面会在这之后填进来）────────────────────
  const thumb = document.createElement("span");
  thumb.className = "lg-video-thumb";
  // 平台标记 —— 没封面时色块颜色不同，一眼能分开 b 站和油管
  thumb.setAttribute("data-provider", ref.provider);

  /**
   * ⭐ 播放键**盖在封面上**（半透明）。它是 `<span>` 不是 `<button>` ——
   * 整个卡片就是一个 `<button>`（`cover`），嵌套按钮是非法的 HTML。
   */
  const play = document.createElement("span");
  play.className = "lg-video-play";
  play.setAttribute("aria-hidden", "true");
  play.textContent = "▶";
  thumb.appendChild(play);

  cover.appendChild(thumb);

  // ── 右：文字列 ────────────────────────────────────────────
  const body = document.createElement("span");
  body.className = "lg-video-body";

  const title = document.createElement("span");
  title.className = "lg-video-title";
  // 站方标题要在 meta 到了之后才可能填 —— 现在只有用户写的那个
  title.textContent = userTitle;
  body.appendChild(title);

  const metaLine = document.createElement("span");
  metaLine.className = "lg-video-meta";
  /**
   * ⚠️ 现在就写平台名，**不留空**：meta 可能永远不来（网络不通 / 视频已删），
   *    那时候这一行至少还告诉用户「这是一条 bilibili 视频」。
   */
  metaLine.textContent = ref.provider;
  body.appendChild(metaLine);

  cover.appendChild(body);
  card.appendChild(cover);

  /**
   * 「在原站打开」—— 单子的风险 5：「别断掉跳原站的路」。
   *
   * ⚠️ 这个 `<a>` 会被 `attachLinkClick` 拦（事件委托挂在同一个 root 上），
   *    走 `openWithDefault` 交给系统浏览器。**这正是想要的** —— 在 webview
   *    里真导航会把聊天界面顶掉（那条注释在 `MarkdownBody.svelte`）。
   */
  const open = document.createElement("a");
  open.className = "lg-video-open";
  open.href = ref.originalUrl;
  open.target = "_blank";
  open.rel = "noopener noreferrer";
  open.textContent = `${ref.provider} · ${labels.openOriginal}`;
  card.appendChild(open);

  return card;
}

/**
 * 把抓到的元信息贴到卡片上。**只补空，不覆盖用户写的东西。**
 *
 * ⚠️ 三处都是「有条件才动」：
 * · 封面：`coverUrl` 非空才建 `<img>`；
 * · 标题：卡片上**没有用户文字**时才用站方标题；
 * · 副行：作者 / 时长 / 平台名，用 ` · ` 拼，空的不占位。
 */
function applyMeta(card: HTMLElement, meta: VideoMeta, labels: VideoEmbedLabels): void {
  const thumb = card.querySelector<HTMLElement>(".lg-video-thumb");
  const titleEl = card.querySelector<HTMLElement>(".lg-video-title");
  const metaEl = card.querySelector<HTMLElement>(".lg-video-meta");
  const coverBtn = card.querySelector<HTMLElement>(".lg-video-cover");
  if (!thumb) return;

  // ── 封面 ───────────────────────────────────────────────────
  if (meta.coverUrl && !thumb.querySelector(".lg-video-cover-img")) {
    const img = document.createElement("img");
    img.className = "lg-video-cover-img";
    img.src = meta.coverUrl;
    // 装饰性图片 —— 标题就在旁边，读屏器再念一遍是噪音
    img.alt = "";
    img.loading = "lazy";
    img.decoding = "async";
    /**
     * ⚠️⚠️ **必须有这个属性**。实测（2026-11-24）：
     *
     * | 请求头 | `i0.hdslb.com` 的响应 |
     * |---|---|
     * | 无 Referer | 200 |
     * | `Referer: tauri://localhost` | **403** |
     * | `Referer: http://localhost:1420` | **403** |
     *
     * Tauri 的 webview 默认**会**带 referer ⇒ 漏了这一行，所有 b 站封面
     * 会静默变成灰块（不报错、不红、只是图没了）。
     */
    img.referrerPolicy = "no-referrer";
    /**
     * 加载失败就**把图摘掉**，露出下面的平台色块 + 播放键。
     * 不留一个「破图」图标 —— 那比没有封面更糟。
     */
    img.addEventListener("error", () => img.remove(), { once: true });
    // 插在播放键**之前** ⇒ 播放键仍然盖在图上（z 序靠 DOM 顺序 + CSS）
    thumb.insertBefore(img, thumb.firstChild);
  }

  // ── 标题（只补空）──────────────────────────────────────────
  const hasUserTitle = card.hasAttribute("data-video-title");
  if (!hasUserTitle && meta.title && titleEl) {
    titleEl.textContent = meta.title;
    // 顺手把它挂到 data 上 —— iframe 的 `title`（读屏器）读的是这里
    card.setAttribute("data-video-title", meta.title);
  }

  // ── 副行：作者 · 时长 · 平台 ───────────────────────────────
  if (metaEl) {
    const provider = card.getAttribute("data-provider") ?? "";
    const parts = [meta.author, formatDuration(meta.durationSecs), provider].filter(
      (s) => !!s,
    );
    metaEl.textContent = parts.join(" · ");
  }

  // ── 时长角标（盖在缩略图右下）─────────────────────────────
  const dur = formatDuration(meta.durationSecs);
  if (dur && !thumb.querySelector(".lg-video-duration")) {
    const badge = document.createElement("span");
    badge.className = "lg-video-duration";
    badge.textContent = dur;
    thumb.appendChild(badge);
  }

  // 无障碍标签补上真标题
  const shownTitle = card.getAttribute("data-video-title") ?? "";
  coverBtn?.setAttribute(
    "aria-label",
    shownTitle ? `${labels.play} · ${shownTitle}` : labels.play,
  );
}
