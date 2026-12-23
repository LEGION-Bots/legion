/**
 * ⭐ **前端那张表：`viewer id → 组件`**（#918 第 2 步、第 3 步）。
 *
 * ## 为什么要有两张表
 *
 * | | Rust `document/viewers.rs` | 本文件 |
 * |---|---|---|
 * | 知道什么 | 后缀 → viewer id | viewer id → Svelte 组件 + **怎么取数据** |
 * | 不知道什么 | Svelte 组件名 | 后缀映射 |
 *
 * 两张表**只通过 `ViewerId` 这个字符串对接**。这么切是因为：判据必须在
 * Rust 侧（agent 直接调 `show_in()` 不经过前端，判据放前端那条路就是断的），
 * 而组件只能在前端。合在一起要么 Rust 认识 Svelte，要么前端认识后缀 —— 两头都脏。
 *
 * ## 一个 viewer 由四件事说清（第 3 步补的 `load`）
 *
 * | 字段 | 回答什么 | 放错地方的后果 |
 * |---|---|---|
 * | `component` | 谁来画 | — |
 * | `load` | **要读什么**（字节 / 文本 / 标注 / 什么都不读） | 散在 store 里就是一堆 `if (kind === …)` |
 * | `props` | 画的时候给它什么 | 组件自己去猜 ⇒ 同一份数据两种取法 |
 * | `ready` | 数据到位了没 | `false` 不区分「还在读」和「真空白」，用户看到白屏 |
 *
 * ⚠️ 第 3 步之前 `load` **不在表里** —— `store.loadExternal()` 里有一段
 * `if (meta.kind === "markdown") … else …` 的取数分支。那是同一个病的最后一处：
 * 加一档就要去 store 里加一个 `if`。现在它在表里（每档一行）。
 *
 * ## 「加一个格式」要改几处
 *
 * - 已有 viewer 多认一个后缀：**只改 Rust 的 `TABLE` 一行**，这里不动。
 * - 全新 viewer：Rust 加变体（编译器逼你改 `as_str` / `ALL`）+ 这里加一项。
 *   **少改这里的代价是可见的**：`viewerFor()` 返回 `null` ⇒ 走兜底文案，
 *   不是白屏。而且 `viewer-registry.test.ts` 会红。
 *
 * ## ⚠️ 这里**没有**「优先级」和「插件式动态加载」
 *
 * QuickLook 有多候选、有插件优先级，是因为它有第三方插件生态。
 * 我们没有（也不想有 —— 从外部注册 viewer 是纯攻击面）。一个 id 只该有一个答案。
 *
 * ## ⭐ 组件本体是**按需加载**的（#1451，2026-12-23）
 *
 * 这张表的 `component` 存的是 `() => import(...)` —— **loader，不是组件**。
 *
 * 理由：文档 viewer 那几个渲染库加起来 ~5.2MB ——
 * `@aiden0z/pptx-renderer` 1.33MB + `echarts` 1.25MB + `zrender` 0.45MB（pptx 带进来的）、
 * `pdfjs-dist` 1.06MB、`exceljs` 0.95MB、`docx-preview` 0.15MB ——
 * 全是「真打开那一类文件才需要」，以前却全部静态 import 进 `index` 主包
 * （5.99MB / gzip 1.78MB）。改成 loader 之后它们各去各的 chunk，首屏不再下载。
 *
 * 调用方（`DocApp` / `ViewerApp`）`await entry.component()` 拿 `{ default }` ——
 * ⚠️ **别把 `component` 直接当组件渲染**（它现在是函数，会被当成无 props 组件）。
 */
import type { Component } from "svelte";
import type { DocAnnotation, DocInfo, ViewerId } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";
import { t } from "$lib/i18n/index.svelte";
import { toArrayBuffer, toUtf8Text } from "$lib/document/bytes";
import { documentStore } from "$lib/document/store.svelte";

/**
 * ⭐ **一次加载拿回来的东西**。
 *
 * 三格全都是可选的 —— 每档只填自己要的那几格（`unsupported` 一格都不填）。
 * `undefined` 与 `null` 在这里是同一件事（都当「没有」），store 统一 `?? null`。
 */
export type LoadedDoc = {
  /** 原始字节（pdf.js / `<img>` 用） */
  bytes?: ArrayBuffer | null;
  /** 解码好的文本（markdown / 纯文本 / HTML 源码用） */
  text?: string | null;
  /** 文件里的标注（只有 PDF 有） */
  annotations?: DocAnnotation[];
};

