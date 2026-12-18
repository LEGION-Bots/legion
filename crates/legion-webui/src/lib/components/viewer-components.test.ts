/**
 * ⭐ **viewer 组件的渲染断言**（#918 第 3 步接的几档）。
 *
 * ## 为什么用 `svelte/server` 的 `render`
 *
 * 走的是**真的组件编译产物**，`body` 就是浏览器里会拿到的 HTML ——
 * 测「表里有这一项」证明不了「画出来是对的」（`b0bbb7f` 那次数据层全绿、
 * 界面上一个 tab 都没有）。
 *
 * ## ⚠️ 这里**测不到**的东西（别假装覆盖了）
 *
 * - **点击**：SSR 没有 DOM 事件。「点『用系统程序打开』真调了 `openWithDefault`」
 *   只有真机（或有 DOM 的测试环境）能验 —— 这里钉的是「按钮**该出现时**出现、
 *   不该出现时**不出现**」，出现之后的接线靠真机。
 * - **`ImageView` 的 `<img>`**：它靠 `$effect` 造 `blob:` URL，而 **SSR 不跑
 *   `$effect`** ⇒ 这里写断言只会得到一条永远绿的假绿。那一档的判据是真机截图
 *   （PR 里贴），不是这个文件。
 * - **iframe 里真渲染**：`srcdoc` 的**内容**是能断言的（下面第三条），
 *   但 Chromium 拿它渲出来什么样、选区桥能不能来回，只有真浏览器能验。
 */
import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 dock.test.ts）
import { readFileSync } from "node:fs";
import { render } from "svelte/server";
import { t } from "$lib/i18n/index.svelte";
import { BRIDGE_MARKER } from "$lib/document/html";
import { TEXT_RENDER_LIMIT } from "$lib/document/text-view";
import HtmlReportView from "./HtmlReportView.svelte";
import MediaView from "./MediaView.svelte";
import ModelView from "./ModelView.svelte";
import PlainTextView from "./PlainTextView.svelte";
import UnsupportedView from "./UnsupportedView.svelte";

describe("UnsupportedView —— 「看不了」页 + 出口按钮", () => {
  const path = "/Users/x/合同.docx";

  it("右栏（docked）⇒ 只给「用系统程序打开」一个按钮", () => {
    /**
     * ⚠️ 2026-11-25 从「两个都在」改的：宿主的工具栏已经统一了三个出口
     * （外部打开 / 打开到目录 / 另存为），页面里再放一个「在文件夹里显示」
     * 就是同一屏两个一样的按钮。
     *
     * 「用系统程序打开」**必须留** —— 工具栏里没有它，而它是这一档唯一的出路。
     */
    const out = render(UnsupportedView, { props: { docked: true, path } }).body;
    expect(out).toContain('data-testid="unsupported-open-with-system"');
    expect(out).not.toContain('data-testid="unsupported-reveal"');
  });

  it("⭐ 外部窗口（docked = false）⇒ **一个按钮都不给**", () => {
    /**
     * 那条路走的是 `http-adapter`，`openWithDefault` / `revealInFolder`
     * **根本没有 HTTP 端点**（调了就是 throw）。给人一个「点了报错」的按钮，
     * 比不给他 —— 他会以为 legion 坏了。
     *
     * ⚠️ 负向验证：把组件的 `{#if docked && path}` 改成 `{#if path}`，这条必红。
     */
    const out = render(UnsupportedView, { props: { docked: false, path } }).body;
    expect(out).not.toContain('data-testid="unsupported-open-with-system"');
    expect(out).not.toContain('data-testid="unsupported-reveal"');
  });

  it("两种宿主都**说真话**（文案 + 文件名），不是白屏", () => {
    for (const docked of [true, false]) {
      const out = render(UnsupportedView, { props: { docked, path } }).body;
      expect(out).toContain(t().viewer.unsupported);
      // 文件名要露出来 —— 用户得知道看不了的是哪一份
      expect(out).toContain("合同.docx");
    }
  });

  it("没给路径时不画文件名（不显示一个空标题）", () => {
    const out = render(UnsupportedView, { props: { docked: true, path: "" } }).body;
    expect(out).not.toContain("<p class=\"name\"");
    // 空路径也不给按钮（点了没目标）
    expect(out).not.toContain('data-testid="unsupported-open-with-system"');
  });
});

