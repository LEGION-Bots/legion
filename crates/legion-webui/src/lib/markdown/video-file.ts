/**
 * 视频**文件**的「点开才建」播放卡片（#962）
 *
 * ══════════════════════════════════════════════════════════════
 * 和 `video-embed.ts` 什么关系：**同一个卡片的两个 src 来源**
 * ══════════════════════════════════════════════════════════════
 * 那张卡片的形状（左缩略图槽 + 播放键 + 右边标题）跟「这视频是本地文件
 * 还是网络直链」**一点关系都没有** —— 用户看到的都是「一个能播的视频」。
 *
 * ⇒ 结构照抄 `video-embed.ts` 的 `buildCard`，CSS **完全共用**同一套
 *   `.lg-video-*` 类（所以根元素同时挂 `lg-video-embed` 和 `lg-vfile`，
 *   见下面 `buildCard` 的注释）。差别只有两处：
 *
 * | | video-embed | video-file（本文件） |
 * |---|---|---|
 * | 播放控件 | `<iframe>` + 拼出来的 `embedUrl` | **原生 `<video>`** + 原地址 |
 * | 元信息从哪来 | 站方 API（`video_meta` 命令） | 文件名（没有 API 可问） |
 *
 * ⚠️ 反过来也成立：**`video-embed` 不许接管本文件的东西**。它的点击
 *    处理读的是 `data-video-href`，本文件的卡片挂的是 `data-href` ⇒
 *    它拿到的永远是空串、`parseVideoUrl` 返回 null、**原样 return**。
 *    这个 bail 是显式契约，不是巧合（`video-embed.test.ts` 有护栏）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么本地和远程是**同一个组件**
 * ══════════════════════════════════════════════════════════════
 * `<video src>` 对 `asset://localhost/…` 和 `https://…` 的处理是**同一套**——
 * 都是「交给浏览器自带的媒体栈」。差别只在地址怎么来：
 *
 * | 地址 | 走什么 | 为什么 |
 * |---|---|---|
 * | Windows 盘符 / POSIX 绝对路径 | `assetUrl()` → `asset://…` | webview 不认裸路径（同 `.md-body img` 那条，2026-10-31） |
 * | `http(s)://` | **原样** | 本来就是浏览器能直接取的 URL |
 *
 * ⚠️ 所以不存在「本地播放器」和「远程播放器」两个组件 —— 只有一个。
 *
 * ══════════════════════════════════════════════════════════════
 * 懒加载为了什么（跟 iframe 卡理由不同，结论一样）
 * ══════════════════════════════════════════════════════════════
 * | | iframe 卡（#719） | 本文件 |
 * |---|---|---|
 * | 懒的是 | 第三方页面（JS / cookie / referer / IP） | **字节流**（几个 GB 的 mp4） |
 * | 靠什么 | 点击才 `replaceWith(iframe)` | 点击才建 `<video>` |
 *
 * **`<video>` 元素根本不进 DOM，直到用户点那张卡。** 所以「开聊零读盘 /
 * 零请求」不是靠 `preload` 属性保证的 —— 是**没有元素**保证的。
 * `preload="none"` 只是第二道保险（见 `createPlayer`）。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 安全：只放行三种地址形态，其余**降级**（不是报错）
 * ══════════════════════════════════════════════════════════════
 * | 输入 | 判 | 为什么 |
 * |---|---|---|
 * | `C:\x\a.mp4` / `/home/x/a.mp4` | ✅ 本地 | 走 asset 协议 |
 * | `https://x/a.mp4` | ✅ 远程 | `<video>` 直接取 |
 * | `data:video/mp4;base64,…` | ❌ | 一条消息几十 MB 的 base64；且没有任何正当用法（同族：`isSafeImageSrc` 只放行位图） |
 * | 相对路径 `bench/a.mp4` | ❌ | 它本来就解析不到（按 legion 进程 cwd 解析，不是 agent 的家）。**而且 `<video>` 没有「失效」降级 —— 只会是一块黑框**，不如老实退成文件卡 |
 * | `javascript:` / `blob:` / `file:` | ❌ | 前者是 XSS 载体；后两个在 webview 里不可靠 |
 *
 * 降级 = 保持现状（文件卡 / 普通链接），**不是空白**。
 *
 * ⚠️ 外连风险跟今天的 `<img src="https://…">` 是**同一档**，不是 iframe 那档：
 *    `<video>` 不带 cookie 之外的浏览器状态、不跑 JS、只是把字节交给解码器。
 *    真正的差异是**量**（视频比图大），而量的问题靠「点了才建元素」解决。
 */