/**
 * ⭐ **怎么取数据** —— 由每档自己说清。
 *
 * ⚠️ 它**不碰 store**（只读文件、返回数据），落库由 `store.loadExternal()` 做。
 * 这样这张表是纯的：给定一个路径，回答「要读什么」，不产生副作用。
 */
export type ViewerLoader = (path: string) => Promise<LoadedDoc>;

export type ViewerEntry = {
  /**
   * 渲染它的组件的 **loader**（`() => import("…/XxxView.svelte")`）—— 不是组件本体。
   *
   * ⚠️ 要 `await` 它、取 `.default`（见文件头「组件本体是按需加载的」）。
   *
   * ⚠️ 泛型写 `any` 不写 `never`：`DocViewer` 零 props、`MarkdownView` 要
   * `source`，两者塞进同一张表就只能是 `any`。**props 的约束不在类型上，
   * 在 `props()` 那个函数里**（每档自己说清怎么取）。
   */
  component: () => Promise<{ default: Component<any, any, any> }>;
  /**
   * ⚠️ 组件**自带它自己的工具栏**（pdf 的页码/缩放、txt 的换行开关……），
   * 宿主的工具栏只有「出口」三项（外部打开 / 打开到目录 / 另存为）。
   *
   * 这两层**故意不合并** —— 合并等于先定一份工具栏契约，让每个 viewer 按它
   * 声明控件、宿主统一摆。代价与「真要合并时该怎么做」写在
   * `components/dock/DocApp.svelte` 工具栏那段，改之前先读它。
   */
  /**
   * 要读什么。`null` = **什么都不读**（`unsupported` 档：连字节都不需要）。
   *
   * ⚠️ `null` 和「读回来是空的」是两件事：前者是设计（这档不需要数据），
   * 后者是异常（文件是空的）。store 不会为 `null` 造一个空对象。
   */
  load: ViewerLoader | null;
  /**
   * 组件要的 props —— **懒取**：调用时才读 store。
   *
   * 每个 viewer 要的数据不一样（`MarkdownView` 要 `source`，`DocViewer`
   * 自己从 store 读），所以不搞「统一 props」这种假一致 ——
   * 每档自己说清它是怎么取的。
   *
   * @param docked **在右栏里渲染**（`true`）还是**整页独占**（`false`）。
   *   同一个组件两种宿主：`DocViewer` 在右栏里必须是普通块级元素，
   *   在外部窗口里是全屏覆盖层。不给它这一格，它就只能猜 ——
   *   猜错的表现是「右栏里那份 PDF 盖住了整个应用」。
   *
   * @param path **这一份原件的路径**（多开后它不再是个全局单例，
   *   由当前 tab 给）。`unsupported` 档要它才能给「用系统程序打开」。
   *   ⚠️ 不给默认值：默认成空串的话，那个按钮会拿着 `""` 去调 IPC，
   *   报错又报得莫名其妙。
   */
  props: (docked: boolean, path: string) => Record<string, unknown>;
  /**
   * 数据到位了没。`false` ⇒ 这一档先显示「加载中…」，**不渲染组件**。
   *
   * 为什么要它：`DocViewer` 在 `bytes === null` 时会画一个空画布，
   * 用户看到的是白屏而不是「在加载」。`ready` 把「还没到」和「到了但很空白」
   * 分开 —— 前者是 loading，后者才是真空白。
   */
  ready: () => boolean;
};

/**
 * ⭐ **md 相对路径的参照系**（2026-12-03）。
 *
 * 传的是**原件**路径：`show_embedded` 对 md 不开副本（`editing: None`），
 * 所以 `path` 就是用户那个文件本身，它的目录也是图片真正所在的那个目录。
 *
 * ⚠️ 两个宿主都走这一格：右栏 `DocApp` 传 `doc.path`，外部窗口
 *    `ViewerApp` 传 URL 里的 `file`（`http-adapter` 那边 `encodeURIComponent`
 *    过的，`URLSearchParams.get` 会自己解回来）—— 两边拿到的都是**已解码的绝对路径**。
 *
 * ⚠️ 只切尾巴，不判存在性、不 canonicalize：这里不是文件系统，
 *    路径写成什么样是上面给的样子，`resolveDocSrc` 会按它拼。
 */