describe("PlainTextView —— `<pre>` + 截断要说出来", () => {
  it("小文件：原文进 `<pre>`，不出现截断提示", () => {
    const out = render(PlainTextView, { props: { text: "第一行\n第二行" } }).body;
    expect(out).toContain('data-testid="plain-text-view"');
    expect(out).toContain("第一行");
    expect(out).not.toContain('data-testid="plain-text-truncated"');
  });

  it("⭐ 超上限：出现截断提示（静默截断会让用户以为文件就这么点）", () => {
    const big = "x".repeat(TEXT_RENDER_LIMIT + 10);
    const out = render(PlainTextView, { props: { text: big } }).body;
    expect(out).toContain('data-testid="plain-text-truncated"');
  });

  it("⭐ 正好等于上限：**不**提示（边界是 `>`）", () => {
    const exact = "x".repeat(TEXT_RENDER_LIMIT);
    const out = render(PlainTextView, { props: { text: exact } }).body;
    expect(out).not.toContain('data-testid="plain-text-truncated"');
  });
});

describe("HtmlReportView —— 沙箱 iframe + 选区桥", () => {
  it("iframe 的 `srcdoc` 里带着桥脚本（不然划词永远上不来）", () => {
    const out = render(HtmlReportView, {
      props: { html: "<h1>报告</h1>", title: "报告.html" },
    }).body;
    expect(out).toContain("<iframe");
    expect(out).toContain(BRIDGE_MARKER);
  });

  it("⭐ 红哨兵：iframe 的 sandbox **不许**含 allow-same-origin", () => {
    /**
     * 跟 `html.test.ts` 那条同一判据，但这里断言的是**真渲染出来的属性** ——
     * 常量对、组件没把常量用上也白搭（把 `sandbox={DOC_IFRAME_SANDBOX}` 写死成
     * 一个更宽的字符串，那条常量测试照样绿）。
     */
    const out = render(HtmlReportView, { props: { html: "<p>x</p>", title: "" } }).body;
    const m = out.match(/sandbox="([^"]*)"/);
    expect(m, "没渲染出 sandbox 属性").not.toBeNull();
    expect(m![1]).not.toContain("allow-same-origin");
    expect(m![1]).toContain("allow-scripts");
  });

  it("`title` 落到 iframe 的 `title` 上（无障碍/调试都靠它）", () => {
    const out = render(HtmlReportView, {
      props: { html: "<p>x</p>", title: "月报.html" },
    }).body;
    expect(out).toContain('title="月报.html"');
  });
});

/**
 * ⭐⭐ **右栏形态（`docked`）跟外部窗口（`overlay`）不是同一份 UI**（2026-11-25 装修）。
 *
 * ## 这一组钉的是「哪些东西只该出现在宽的那个形态里」
 *
 * 三条都是真机上量出来的毛病，修法都是「docked 时不渲染」：
 *
 * | 东西 | 不这么做的后果（实测） |
 * |---|---|
 * | 文件名 + `legion_show` badge | 右栏 40px 内出现两次文件名（宿主 bar 一次 + viewer header 一次） |
 * | 「关掉文档」✕ | 右栏点它 ⇒ 永远停在「读取中…」（`documentStore.close()` 清了 store 但没清 `docApp.path`） |
 * | 标注面板占列 | 622px 里 aside 固定 300px ⇒ PDF 只剩 **322px** |
 *
 * ## ⚠️ 为什么是文本级断言而不是渲染断言
 *
 * `DocViewer` 依赖 pdf.js（`documentStore.bytes` 到位才渲染），SSR 里跑不起来，
 * 而它至今零测试 —— 补一层真渲染是另一件事（要 mock pdfjs）。
 *
 * 所以这里钉的是**模板里的那一道闸门在不在**，粒度刻意最小：
 * 不断言行号、不断言格式，**删掉那道 `{#if !docked}` 一定红**。
 * 真正的观感由真机截图验（PR 里贴了两组对比）。
 */
/** ⚠️ 用 `import.meta.url` 相对定位，不用 `process.cwd()`（CI 里踩过）。 */
const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/**
 * 剥掉注释再断言 —— **必须**。
 *
 * 这个仓的注释很厚，而且大段复述代码（`DocViewer.svelte` 里就写着
 * `612 * scale`、`documentStore.close()`、「关掉文档」这些字样）。
 * 不剥的话「注入后必须红」的断言会**命中注释**而永远绿 —— 自己骗自己。
 */
