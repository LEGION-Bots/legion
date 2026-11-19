/**
 * ⭐ **超链点击 ⇒ 系统 open**（气泡 / 笔记侧用）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么需要这个文件（2026-10-31 实测）
 * ══════════════════════════════════════════════════════════════
 * 在这个文件出现之前，前端**没有任何 `<a>` 点击拦截器**。后果是：
 *
 * | md 里写的 | 原来点击会发生什么 |
 * |---|---|
 * | `[x](https://google.com)` | 主 webview **真的导航走**，聊天界面被顶掉 |
 * | `[x](bench/a.md)`（相对路径） | 导航到 `http://localhost:5173/bench/a.md`，拿 404，界面同样没了 |
 *
 * 也就是说：legion 自己渲染出来的链接，**点一下就把自己的工作台弄丢**。
 * 而 `![]()`（附件卡片）那条路反而能打开（走 `openWithDefault`）——
 * 于是「哪种语法能打开文件」变成了一条要靠记忆的歪知识。
 *
 * ⇒ 现在统一：**所有 `<a href>` 点击都拦下来，交给系统 open**。
 *   判据：同一个界面里，链接的行为只有一种。
 *
 * ══════════════════════════════════════════════════════════════
 * 两个必须记住的坑
 * ══════════════════════════════════════════════════════════════
 *
 * **① 必须 `decodeURIComponent`。**
 *    marked 会把 href 里的中文 percent-encode（实测：`报告.md` →
 *    `%E6%8A%A5%E5%91%8A.md`）。不解码就丢给 Rust 的 `Path::new().exists()`，
 *    它会判「文件不存在」——**而文件其实存在**，这是一个会让人查半天的假错误。
 *
 * **② 必须先 `preventDefault` 再分类。**
 *    顺序反了的话，任何一个没被分类到的 case 都会漏成「浏览器默认导航」，
 *    也就是又回到「界面被顶掉」。**拦是默认动作，放行才是特例。**
 */

/** 链接点击后该往哪儿去 */
export type LinkTargetKind =
  /** 页内锚点 `#xxx` —— **不拦**，保留浏览器自身的跳转 */
  | "anchor"
  /** 带安全 scheme 的外部链接（http/https/mailto…）—— 交给系统 open_url */
  | "url"
  /** 本地文件绝对路径（或由 `file://` 转换而来）—— 交给 open_path */
  | "path"
  /**
   * 相对路径 —— **会失败**，但仍然交给 open。
   *
   * 为什么明知失败还往下走：它按 **legion 进程的 cwd**（`crates/legion-webui`）
   * 解析，不是按 agent 的家目录，所以基本必然找不到。保留走 open 是为了
   * 「只有一条代码路径」；失败会由 Rust 侧明确报出来，调用方再补一句人话
   * 解释原因（见 `MarkdownBody.svelte` 里的 `linkRelative` 提示）。
   */
  | "relative"
  /** 空的 / 被安全过滤拿掉的 —— 什么都不做 */
  | "empty";

export interface LinkTarget {
  kind: LinkTargetKind;
  /** 交给 `openWithDefault` 的值（`anchor` / `empty` 时是原文） */
  target: string;
}

/**
 * 放行的 URL scheme。
 *
 * ⚠️ 这跟 `render-bubble.ts` 的 `isSafeHref` 是**两道闸**，不是重复：
 * 那边挡的是「危险的 href 别进 DOM」（XSS），这边挡的是「别把它交给系统 open」。
 * 上游万一有漏洞，这里还有一层。
 */
const SAFE_SCHEMES = new Set(["http", "https", "mailto"]);