function dirOf(p: string): string {
  const i = Math.max(p.lastIndexOf("/"), p.lastIndexOf("\\"));
  return i > 0 ? p.slice(0, i) : "";
}

/** 读字节（pdf / image 两档要原始字节）。形状归一走 `toArrayBuffer`，别在这里再判一次。 */
async function readBytes(path: string): Promise<ArrayBuffer> {
  return toArrayBuffer(await ipc.call("readDocFile", { path }));
}

/** 读字节 + 解成 UTF-8 文本（markdown / 纯文本 / HTML 源码共用）。 */
async function readText(path: string): Promise<string> {
  return toUtf8Text(await ipc.call("readDocFile", { path }));
}

/**
 * 已经接上的档 —— **六档全接**（#918 第 3 步）。
 *
 * ⚠️ **没接的档不在这里，在 [`PENDING_VIEWERS`]** —— 两处都不许漏（测试钉着）。
 * 不写 `Record<ViewerId, ...>` 是故意的：写全了就得给没接的档硬凑一个组件，
 * 那是假实现；而 `Partial` + `PENDING` 是「明确的未完成」。
 */
export const VIEWERS: Partial<Record<ViewerId, ViewerEntry>> = {
  sandboxedHtml: {
    component: () => import("$lib/components/HtmlReportView.svelte"),
    // HTML 要的是**源码**（塞 srcdoc），不是字节
    load: async (path) => ({ text: await readText(path) }),
    // `title` 给 iframe 的 `title` 属性（无障碍/调试都看它）
    props: () => ({
      html: documentStore.text ?? "",
      title: documentStore.info?.name ?? "",
    }),
    ready: () => documentStore.text !== null,
  },
  pdf: {
    component: () => import("$lib/components/DocViewer.svelte"),
    // ⭐ 唯一读标注的一档：写入会**改文件**（改的是副本，见 `show_inline`）
    load: async (path) => {
      const bytes = await readBytes(path);
      // ⚠️ 空文件在这里报：pdf.js 拿到 0 字节只会画一页空白，用户以为坏了
      if (bytes.byteLength === 0) throw new Error(t().docViewer.emptyFile);
      const annotations = await ipc.call("readDocAnnotations", { path });
      return { bytes, annotations };
    },
    props: (docked) => ({ variant: docked ? "docked" : "overlay" }),
    ready: () => documentStore.visible,
  },
  markdown: {
    component: () => import("$lib/components/MarkdownView.svelte"),
    load: async (path) => ({ text: await readText(path) }),
    // markdown 两种宿主长得一样（都是流式文本），不吃 `docked`
    //
    // ⚠️ `baseDir` 是第二项参数的第一项消费者 —— md 里的相对路径图片靠它才有解。
    //    不给的话（旧行为）`![](img/a.png)` 会被当 http 相对路径去请求 origin ⇒ 404
    //    ⇒ 显示成「失效」chip，而文件其实好好地在旁边。
    props: (_docked, path) => ({
      source: documentStore.text ?? "",
      baseDir: dirOf(path),
    }),
    ready: () => documentStore.text !== null,
  },
  image: {
    component: () => import("$lib/components/ImageView.svelte"),
    // 只要字节 —— `<img>` 自己会解码，我们不解
    load: async (path) => ({ bytes: await readBytes(path) }),
    // ⭐ 2026-12-16：`path` / `docked` 给 lightbox 用（点击放大后那三个动作走 ipc，
    //    外部窗口没有 ipc 端点 ⇒ 按 docked 闸门）
    props: (docked, path) => ({
      bytes: documentStore.bytes,
      name: documentStore.info?.name ?? "",
      path,
      docked,
    }),
    ready: () => documentStore.bytes !== null,
  },
  /**
   * ⭐ **视频 / 音频交付产物**（2026-12-16）—— 复用气泡里的视频卡 / 音频卡。
   *
   * ⚠️ `load: null` 是**故意不读字节**：视频几百 MB，读进 `ArrayBuffer` 再转 blob
   * 是白占内存。`<video src>` / `<audio src>` 直接拿 `assetUrl(path)` 流式取，
   * 跟 `video-file.ts` 里那条同一条判据。
   */
  video: {
    component: () => import("$lib/components/MediaView.svelte"),
    load: null,
    props: (_docked, path) => ({
      path,
      name: documentStore.info?.name ?? "",
      media: "video" as const,
    }),
    ready: () => true,
  },
  audio: {
    component: () => import("$lib/components/MediaView.svelte"),
    load: null,
    props: (_docked, path) => ({
      path,
      name: documentStore.info?.name ?? "",
      media: "audio" as const,
    }),
    ready: () => true,
  },
  /**
   * ⭐ **3D 模型**（2026-12-19，issue #1616）—— three.js 渲染 `.glb`。
   *
   * 读字节（跟 pdf / docx 一样——`GLTFLoader.parseAsync` 吃 ArrayBuffer；
   * GLB 是单文件容器，不靠外部资源）。空文件在这里报，别让 three 抛一个
   * 看不懂的解析错（同 docx / pptx）。
   *
   * `path` / `docked` 是失败降级用的：解析不了时换 `UnsupportedView`（同 docx）。
   */
  model: {
    component: () => import("$lib/components/ModelView.svelte"),
    load: async (path) => {
      const bytes = await readBytes(path);
      // ⚠️ 空文件在这里报：three 拿到 0 字节只会抛一句看不懂的解析错
      if (bytes.byteLength === 0) throw new Error(t().docViewer.emptyFile);
      return { bytes };
    },
    props: (docked, path) => ({ bytes: documentStore.bytes, path, docked }),
    ready: () => documentStore.bytes !== null,
  },
  plainText: {
    component: () => import("$lib/components/PlainTextView.svelte"),
    load: async (path) => ({ text: await readText(path) }),
    props: () => ({ text: documentStore.text ?? "" }),
    ready: () => documentStore.text !== null,
  },
  /**
   * ⭐ **Word 文档**（2026-11-28，#1022）—— `docx-preview` 在右栏渲染成 DOM。
   *
   * 跟 `pdf` 要的都是字节，但**不读标注**：docx 是只读的，我们不写它。
   * （pdf 之所以要副本 + 标注，是因为它能标；docx 没有这个能力，也不该假装有。）
   *
   * ⚠️ 白纸黑字、分页只认显式分页符 —— 两条都有实测撑着的设计理由，
   * 写在 `DocxView.svelte` 文件头，改之前先读。
   */
  docx: {
    component: () => import("$lib/components/DocxView.svelte"),
    load: async (path) => {
      const bytes = await readBytes(path);
      // ⚠️ 空文件在这里报：docx-preview 拿到 0 字节只会抛一个 JSZip 的内部错误，
      //    用户看到的是一串 zip 术语，而不是「这个文件是空的」。
      if (bytes.byteLength === 0) throw new Error(t().docViewer.emptyFile);
      return { bytes };
    },
    /**
     * `path` 要传下去：渲染失败时降级用的 `UnsupportedView` 靠它给
     * 「用系统程序打开」。`docked` 同理（外部窗口没有那个 IPC）。
     */
    props: (docked, path) => ({ bytes: documentStore.bytes, path, docked }),
    ready: () => documentStore.bytes !== null,
  },
  /**
   * ⭐ **PowerPoint**（2026-11-28，#1173）—— `@aiden0z/pptx-renderer` 渲染成 DOM。
   *
   * 跟 `docx` 一样只读、不读标注。跟 `pdf` 一样有「页」的概念，但区别在于
   * pptx 的页是**容器自带**的（一个 slide 文件一页），不需要伪造分页。
   *
   * ⚠️ 库失败时会**静默少页**（登记 6 解析 4）或**把坏页渲染成白纸** ——
   * 对账在 `PptxView` 里做，判据在 `pptx-audit.ts`。改之前先读那两个文件头。
   */
  pptx: {
    component: () => import("$lib/components/PptxView.svelte"),
    load: async (path) => {
      const bytes = await readBytes(path);
      // ⚠️ 空文件在这里报：走到 zip 解析只会抛一个 JSZip 内部错误，
      //    用户看到的是一串 zip 术语，而不是「这个文件是空的」。
      if (bytes.byteLength === 0) throw new Error(t().docViewer.emptyFile);
      return { bytes };
    },
    // `path` / `docked` 都是降级用：整份读不出来时换成 `UnsupportedView`，
    // 它靠 `path` 给「用系统程序打开」，`docked` 决定要不要给那个按钮
    props: (docked, path) => ({ bytes: documentStore.bytes, path, docked }),
    ready: () => documentStore.bytes !== null,
  },
  /**
   * ⭐ **Excel 表格**（2026-11-28，#1172）—— `exceljs` 读成**网格**。
   *
   * ⚠️ 跟 docx / pptx 的根区别：**它不进纸面外壳**。表格没有「页」这个概念，
   * 硬套纸张分页得到的是「打印分页预览」，跟屏幕上看的表格没关系（#1172 定案）。
   * 所以这一档**不用** `--doc-surface` 和 `page-fit.ts` —— 那是设计，不是漏做。
   *
   * 跟 `docx` / `pptx` 一样只读、不读标注。判据（列宽 / 合并 / 截断）在
   * `xlsx-grid.ts`，单元格文本在 `xlsx-cell.ts`，都有单测。
   */
  xlsx: {
    component: () => import("$lib/components/XlsxView.svelte"),
    load: async (path) => {
      const bytes = await readBytes(path);
      // ⚠️ 空文件在这里报：走到 zip 解析只会抛一个 JSZip 内部错误，
      //    用户看到的是一串 zip 术语，而不是「这个文件是空的」。
      if (bytes.byteLength === 0) throw new Error(t().docViewer.emptyFile);
      return { bytes };
    },
    // `path` / `docked` 是降级用：整份读不出来时换成 `UnsupportedView`
    props: (docked, path) => ({ bytes: documentStore.bytes, path, docked }),
    ready: () => documentStore.bytes !== null,
  },
  /**
   * ⭐ **源码 / 配置**（2026-11-28）—— 行号 + 语法着色 + 不折行。
   *
   * ⚠️ 跟 `plainText` 的实际区别只有两层，别合并：
   * `plainText` 给**日志 / 纯文本**（该折行、没有行号 —— 日志折行才好读），
   * `code` 给**按行组织的源码**（折行就毁了缩进与对齐，行号又比折行重要）。
   *
   * `path` 要传下去：语言由**后缀**算（`$lib/code/hljs` 的 `languageOfPath`），
   * 组件不二次判 kind。
   */
  code: {
    component: () => import("$lib/components/CodeView.svelte"),
    load: async (path) => ({ text: await readText(path) }),
    props: (_docked, path) => ({ text: documentStore.text ?? "", path }),
    ready: () => documentStore.text !== null,
  },
  unsupported: {
    component: () => import("$lib/components/UnsupportedView.svelte"),
    // ⭐ **什么都不读**：这档不展示内容，只说真话 + 给一个出口。
    //    读一份 docx 进来既画不出来，又白占内存。
    load: null,
    // `docked` 决定要不要给按钮：外部窗口走 HTTP，没有 `openWithDefault` 这个 IPC
    props: (docked, path) => ({ docked, path }),
    ready: () => true,
  },
};

