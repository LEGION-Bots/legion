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
 */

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

/** 卡片上的文案（由调用方每次取最新的 —— 切语言后旧快照会留在闭包里）。 */
export interface VideoEmbedLabels {
  /** 播放按钮的无障碍标签 / 可见提示 */
  play: string;
  /** 「在原站打开」 */
  openOriginal: string;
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
): VideoEmbedHandle {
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
      ph.replaceWith(buildCard(ref, ph, getLabels()));
      n++;
    }
    return n;
  };

  return {
    sweep,
    dispose: () => root.removeEventListener("click", onClick),
  };
}

/**
 * 建一张播放器卡片。
 *
 * ## 卡片里有什么
 *
 * ```
 * ┌──────────────────────────────┐
 * │        ▶  点击播放            │   ← button，点了才建 iframe
 * │  bilibili · 在原站打开        │   ← provider 名 + 原链接
 * └──────────────────────────────┘
 * ```
 *
 * 拿不到缩略图（要请求第三方 API），所以封面是纯色块 + 播放图标 —— 这也顺带
 * 兑现了「点之前零第三方请求」。
 */
function buildCard(ref: VideoRef, placeholder: HTMLElement, labels: VideoEmbedLabels): HTMLElement {
  const card = document.createElement("div");
  card.className = "lg-video-embed";
  card.setAttribute("data-provider", ref.provider);
  card.setAttribute("data-video-href", ref.originalUrl);

  /**
   * ⭐ 标题走 `data-video-title`（而不是直接塞进 `title` 属性）：
   * 它有两个消费方 —— 卡片的 hover 提示，和建出来的 iframe 的 `title`
   * （读屏器念的）。放一处，两个地方读同一个源。
   */
  const rawLabel = (placeholder.textContent ?? "").trim();
  // 裸 URL 的 label 就是 URL 本身 —— 当标题显示毫无信息量，丢掉
  const title = rawLabel && rawLabel !== ref.originalUrl ? rawLabel : "";
  if (title) card.setAttribute("data-video-title", title);

  const cover = document.createElement("button");
  cover.type = "button";
  cover.className = "lg-video-cover";
  /**
   * 无障碍标签带上 provider + 标题 —— 读屏器只念「播放」是不够的，
   * 一页可能有五条视频，用户分不出点的是哪个。
   */
  cover.setAttribute("aria-label", title ? `${labels.play} · ${title}` : labels.play);

  const icon = document.createElement("span");
  icon.className = "lg-video-play";
  icon.setAttribute("aria-hidden", "true");
  icon.textContent = "▶";
  cover.appendChild(icon);

  if (title) {
    const tip = document.createElement("span");
    tip.className = "lg-video-title";
    tip.textContent = title;
    cover.appendChild(tip);
  }

  const hint = document.createElement("span");
  hint.className = "lg-video-hint";
  hint.textContent = labels.play;
  cover.appendChild(hint);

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