/**
 * 把 `asset://localhost/<encoded path>` **还原成本地绝对路径**。
 *
 * ## 为什么需要它（2026-10-31，我修图片显示时带出来的回归）
 *
 * `render-bubble` 为了让图片能显示，把 `src` 从
 * `/Users/x/a.png` 转成了 `asset://localhost/%2FUsers%2Fx%2Fa.png`。
 *
 * 但 `SAFE_SCHEMES` 只认 `http/https/mailto` —— `asset` 不在里面
 * ⇒ 判成 `empty` ⇒ **点了没反应**。
 *
 * 换句话说：**修好显示，顺手把点击弄坏了**。而这个 bug 特别隐蔽，
 * 因为「图片显示出来了」看起来就是"改对了"，没人会再点一下试试。
 *
 * ## 格式（Rust 源码 `webview/mod.rs::convert_file_src` 确认，不是猜的）
 *
 * ```text
 * macOS / Linux : asset://localhost/<percent-encoded 绝对路径>
 * Windows       : http://asset.localhost/<...>
 * ```
 *
 * 整个路径都被 encode（包括 `/`）⇒ 还原 = 取 pathname、去掉前导 `/`、
 * `decodeURIComponent` **一次**。
 *
 * ⚠️ 不是 asset 协议的原样返回 —— 幂等、无副作用。
 */