/**
 * 这轮**还没接**的档，每一项都得说清为什么（否则删掉这行也没人知道缘由）。
 *
 * ⚠️ 往这里加一项 = 「明确地不做」，不是「忘了」。删掉一项 = 得先在 `VIEWERS` 里接上。
 *
 * ## 2026-11-25：六档全接完了，这里是空的
 *
 * 空数组是**结论**，不是忘了写（#918 第 3 步：`image` / `plainText` /
 * `unsupported` / `sandboxedHtml` 四档一次补齐）。
 *
 * ⚠️ 这个机制**留着**：下一个新 viewer（docx？视频？）先落这里，
 * 意味着「明确地这轮不做」；`viewer-registry.test.ts` 会钉住
 * 「要么接了、要么在这里」，不会有第三种状态。
 */
export const PENDING_VIEWERS: readonly ViewerId[] = [];

/**
 * 这份文档交给谁渲染。`null` = 这张表里还没有这一档。
 *
 * ⚠️ `null` **不代表「这份文件看不了」** —— 它代表「我们还没给它接组件」。
 * 两件事在用户眼里可能一样（都是没内容），但对开发者是两件事：
 * 前者该补代码，后者该显示「看不了」。
 *
 * ⚠️ 2026-11-25 之后 `null` 只在**表出问题**时才可能返回（六档全接了）。
 * 所以 `DocApp` / `ViewerApp` 里那个兜底分支是「契约漂了的告示牌」，
 * 不是正常路径。真跑进去说明 `VIEWER_IDS` 加了一项却没接 —— 测试会先红。
 */
export function viewerFor(id: ViewerId): ViewerEntry | null {
  return VIEWERS[id] ?? null;
}

/** 这一份的元信息归哪个 viewer（`null` = 表里没有）。 */
export function entryForInfo(info: DocInfo | null): ViewerEntry | null {
  return info ? viewerFor(info.kind) : null;
}