const stripComments = (src: string) =>
  src
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

const docViewerSrc = stripComments(read("../../lib/components/DocViewer.svelte"));

/**
 * ⭐⭐ **右栏工具栏**（2026-11-25，煊给的规格）。
 *
 * > 最上面是工具栏：外部打开 / 打开到目录 / 另存为，这里属于所有 viewer 类型都有的，
 * > viewer 容器内部则是每个 viewer 自己的业务逻辑。
 *
 * ## ⚠️ 判据用**计数**，不是「源码里有没有这个字符串」
 *
 * 这个文件以前栽过：只查 `{#if !docked}` 在不在，而它有三处 ⇒ 摘掉一处照样绿。
 * 这里三个 testid 各应**恰好出现一次** —— 删掉任意一颗按钮，对应那条一定红。
 *
 * ## 这里测不到什么
 *
 * 「点了之后真弹保存框 / 真开浏览器」只有真机（或快通道里看 mock 的 console）。
 * 这里钉的是「按钮还在不在、文件名会不会又跑回来」。
 */
const docAppSrc = stripComments(read("../../lib/components/dock/DocApp.svelte"));

describe("DocApp 的工具栏（装修）", () => {
  it("前提：源码真的读到了（否则下面全是假绿）", () => {
    expect(docAppSrc.length).toBeGreaterThan(5_000);
    expect(docAppSrc).toContain('data-testid="doc-app-bar"');
  });

  it("⭐ 三个「出口」各一颗，一颗都不能少", () => {
    for (const id of ["doc-app-open-with-default", "doc-app-reveal", "doc-app-save-as"]) {
      const n = docAppSrc.split(`data-testid="${id}"`).length - 1;
      expect(n, `工具栏里 ${id} 应恰好 1 处`).toBe(1);
    }
  });

  /**
   * ⭐ **那颗按钮用的是系统默认程序，不是我们自己的浏览器**（2026-11-27）。
   *
   * 用户当初提的原话：「左上角的浏览器打开改成 外部工具打开（直接用 open 系统
   * 默认的工具就可以了），不要用我们的浏览器了」。
   *
   * 判据是**字符串字面量不存在**，不是「注释里提到了旧名」——
   * `docAppSrc` 是 `stripComments` 之后的，所以解释历史的注释不会让这条假红。
   * 反过来！只看 `toContain("openWithDefault")` 的话，两个 IPC 都调一遍也照样
   * 绿 —— 必须同时断言旧的那条消失了。
   */
  it("⭐ 「用系统程序打开」调 `openWithDefault`，不再调 `openInBrowser`", () => {
    expect(docAppSrc).toContain('"openWithDefault"');
    expect(docAppSrc, "不该再走我们的浏览器（那是 `show_external`，md/pdf 还由我们的 viewer 渲染）")
      .not.toContain('"openInBrowser"');
  });

  it("⭐ 文件名**不在**工具栏里（tab 上已经有了，一屏两次就是重复）", () => {
    /**
     * `{fileName}` 现在只该出现在 `saveFileAs` 的参数里（那个形态是
     * `{ src: loadedPath, fileName }`，不含花括号包裹），
     * 一旦有人在模板里把它渲染出来，这条就红。
     */
    const rendered = docAppSrc.split("{fileName}").length - 1;
    expect(rendered, "{fileName} 不该在模板里被渲染").toBe(0);
  });

  it("⭐ 「另存为」走 `saveFileAs`（`fs::copy`），不是把字节编成 base64 过 IPC", () => {
    expect(docAppSrc).toContain('"saveFileAs"');
    expect(docAppSrc).not.toContain('"saveBytesAs"');
    // ⚠️ 存原件，不是 PDF 的标注副本
    expect(docAppSrc).toContain("src: loadedPath");
  });
});

/**
 * ⭐⭐ **DocApp 的空白页**（2026-11-26 重画）。
 *
 * 煊的截图：顶栏一行「还没打开文档 + 打开…」、下面一行灰字「点上面的『打开…』」、
 * 中间一个按钮 —— **同一个动作说了四遍**，而真正的按钮在画面正中偏下。
 *
 * 现在：没有文件时顶栏整条不画，只在画面中央说一次。
 *
 * ⚠️ 判据必须是**位置 / 计数**。只查「源码里有没有 `doc-app-empty`」的话，
 *    把顶栏那道 `{#if loadedPath}` 摘掉照样绿（旧文案那两个 testid 还在文件里）。
 */