export function assetSrcToLocalPath(src: string): string {
  const isAsset =
    src.startsWith("asset://") || src.startsWith("http://asset.localhost/");
  if (!isAsset) return src;

  try {
    const u = new URL(src);
    // pathname 形如 `/%2FUsers%2F...` —— 前导 `/` 是 URL 语法加的，不属于路径
    return decodeURIComponent(u.pathname.replace(/^\//, ""));
  } catch {
    // ⚠️ 解析失败原样返回：宁可走「打开失败」的明确路径，
    //    也不要在这里抛异常（抛了整个点击链路就断了）。
    return src;
  }
}

/**
 * 有 scheme 的样子：`http:` / `mailto:` / `file:`。
 *
 * ⚠️ **这条正则也会匹配 Windows 盘符** —— `C:\x` 里 `C` 符合 `[a-z]`，
 * `[a-z0-9+.-]*` 是「零个或多个」所以 `C` 单独就够。
 * ⇒ 盘符必须**在 scheme 判断之前**先认出来（见 `classifyLinkHref` 的第 ⓪ 步）。
 */
const URL_SCHEME = /^([a-z][a-z0-9+.-]*):/i;

/** Windows 盘符路径：`C:\x` / `C:/x` */
const WINDOWS_DRIVE = /^[a-zA-Z]:[\\/]/;

/**
 * `decodeURIComponent` 的安全版。
 *
 * 裸 `%`（比如文件名里真有 `100%`）会让 `decodeURIComponent` 抛 URIError。
 * 抛出去的话整条点击链路就断了 —— 降级成原串，让后面的 exists 检查去判。
 */
function safeDecode(s: string): string {
  try {
    return decodeURIComponent(s);
  } catch {
    return s;
  }
}

/**
 * `file://` URL → 本地路径。
 *
 * 覆盖三种写法：
 * | 输入 | 输出 |
 * |---|---|
 * | `file:///Users/x/a.md` | `/Users/x/a.md` |
 * | `file://localhost/Users/x/a.md` | `/Users/x/a.md` |
 * | `file:///Users/x/a%20b.md` | `/Users/x/a b.md`（解码） |
 *
 * 解析不出来就返回空串 —— 调用方按 `empty` 处理（什么都不做，别硬开）。
 */
function fileUrlToPath(url: string): string {
  let rest = url.slice("file://".length);
  if (!rest.startsWith("/")) {
    // `file://localhost/...` 或 `file://host/...` ⇒ 去掉 host 段
    const slash = rest.indexOf("/");
    rest = slash === -1 ? "" : rest.slice(slash);
  }
  if (!rest) return "";
  return safeDecode(rest.split(/[?#]/)[0]);
}

/**
 * 判断一个 href 该怎么打开。
 *
 * 抽成**纯函数**（不碰 DOM）的两个理由：
 *  · 能单测 —— 项目里没有 jsdom，测 DOM 事件要额外装依赖
 *  · 判据集中在一处 —— 将来加规则只改这里
 */
export function classifyLinkHref(rawHref: string | null | undefined): LinkTarget {
  const raw = (rawHref ?? "").trim();
  if (!raw) return { kind: "empty", target: "" };

  // ① 页内锚点：交给浏览器（拦了的话目录跳转就废了）
  if (raw.startsWith("#")) return { kind: "anchor", target: raw };

  // ⓪ ⚠️ **Windows 盘符必须先判！**
  //
  // `C:\x\a.md` 里的 `C:` 会被 `URL_SCHEME` 匹配成 scheme `"c"`，
  // 不在白名单 ⇒ 落到「②」里被判成 `empty` **直接丢弃**。
  // （原来这行检查写在 ③ 后面，**永远执行不到** —— 2026-10-31 补测试时抓出来的。）
  //
  // ⚠️⚠️ **这里必须解码**（#680，2026-11-19 实测）。
  //
  // marked 会对 href 做 `encodeURI` ⇒ 中文名/空格 全变成 `%E5%B7%A5` / `%20`。
  // 而正斜杠写法 `C:/x` **直接命中本行正则**，一 return 就绕过了下面的解码分支
  // ⇒ target 带着 `%E5%B7%A5` 交给 Rust 的 `Path::exists()` ⇒ 永远是「文件不存在」。
  //
  // #530 那次只修了反斜杠（`C:%5Cx` 盘符匹配不上 → 掉到 ⓪b 分支去解码），
  // 正斜杠这条一直漏着。实测现场（中文报告名，常态）：
  //
  //   md      `[报告](C:/x/工具开销基准-报告-DSH.md)`
  //   href    `C:/x/%E5%B7%A5%E5%85%B7...md`
  //   改前    target 带着编码 → 点下去报「文件不存在」
  //   改后    `C:/x/工具开销基准-报告-DSH.md` → 正常打开
  //
  // 本地路径没有「保留 %XX」的意义（URL 里那个意义是给网络层用的），
  // 所以整串解码是对的。`safeDecode` 对裸 `%` 已经做了降级。
  if (WINDOWS_DRIVE.test(raw)) return { kind: "path", target: safeDecode(raw) };

  // ⓪b ⚠️ **marked 会把 href 做 `encodeURI`** ⇒ `C:\x\a.md` 变成 `C:%5Cx%5Ca.md`（#530 实测）。
  //
  // 盘符正则要求分隔符**紧跟冒号**，而那里现在是 `%` ⇒ 匹配不上
  // ⇒ 会落进 ② 被 scheme `"c"` 判成 `empty`，**点了一下没反应**。
  // （渲染侧 `isSafeHref` 已放行，所以链接在 DOM 里是真的，只是点不动 —— 假绿的一种。）
  //
  // 只解一次码**用来判盘符**；解出来是盘符就用解码值当 target
  // （本地路径没有「保留 %5C」的意义，不解码就还是打不开）。
  // ⚠️ 其它分支一行不动 —— `http://x/a%5Cb` 解码后不是盘符，仍走「URL 不解码」那条。
  const decodedRaw = safeDecode(raw);
  if (decodedRaw !== raw && WINDOWS_DRIVE.test(decodedRaw)) {
    return { kind: "path", target: decodedRaw };
  }

  // ② 带 scheme 的
  const m = URL_SCHEME.exec(raw);
  if (m) {
    const scheme = m[1].toLowerCase();
    if (scheme === "file") {
      const p = fileUrlToPath(raw);
      return p ? { kind: "path", target: p } : { kind: "empty", target: "" };
    }
    if (!SAFE_SCHEMES.has(scheme)) return { kind: "empty", target: "" };
    // ⚠️ URL 不解码 —— `%20` / `%2F` 在 URL 里是有语义的，解开就毁了
    return { kind: "url", target: raw };
  }

  // ③ 绝对路径（解码后判断，因为 `%2F` 解出来可能是 `/`）
  const decoded = safeDecode(raw).split(/[?#]/)[0];
  if (decoded.startsWith("/")) return { kind: "path", target: decoded };

  // ④ 剩下的都是相对路径 —— 大概率打不开，见 LinkTargetKind 的说明
  return { kind: "relative", target: decoded };
}

/**
 * 给容器挂上「点链接 / 点图片 ⇒ 交给系统 open」的事件委托。
 *
 * ## 为什么用事件委托
 *
 * `{@html}` 每次更新都会换掉子树，逐个给 `<a>` 挂监听必然丢（而且流式期间
 * 每帧都换）。挂在容器上只挂一次，新链接自动生效。
 *
 * ## 为什么要一起管 `<img>`（2026-10-31 煊拍板）
 *
 * 改之前，「哪种 md 语法能打开文件」**取决于扩展名**：
 *
 * | 写法 | 渲染成 | 点一下 |
 * |---|---|---|
 * | `[x](a.pdf)` | 附件卡片 | ✅ 打开 |
 * | `![x](a.png)` | `<img>` | ❌ **没反应**（没有任何 handler） |
 *
 * ⇒ 这是一条要靠记忆的歪知识。现在统一：**图片也能点开**
 * （`[]()` 只管打开，`![]()` 既能显示也能打开，行为一致）。
 *
 * ## ⭐ 2026-11-15 又改了一次：图片不再「交给系统看图软件」
 *
 * 上一版把 `<img>` 和 `<a>` 归成同一条路：**都调 `openWithDefault`**。
 * 实际用起来很别扭 —— 想看大图却弹出一个 Windows 照片查看器，
 * 看完还得关两个窗口。
 *
 * ⇒ 图片走**原地放大**（`openImage` 回调 → `$lib/ui/lightbox`），
 * 链接继续走系统 open。两者从此是**两个主人**（见下方“一个事件只有一个主人”）。
 *
 * ## 为什么跳过附件卡片
 *
 * 卡片（`[data-attachment-card]`）有**自己的**点击处理（`attachCardClick`），
 * 而且卡片是 `<span>` 不是 `<a>`，正常情况下不会撞。但卡片将来若嵌进 `<a>`，
 * 这里不跳过就会**同一次点击 open 两次**（两个窗口）。判据：一个事件只有一个主人。
 *
 * ## ⚠️ 一个事件只有一个主人（`<a>` 里套 `<img>` 的情况）
 *
 * `[![alt](a.png)](https://x.com)` 会渲染成 `<a><img></a>`。
 * 此时**优先当链接处理**（外层作者的意图是「点图去这个链接」），
 * 不能既预览图片又 open 链接。
 */

/**
 * 图片点击 → 预览的请求。
 *
 * ⚠️ `src` 和 `localPath` **不是一回事**，别合并成一个字段：
 * · `src` 是**能直接显示**的地址（`asset://` / `data:` / `http(s)://`）
 * · `localPath` 只对本地文件有，用来决定「打开文件 / 打开目录 / 另存为」能不能点
 *
 * 合并的话总有一头是错的：把 `asset://` 当路径传给 Rust（文件不存在），
 * 或者把 `data:` 当路径（根本没有这个文件）。
 */
export type ImagePreviewRequest = {
  src: string;
  localPath: string | null;
  alt: string;
};

/**
 * 从 `<img>` 的 `src` 属性算出预览要的两个字段。
 *
 * 抽成**纯函数**而不是写在点击回调里，理由只有一个：
 * **能单测**。项目里没有 jsdom（不为一条测试加依赖），DOM 那半截靠快通道 + CDP 验。
 *
 * ⚠️ 不返回 `alt` —— 那得从元素上读，属于 DOM 那侧的事。
 */
export function imagePreviewOf(rawAttr: string): {
  src: string;
  localPath: string | null;
} {
  const raw = assetSrcToLocalPath(rawAttr);
  const t = classifyLinkHref(raw);
  return {
    // ⚠️ `src` 用**原始的 `rawAttr`**，不是还原后的 `raw`：
    // 预览要的是“能直接显示”的地址（`asset://` / `data:` / `http(s)://`），
    // 还原成裸路径后浏览器反而加载不了（这是 2026-10-31 那条回归的另一面）。
    src: rawAttr,
    // 只有「本地绝对路径」才给三个按钮；远程 / data / 相对路径都没有可指向的文件
    localPath: t.kind === "path" ? t.target : null,
  };
}

export function attachLinkClick(
  root: HTMLElement,
  open: (t: LinkTarget) => void | Promise<void>,
  /**
   * 图片点击回调。
   *
   * ⚠️ **不传 = 图片回到旧行为**（交给 `open`，即系统看图软件）。
   * 保留这个退化路径是**有意的**：`MarkdownInput` 那边复用了本模块，
   * 输入框里的图是**编辑对象**，点它不该弹预览（跟卡片同一条判据）。
   */
  openImage?: (req: ImagePreviewRequest) => void,
): { dispose: () => void } {
  const onClick = (e: Event) => {
    const target = e.target;
    if (!(target instanceof Element)) return;

    // 附件卡片归 attachCardClick 管
    if (target.closest("[data-attachment-card]")) return;

    // ⚠️ 用 `getAttribute` 而不是 `.href` / `.src`：
    //    那两个都是**浏览器解析后的绝对 URL**（相对路径会被拼上 base URL），
    //    而我们要拿到 md 作者写的原始值，才能判断它到底是相对还是绝对。
    //
    // ① 优先 `<a>`（含 `<a><img></a>` 的嵌套 —— 外层意图是链接）
    const a = target.closest("a[href]");
    // ② 其次 `<img>` —— 但**只有不在 `<a>` 里**才算图片（见上方「一个主人」）
    const imgEl = a ? null : target.closest("img[src]");
    const rawAttr = a
      ? a.getAttribute("href")
      : (imgEl?.getAttribute("src") ?? null);

    if (rawAttr === null) return;

    // ⚠️⚠️ **图片的 `src` 可能已经被转成 `asset://` 了**（为了让图片显示出来）。
    //    先还原成本地路径再分类，否则 `asset` 这个 scheme 不在白名单里
    //    ⇒ 判成 empty ⇒ **点了没反应**（2026-10-31 我自己踩的回归）。
    const raw = assetSrcToLocalPath(rawAttr);

    const t = classifyLinkHref(raw);

    // 页内锚点：放行（唯一不拦的情况）
    if (t.kind === "anchor") return;

    // ⚠️ **先拦，再分类**。反过来就会有 case 漏成默认导航。
    e.preventDefault();

    /**
     * ⭐ 图片：**原地预览**（2026-11-15）。
     *
     * ⚠️ 必须排在 `t.kind === "empty"` **之前**：
     * `data:image/png;base64,...` 这种图 `classifyLinkHref` 会判成 `empty`
     * （`SAFE_SCHEMES` 不认 `data`）—— 对链接来说那个判法是对的（data URL 不能 open），
     * 但对图片来说它**完全可显示**，挡在前面就是“粘贴的图点了没反应”。
     *
     * ⚠️ `src` 用**原始的 `rawAttr`**（不经过 `assetSrcToLocalPath`）：
     * 预览要的是“能直接显示”的地址，而 `asset://` 正是那个形式；
     * 还原成路径后浏览器反而加载不了。
     */
    if (imgEl && openImage) {
      openImage({
        ...imagePreviewOf(rawAttr),
        alt: imgEl.getAttribute("alt") ?? "",
      });
      return;
    }

    // `data:image/png;base64,...` 之类会落到这里 —— 它没有对应文件，不能 open。
    // （`classifyLinkHref` 的 SAFE_SCHEMES 不认 `data`，判成 empty，正合适。）
    if (t.kind === "empty") return;
    void open(t);
  };

  root.addEventListener("click", onClick);
  return { dispose: () => root.removeEventListener("click", onClick) };
}