import { extOf, baseName } from "$lib/editor/attachment-meta";
import { assetUrl } from "$lib/ipc";

/**
 * 占位标记：`attachVideoFiles()` 靠它认出「这个占位要换成播放卡片」。
 *
 * ⚠️ 定义在这里（而不是 `render-bubble.ts`）是因为**消费方在本文件** ——
 * 生产者（render-bubble）import 它，方向是单向的，不会成环。同
 * `VIDEO_EMBED_MARK` 那条。
 */
export const VIDEO_FILE_MARK = "data-video-file";

/** 已经换成卡片的标记（幂等用）。理由同 `VIDEO_EMBED_MARK`。 */
export const VIDEO_FILE_READY_MARK = "data-video-file-ready";

/**
 * 认的扩展名 —— **`<video>` 真能解的容器**，不是「看着像视频的」。
 *
 * | 扩展名 | 认 | 为什么 |
 * |---|---|---|
 * | `mp4` / `m4v` | ✅ | H.264/AAC，Chromium 系通吃 |
 * | `webm` | ✅ | VP8/VP9 |
 * | `ogv` | ✅ | Theora（老但通吃） |
 * | `mov` | ❌ | QuickTime 容器。**扩展名像、容器不同** ——asset 协议按魔数判出 `video/quicktime`，Chromium 不解 ⇒ 一块黑框。降级成文件卡更诚实 |
 * | `mkv` | ❌ | 同上（Matroska） |
 * | `avi` / `wmv` / `flv` | ❌ | 浏览器不解 |
 *
 * ⚠️ 这张表跟 `editor/attachment-meta.ts` 的 `IMAGE_EXT` **是两套判据**：
 *    那边判「要不要出缩略图」，这边判「能不能交给 `<video>`」。
 *    别想着合并 —— 图片能显示不等于视频能播。
 */
const VIDEO_EXT = new Set(["mp4", "m4v", "webm", "ogv"]);

/** Windows 盘符（同 `render-bubble.ts` / `link-click.ts` 的同名判据） */
const WINDOWS_DRIVE = /^[a-zA-Z]:[\\/]/;

export interface VideoFileRef {
  /** 原地址 —— `data-href` 存的就是这个（**不做 asset 转换**，转换在点击那一刻） */
  original: string;
  /** 文件名（卡片标题的兜底 —— 用户写了 alt / 链接文字时它让位） */
  name: string;
  /** 本地文件还是网络直链 —— 只影响两件事：要不要 `assetUrl()`、副行文案 */
  kind: "local" | "remote";
  /** 小写不带点的扩展名，用于副行（`mp4` / `webm`） */
  ext: string;
}

/**
 * 把一个地址认成「可以交给 `<video>` 的视频文件」，认不出就是 `null`。
 *
 * **纯函数** —— 不碰 DOM、不发请求、不读盘 ⇒ 能在 vitest（node、无 jsdom）里测。
 *
 * ⚠️ 返回 `null` 是**正常路径**：绝大多数地址都不是视频文件。
 */