describe("DocApp 的空白页（装修）", () => {
  it("前提：源码真的读到了（否则下面全是假绿）", () => {
    expect(docAppSrc.length).toBeGreaterThan(5_000);
    expect(docAppSrc).toContain('data-testid="doc-app-empty"');
  });

  it("⭐⭐ 没有文件时**整条顶栏不画**（`{#if loadedPath}` 必须正好在 bar 前面）", () => {
    const barAt = docAppSrc.indexOf('data-testid="doc-app-bar"');
    expect(barAt, "找不到顶栏").toBeGreaterThan(-1);
    const ifAt = docAppSrc.lastIndexOf("{#if", barAt);
    expect(ifAt, "顶栏前面必须有闸门").toBeGreaterThan(-1);
    // 位置判据：最近的那道闸门必须是 `{#if loadedPath}`，别的条件都不算
    expect(docAppSrc.slice(ifAt, ifAt + "{#if loadedPath}".length)).toBe("{#if loadedPath}");
  });

  it("⭐ 空态只有一个入口（`doc-app-open` 恰好一颗，且在空态块里）", () => {
    const n = docAppSrc.split('data-testid="doc-app-open"').length - 1;
    expect(n, "「打开文档」按钮应恰好 1 处").toBe(1);
    const emptyAt = docAppSrc.indexOf('data-testid="doc-app-empty"');
    const openAt = docAppSrc.indexOf('data-testid="doc-app-open"');
    expect(openAt, "按钮必须在空态块之后（= 在它里面）").toBeGreaterThan(emptyAt);
  });

  it("⭐ 空态的文案不许再指路（「点上面的…」那类话）", () => {
    // 顶栏已经没了，还写着「点上面的打开」就是指向一个不存在的东西
    const zh = read("../../lib/i18n/messages/zh.ts");
    expect(zh).not.toContain("点上面的「打开…」");
  });
});

describe("DocViewer 的 docked 形态闸门（装修）", () => {
  it("前提：源码真的读到了（否则下面全是假绿）", () => {
    expect(docViewerSrc.length).toBeGreaterThan(5_000);
    expect(docViewerSrc).toContain("docviewer");
  });

  it("⭐ 文件名与 badge 被 `{#if !docked}` 包住（右栏不重复显示）", () => {
    /**
     * ⚠️ **不能用「源码里有没有 `{#if !docked}`」当判据。**
     *
     * 这个文件里有**三处** `{#if !docked}`（文件名 / ✕ / 面板说明）。
     * 只查字符串的话，把文件名那道闸门摘掉，另外两处还在 ⇒ 断言**照样绿**。
     * 我第一次就是这么写的，负向验证当场抓出来（RC=0，没红）。
     *
     * ⇒ 判据改成**位置**：文件名前面最近的一个闸门必须是 `{#if !docked}`。
     */
    const guardCovers = (needle: string): boolean => {
      const idx = docViewerSrc.indexOf(needle);
      if (idx < 0) return false;
      const before = docViewerSrc.slice(0, idx);
      return before.lastIndexOf("{#if !docked}") > before.lastIndexOf("{/if}");
    };

    expect(docViewerSrc).toContain("{#if !docked}"); // 前提：闸门存在
    expect(guardCovers('<span class="name"'), "文件名不在 `{#if !docked}` 里").toBe(true);
    expect(
      guardCovers('<span class="badge">legion_show</span>'),
      "来源 badge 不在 `{#if !docked}` 里",
    ).toBe(true);
  });

  it("⭐ 右栏不给「关掉文档」的 ✕（点了会永远卡在「读取中…」）", () => {
    /**
     * 判据：`documentStore.close()` 那个按钮必须在 `{#if !docked}` 里。
     * 这条如果丢了，用户点一下右栏就废了 —— 而**没有任何测试会报错**，
     * 因为 store 的行为是对的（它确实关了），错的是「右栏没有 tab 可关」这件事。
     */
    const m = docViewerSrc.match(/onclick=\{\(\) => documentStore\.close\(\)\}/);
    expect(m, "找不到 close 按钮").not.toBeNull();
    // 它前面最近的一个闸门必须是 `!docked`
    const idx = docViewerSrc.indexOf("onclick={() => documentStore.close()}");
    const before = docViewerSrc.slice(0, idx);
    const lastGuard = before.lastIndexOf("{#if !docked}");
    const lastEnd = before.lastIndexOf("{/if}");
    expect(
      lastGuard > lastEnd,
      "close 按钮不在 `{#if !docked}` 里 —— 右栏会出现第二个关闭按钮，且点了会卡死",
    ).toBe(true);
  });

  it("⭐ 右栏里标注面板是浮层（不占列，不挤 PDF）", () => {
    expect(docViewerSrc).toContain(".docviewer.docked aside");
    // `position: absolute` 是把 300px 从列里拿出来变成浮层的那一句
    const block = docViewerSrc.slice(docViewerSrc.indexOf(".docviewer.docked aside"));
    expect(block.slice(0, 200)).toContain("position: absolute");
    // 落点靠 `.body` 当包含块 —— 少了它浮层会盖住 header
    expect(docViewerSrc).toContain(".docviewer.docked .body");
  });

  it("⭐ 右栏里标注面板**默认收起**（收起才拿得回那 300px）", () => {
    expect(docViewerSrc).toContain("$state(untrack(() => !docked))");
  });

  it("⭐ 自动 fit 的判据在纯函数里，且**跟得住容器宽变化**", () => {
    /**
     * 「算过一次就立旗」的写法有两个洞（都在真机上撞到）：
     * 一次没赶上布局 ⇒ 永远不 fit；窗口拉窄 ⇒ 不重新 fit。
     * ⇒ 判据必须是「用户手动缩放过吗」，不能是「算过没」。
     */
    expect(docViewerSrc).toContain("shouldAutoFit(");
    expect(docViewerSrc).not.toContain("fittedOnce");
    // 手动缩放要把旗子立起来，否则用户调完下一秒又被 fit 按回去
    expect(docViewerSrc).toContain("userZoomed = true");
  });

  it("⭐ 右栏里不做「fit 到容器」以外的缩放（初始 scale 走纯函数）", () => {
    // 判据搬去 `document/page-fit.ts` 了，组件里只该是转调
    expect(docViewerSrc).toContain("fitPageScale(");
    // 负向：硬编码的纸张尺寸不许回来（那是 page-fit 的常量的事）
    expect(docViewerSrc).not.toContain("612 * scale");
    expect(docViewerSrc).not.toContain("792 * scale");
  });
});

/**
 * ⭐ **视频 / 音频交付产物 viewer**（2026-12-16）—— `MediaView` 复用气泡里那两张卡。
 *
 * ⚠️ SSR 只能验「点之前」那一张卡：点一下才铺开 `<video>` / `<audio>`（懒加载，
 * 同 `video-file.ts`）。点击后的播放、错误降级由真机 / 快通道验。
 */
describe("MediaView —— 视频卡 / 音频卡（交付产物）", () => {
  it("⭐ 卡片是 shadcn `<Button>` 基元，不是裸 `<button>`（CI 裸元素闸门 GATES_BLOCKING=1 打回过）", () => {
    // ⚠️ 2026-12-16：第一版写的裸 `<button class="lg-video-cover">`，本地 check:tokens
    //    是报告模式（exit 0）假绿，CI 带 GATES_BLOCKING=1 直接红。这里是那条闸门的
    //    前端侧双保险（同 chat-dock-toggle.test.ts）。判据要剥注释 —— 注释里提到了 `<button>`。
    const p = stripComments(readFileSync(new URL("./MediaView.svelte", import.meta.url), "utf8"));
    expect(p).toContain("<Button");
    expect(p, "卡片用了裸 <button>，应用 shadcn Button 基元").not.toMatch(/<button[\s>]/);
  });

  it("视频：先出可点横卡（标题 + 「本地视频 · MP4」），**还没建** `<video>`", () => {
    const out = render(MediaView, {
      props: { path: "/tmp/演示录屏.mp4", name: "演示录屏.mp4", media: "video" },
    }).body;
    expect(out).toContain('data-testid="media-view"');
    expect(out).toContain('data-media="video"');
    expect(out).toContain("演示录屏.mp4");
    expect(out).toContain(`${t().video.local} · MP4`);
    // ⚠️ 点之前不许建媒体元素（字节一帧不读）
    expect(out).not.toContain("<video");
    expect(out).not.toContain("<audio");
  });

  it("音频：副行是「本地音频 · WAV」（不能写成本地视频）", () => {
    const out = render(MediaView, {
      props: { path: "/tmp/语音交付.wav", name: "语音交付.wav", media: "audio" },
    }).body;
    expect(out).toContain('data-media="audio"');
    expect(out).toContain(`${t().audio.local} · WAV`);
    expect(out).not.toContain(t().video.local);
    expect(out).not.toContain("<video");
    expect(out).not.toContain("<audio");
  });

  it("没给 name 时从路径取文件名（不画一个空标题）", () => {
    const out = render(MediaView, {
      props: { path: "C:\\\\x\\\\录屏.mp4", name: "", media: "video" },
    }).body;
    expect(out).toContain("录屏.mp4");
  });
});