export function parseVideoFileSrc(raw: string | null | undefined): VideoFileRef | null {
  const s = (raw ?? "").trim();
  if (!s) return null;

  // `data:` 一律不认（理由见文件头那张表）
  if (/^data:/i.test(s)) return null;

  let kind: VideoFileRef["kind"];
  if (WINDOWS_DRIVE.test(s)) kind = "local";
  else if (s.startsWith("/")) kind = "local";
  else if (/^https?:\/\//i.test(s)) kind = "remote";
  // 其余：相对路径 / `javascript:` / `blob:` / `file:` / `asset:` …
  else return null;

  /**
   * 判扩展名要**先去掉 query / fragment**：`https://x/a.mp4?t=1` 的 `extOf`
   * 会返回 `mp4?t=1`（它只按最后一个点切）。同 `isImagePath` 的写法。
   */
  const pathPart = s.split(/[?#]/)[0];
  const ext = extOf(pathPart);
  if (!VIDEO_EXT.has(ext)) return null;

  return { original: s, name: decodeName(baseName(pathPart)), kind, ext };
}

/**
 * 文件名要**解码**再显示。
 *
 * marked 会对 href 做 `encodeURI` ⇒ 中文名 / 空格在占位里是 `%E4%B8%AD`。
 * 这个字符串只有一个用途：**给人看**（卡片标题 / 副行），所以该解码。
 *
 * ⚠️ 解码失败（裸 `%`，不是合法转义）就**原样返回** —— 不抛、不吞。
 */
function decodeName(name: string): string {
  try {
    return decodeURIComponent(name);
  } catch {
    return name;
  }
}

/** 卡片上的文案（由调用方每次取最新的 —— 切语言后旧快照会留在闭包里） */
export interface VideoFileLabels {
  /** 播放按钮的无障碍标签（同 `video.play`） */
  play: string;
  /** 「用系统播放器打开」—— 解码不认 / 想看原画时的退路 */
  openFile: string;
  /** 副行：本地文件 */
  local: string;
  /** 副行：网络直链 */
  remote: string;
  /** 播放失败时的降级文案 */
  failed: string;
}

export interface VideoFileHandle {
  /** 把占位换成卡片。**幂等** —— `{@html}` 每次更新都要重跑。 */
  sweep: () => number;
  dispose: () => void;
}

/**
 * 把 `root` 里的视频文件占位换成「点击播放」卡片。
 *
 * 监听器挂在 `root` 上而不是每张卡一个 —— 理由同 `attachVideoEmbeds`：
 * 卡片是 `sweep()` 建出来的，`{@html}` 更新会把它们连根冲掉，逐卡监听就得
 * 配套一套销毁逻辑；委托给 root，root 的生命周期就是这段的生命周期。
 *
 * ⚠️ **不接 `interactive` 参数**：视频能不能播跟「附件卡能不能点开文件」不是
 * 一回事（同 `attachVideoEmbeds` 那条判据）—— 笔记里也该能播。
 */
export function attachVideoFiles(
  root: HTMLElement,
  getLabels: () => VideoFileLabels,
): VideoFileHandle {
  const onClick = (ev: MouseEvent) => {
    const target = ev.target as HTMLElement | null;
    const cover = target?.closest?.(".lg-vfile-cover") as HTMLElement | null;
    if (!cover || !root.contains(cover)) return;

    const card = cover.closest(".lg-vfile") as HTMLElement | null;
    if (!card) return;

    // ⭐ 唯一入口：从 `data-href` **重新 parse**，不读任何现成的 src
    //    （拼好的东西一旦进 DOM，「唯一入口」就破了 —— 同 video-embed 头部）
    const ref = parseVideoFileSrc(card.getAttribute("data-href") ?? "");
    if (!ref) return;

    ev.preventDefault();
    ev.stopPropagation();

    const title = card.getAttribute(VIDEO_FILE_MARK + "-title") ?? ref.name;
    cover.replaceWith(createPlayer(ref, title, getLabels()));
    // 卡片进「已播放」态：sweep 不再动它
    card.setAttribute(VIDEO_FILE_READY_MARK, "");
  };

  root.addEventListener("click", onClick);

  const sweep = (): number => {
    const pending = Array.from(
      root.querySelectorAll<HTMLElement>(`[${VIDEO_FILE_MARK}]`),
    ).filter((el) => !el.hasAttribute(VIDEO_FILE_READY_MARK));

    let n = 0;
    for (const ph of pending) {
      const ref = parseVideoFileSrc(ph.getAttribute("data-href") ?? "");
      /**
       * 认不出就**原样留着** —— 占位里本来就有降级形态（纯文字 / 普通链接），
       * 不动它等于「跟没有这个功能时一模一样」。
       */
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
 * 建 `<video>` 播放器。**只在点击那一刻调用** —— 这就是全部懒加载。
 *
 * ⚠️ 属性一个都不能少：
 * · `controls` —— 没有它就是个黑框（原生控件是唯一的 UI）
 * · `playsinline` —— iOS 的 WKWebView 不写这个会强制全屏，聊天界面直接没了
 * · `preload="metadata"` —— 元素都建出来了说明用户**已经表达了意图**，
 *   再让他点第二次（`none` 时是「点了才有第一帧」）是不必要的摩擦。
 *   `metadata` 只取文件头（asset 协议下是一次 ~KB 级 Range 请求）。
 *
 * ⚠️ **媒体元素没有 `referrerpolicy`**（HTML 规范里只有 img / iframe / a /
 *    area / link / script 有），所以这里不设 —— 设了也是无效属性，那才是
 *    真正的「看着安全其实没管」。若某个 CDN 因 referer 403，退路是卡片下面
 *    那条「用系统播放器打开」。
 */
function createPlayer(ref: VideoFileRef, title: string, labels: VideoFileLabels): HTMLElement {
  const video = document.createElement("video");
  video.className = "lg-video-frame lg-vfile-player";
  // 本地路径必须过 assetUrl（webview 不认裸路径）—— 远程原样
  video.src = ref.kind === "local" ? assetUrl(ref.original) : ref.original;
  video.controls = true;
  video.playsInline = true;
  video.preload = "metadata";
  // 读屏器念的是这个（`<video>` 没有更细的语义）
  video.title = title;

  /**
   * 播放失败**必须降级成看得见的话**，不能留一块黑框。
   *
   * 三种真实现场：文件被删了 / 扩展名对但容器其实是 mov / 远程地址 404。
   * 黑框在三种情况下长得一模一样 ⇒ 用户只会觉得「这软件的视频坏了」。
   */
  video.addEventListener(
    "error",
    () => {
      const failed = document.createElement("span");
      failed.className = "lg-vfile-failed";
      failed.textContent = `${labels.failed} · ${ref.name}`;
      video.replaceWith(failed);
    },
    { once: true },
  );

  return video;
}

/**
 * 建卡片。
 *
 * ## ⚠️ 根元素为什么同时挂 `lg-video-embed` 和 `lg-vfile`
 *
 * 那套 `.lg-video-*` CSS 是**形状**的样式（横卡 / 缩略图槽 / 播放键 / 悬停），
 * 跟「播的是 iframe 还是 `<video>`」无关。共用一套类 ⇒ 两种卡片长得一模一样，
 * 也只有一个地方要改。
 *
 * `lg-vfile` 是**行为**的锚点（点击处理认它）。两个类各管一摊，不重叠。
 *
 * ## ⚠️ 标签必须是 `<span>`
 *
 * 占位住在 `<p>` 里（markdown 一行 = 一个 paragraph），`<div>` 会被浏览器
 * 当场闭合 `<p>`、正文错位（2026-11-24 在 embed 卡上真机撞过）。块级布局
 * 交给 CSS 的 `display: flex` —— 盒子模型不该由标签名决定。
 */
function buildCard(ref: VideoFileRef, placeholder: HTMLElement, labels: VideoFileLabels): HTMLElement {
  const card = document.createElement("span");
  card.className = "lg-video-embed lg-vfile";
  card.setAttribute("data-href", ref.original);

  /**
   * 标题优先级：**占位里的文字 > 文件名**。
   *
   * `![我的录屏](C:/x/a.mp4)` 里那个「我的录屏」是**用户的话**，文件名是
   * 系统的。前者优先（同 `buildCard` in `video-embed.ts`：链接文字 > 站方标题）。
   * 裸 URL 当标签时等于没信息，丢掉。
   */
  const rawLabel = (placeholder.textContent ?? "").trim();
  const userTitle = rawLabel && rawLabel !== ref.original ? rawLabel : "";
  const shown = userTitle || ref.name;
  card.setAttribute(VIDEO_FILE_MARK + "-title", shown);

  const cover = document.createElement("button");
  cover.type = "button";
  cover.className = "lg-video-cover lg-vfile-cover";
  cover.setAttribute("aria-label", `${labels.play} · ${shown}`);

  // ── 左：缩略图槽（没有封面 —— 本地文件抽首帧要 ffmpeg，见 #962 第五节）──
  const thumb = document.createElement("span");
  thumb.className = "lg-video-thumb";
  thumb.setAttribute("data-provider", "file");

  const play = document.createElement("span");
  play.className = "lg-video-play";
  play.setAttribute("aria-hidden", "true");
  play.textContent = "▶";
  thumb.appendChild(play);
  cover.appendChild(thumb);

  // ── 右：文字列 ────────────────────────────────────────────
  const body = document.createElement("span");
  body.className = "lg-video-body";

  const titleEl = document.createElement("span");
  titleEl.className = "lg-video-title";
  titleEl.textContent = shown;
  body.appendChild(titleEl);

  /**
   * ⚠️ 现在就写全，**不留空**：副行是这张卡唯一的「这是什么」线索
   * （没有站方 API 可问）。`本地视频 · MP4`。
   */
  const metaLine = document.createElement("span");
  metaLine.className = "lg-video-meta";
  metaLine.textContent = `${ref.kind === "local" ? labels.local : labels.remote} · ${ref.ext.toUpperCase()}`;
  body.appendChild(metaLine);

  cover.appendChild(body);
  card.appendChild(cover);

  /**
   * 退路：**用系统播放器打开**。
   *
   * 这条不是装饰 —— 它是「webview 解不了这个文件」时的唯一出路（mov / HEVC /
   * 损坏文件）。走 `attachLinkClick` 的 `openWithDefault`（同一个 root 的委托）。
   */
  const open = document.createElement("a");
  open.className = "lg-video-open";
  open.href = ref.original;
  open.textContent = labels.openFile;
  // 本地路径是绝对路径，`download` / `target` 在 webview 里都不该生效——
  // 点击会被 `attachLinkClick` 拦走（`kind: "path"` ⇒ `openWithDefault`）
  card.appendChild(open);

  return card;
}