/**
 * ⭐ **图片 viewer 点一下进 lightbox**（2026-12-16）。
 *
 * `ImageView` 的 `<img>` 靠 `$effect` 造 `blob:` URL（SSR 不跑 `$effect`）⇒
 * 这里只能钉**接线**：真调了 `openImageLightbox`、动作按钮只在 `docked` 时给。
 */
describe("ImageView —— 点图弹 lightbox（2026-12-16）", () => {
  const src = readFileSync(new URL("./ImageView.svelte", import.meta.url), "utf8");

  it("前提：源码真读到了", () => {
    expect(src.length).toBeGreaterThan(1_000);
    expect(src).toContain("image-view");
  });

  it("⭐ 点了调 `openImageLightbox(`，且包图的是一颗 `<Button>` 基元（键盘也能开）", () => {
    const p = stripComments(src);
    expect(p).toContain("openImageLightbox(");
    expect(p).toContain("onclick={zoom}");
    // 不许裸 `<button>`（CI 裸元素闸门 GATES_BLOCKING=1）
    expect(p).toContain("<Button");
    expect(p, "包图用了裸 <button>，应用 shadcn Button 基元").not.toMatch(/<button[\s>]/);
    // `<img role="button">` 会被 svelte a11y 检查拦（非交互元素不允许拿交互角色）
    expect(p).not.toContain('role="button"');
  });

  it("⭐ 三个动作只在 `docked`（右栏）时给 —— 外部窗口调 ipc 会 throw", () => {
    expect(src).toContain("const canAct = docked && !!path;");
    expect(src).toContain("localPath: canAct ? path : null");
  });
});

/**
 * ⭐ **3D 模型 viewer**（`model` 档，2026-12-19，issue #1616）。
 *
 * ⚠️ SSR 只能验外壳：three 在 `$effect` 里动态 import，SSR 不跑 `$effect`。
 * 渲染本身（网格 / 坐标轴 / 光照 / 旋转缩放）由快通道截图验。
 */
describe("ModelView —— 3D 模型（`.glb`）", () => {
  const src = readFileSync(new URL("./ModelView.svelte", import.meta.url), "utf8");

  it("前提：源码真读到了", () => {
    expect(src.length).toBeGreaterThan(1_000);
    expect(src).toContain("model-view");
  });

  it("⭐ 工具条是 shadcn `<Button>` 基元，不是裸 `<button>`（裸元素闸门）", () => {
    const p = stripComments(src);
    expect(p).toContain("<Button");
    expect(p, "工具条用了裸 <button>，应用 shadcn Button 基元").not.toMatch(/<button[\s>]/);
  });

  it("SSR 外壳：舞台 + 三个工具条按钮（网格 / 坐标轴 / 重置视角）+ 加载中文案", () => {
    const out = render(ModelView, {
      props: { bytes: new ArrayBuffer(8), path: "/tmp/模型.glb", docked: true },
    }).body;
    expect(out).toContain('data-testid="model-view"');
    expect(out).toContain('data-testid="model-toggle-grid"');
    expect(out).toContain('data-testid="model-toggle-axes"');
    expect(out).toContain('data-testid="model-reset-view"');
    expect(out).toContain(t().modelViewer.grid);
    expect(out).toContain(t().modelViewer.axes);
    expect(out).toContain(t().modelViewer.resetView);
    expect(out).toContain(t().modelViewer.loading);
  });

  it("⭐ three 是动态 import 的 —— 不打开 3D 模型就不加载它（静态 import 会把它拖进主包）", () => {
    const p = stripComments(src);
    expect(p).toMatch(/import\(\s*"\$lib\/document\/model-scene"\s*\)/);
    // 静态 `import { mountModelScene } from ...` 不许回来（那是另一条路径，会胖一圈）
    expect(p).not.toMatch(/^import\s+\{[^}]*mountModelScene/m);
  });
});
