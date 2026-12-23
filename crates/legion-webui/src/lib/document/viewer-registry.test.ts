/**
 * ⭐ **`VIEWERS` 表的两条闸门**（#918 第 2 步）。
 *
 * ## 这个文件回答两个问题
 *
 * 1. **前端的 id 字面量跟 Rust 的 `as_str()` 是不是还一致？**
 *    两边各写一份字符串，必然有一天漂 —— 而漂了之后的表现是
 *    `VIEWERS[kind]` 拿到 `undefined` ⇒ 默默走兜底，**不报错、不崩**。
 * 2. **每加一个 id，是不是有人明确决定过它怎么办？**
 *    「接了」（进 `VIEWERS`）或者「这轮不接」（进 `PENDING_VIEWERS`），
 *    不许两边都没有。
 *
 * ## ⚠️ 判据是文本级的，粒度刻意最小
 *
 * 它不断言行号、不断言格式 —— 改格式不会误红，**删掉一项一定红**。
 * 真正的渲染对不对，不归这里管（那是 Svelte 组件自己的测试和真机）。
 *
 * ## ⚠️ 必须 `stripComments`
 *
 * 这个仓的注释很厚，`viewers.rs` 的模块注释里就写着 `"sandboxedHtml"` 这类字样
 * （举例子）。不剔注释，从注释里抽出来的「id」会把真实结果淹掉。
 */
import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 `bubble-css.test.ts`）
import { readFileSync } from "node:fs";
import { VIEWER_IDS } from "$lib/ipc/contract";
import { PENDING_VIEWERS, VIEWERS, viewerFor } from "./viewer-registry";

/** ⚠️ 用 `import.meta.url` 相对定位，不用 `process.cwd()`（CI 里踩过） */
const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** 剔注释（块 + 行）—— 见文件头「为什么必须剔」 */
const stripComments = (src: string) =>
  src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

const rustSrc = stripComments(read("../../../../legion-core/src/document/viewers.rs"));

/**
 * 从 Rust 的 `ViewerId::as_str` 里抽出所有 id 字面量。
 *
 * 形状是 `Self::SandboxedHtml => "sandboxedHtml",` —— 整个文件里
 * **只有 `as_str` 一处**是「`Self::X => "字符串"`」这种形态
 * （其余 match 都返回结构体字段或数字）。
 */
function rustViewerIds(): string[] {
  return [...rustSrc.matchAll(/Self::\w+\s*=>\s*"([A-Za-z]+)"/g)].map((m) => m[1]);
}

describe("viewer 注册表：前后端 id 对账（#918 第 2 步）", () => {
  it("前提：Rust 源真的读到了（否则下面全是假绿）", () => {
    expect(rustSrc.length).toBeGreaterThan(5_000);
    expect(rustSrc).toContain("pub const fn as_str");
  });

  it("前提：真从 Rust 里抽出了 id（不是空数组对空数组）", () => {
    const ids = rustViewerIds();
    /**
     * ⚠️ 下界而不是写死数字（2026-11-28 改）。
     *
     * 原来这里是 `toBe(6)`。加 `code` 档时它红了 —— 红得对（它确实在提醒「契约变了」），
     * 但它要守的是「**抽出来的不是空壳**」，不是「永远只有六档」。
     * 真正的契约钉在下面那条 `VIEWER_IDS` 对比上（一个字面量不多不少），
     * 所以这里写死数字只会变成「加一档就要改两处」的重复事实源。
     */
    expect(ids.length).toBeGreaterThanOrEqual(6);
    expect(ids).toContain("sandboxedHtml");
  });

  it("⭐ 前端的 `VIEWER_IDS` 跟 Rust `as_str()` **一个不多一个不少**", () => {
    expect([...VIEWER_IDS].sort()).toEqual(rustViewerIds().sort());
  });

  it("⭐ 每个 id 要么接了、要么明确「这轮不接」—— 不许两边都没有", () => {
    const wired = Object.keys(VIEWERS);
    const pending = [...PENDING_VIEWERS];
    const covered = [...wired, ...pending].sort();
    expect(covered).toEqual([...VIEWER_IDS].sort());
  });

  it("同一个 id 不许既接了又标成 pending（矛盾的两份事实）", () => {
    const wired = new Set(Object.keys(VIEWERS));
    for (const id of PENDING_VIEWERS) {
      expect(wired.has(id), `${id} 两边都有`).toBe(false);
    }
  });

  it("`viewerFor` 对没接的档返回 null（**不是**「这份文件看不了」）", () => {
    for (const id of PENDING_VIEWERS) {
      expect(viewerFor(id), `${id} 还没接，不该返回组件`).toBeNull();
    }
  });

  it("`viewerFor` 对已接的档返回 loader + 取数函数 + ready", () => {
    for (const id of Object.keys(VIEWERS) as (keyof typeof VIEWERS)[]) {
      const entry = viewerFor(id);
      expect(entry, `${id} 接了却查不到`).not.toBeNull();
      expect(typeof entry!.component).toBe("function");
      expect(typeof entry!.props).toBe("function");
      expect(typeof entry!.ready).toBe("function");
    }
  });

  it("⭐ `component` 必须是**懒加载 loader**（#1451）—— 静态 import 不许回来", () => {
    /**
     * 这条钉的是 2026-12-23 的拆包改法：原来 `component: DocViewer` 静态 import，
     * 把 pdfjs / pptx-renderer / echarts / exceljs 全拖进了主包（~5.2MB）。
     *
     * ⚠️ 判据是文本级（同本文件其他几条）：真去 `await entry.component()` 会在
     *    vitest 里把整棵组件树（含 `.svelte` 的 style 块）拉进来，
     *    `@tailwindcss/vite` 转 style 时会报 CssSyntaxError（实测）——
     *    拆包效果的硬证据在 `npm run build` 的输出（主包 5.99MB → ~1MB）。
     */
    const src = stripComments(read("./viewer-registry.ts"));
    // 1) 静态 import 任何一个 viewer 组件 = 又把它的库拖回主包
    expect(
      [...src.matchAll(/^\s*import\s+\w+\s+from\s+"\$lib\/components\/[A-Z]\w+\.svelte"/gm)],
    ).toEqual([]);
    // 2) 表里每条 `component` 都是 `() => import("$lib/components/X.svelte")`
    const loaders = [
      ...src.matchAll(/^\s*component:\s*\(\)\s*=>\s*import\("\$lib\/components\/([A-Z]\w+)\.svelte"\),?\s*$/gm),
    ];
    expect(loaders.length, "VIEWERS 里的 component 不是 loader 写法（或正则失效）").toBe(
      Object.keys(VIEWERS).length,
    );
  });
});

/**
 * ⭐ **接线断言**：`ViewerApp` 真的走注册表了。
 *
 * ## 为什么要单独钉
 *
 * 上面那些测试证明「表是对的」，**证明不了「有人在用这张表」**。
 * 这个仓踩过两次（`#730` 删掉 `log_to_file` 七条测试全绿；
 * `652c649` 退回纯文本没有任何东西变红）：函数在、测试绿、没人调。
 *
 * 判据是文本级的，粒度刻意最小：不断言行号、不断言格式。
 */
const viewerAppSrc = stripComments(
  read("../../ViewerApp.svelte"),
);

describe("ViewerApp 的接线（#918 第 2 步）", () => {
  it("前提：源码真的读到了（否则下面全是假绿）", () => {
    expect(viewerAppSrc.length).toBeGreaterThan(500);
    expect(viewerAppSrc).toContain("viewer-root");
  });

  it("⭐ 真的查了注册表 —— `viewerFor(` 一删就红", () => {
    expect(viewerAppSrc).toContain("viewerFor(");
  });

  it("⭐ 不再自己判 kind 字符串（硬编码分支不许回来）", () => {
    /**
     * 原来这里是 `{:else if documentStore.info?.kind === "md"}`。
     * 它回来就意味着「同一件事的第二份判据」回来了 —— 而且它**不会报错**，
     * Rust 那边改个值它就静默错配（这正是本 PR 要治的病）。
     */
    expect(viewerAppSrc).not.toContain('[?].kind === "md"');
    expect(viewerAppSrc).not.toContain("kind === \"md\"");
  });

  it("⭐ 渲染的是查出来的组件，不是写死的某个组件", () => {
    expect(viewerAppSrc).toContain("<ViewerComp");
  });
});

/**
 * ⭐ **第 3 步的闸门**：六档全接、每档说清了「要读什么」（#918 第 3 步）。
 *
 * ## 为什么 `load` 值得单独钉
 *
 * 它是**唯一**决定「这一档要读文件吗、读成字节还是文本」的地方。
 * 它散回 store 里（`if (kind === "markdown") … else …`）就是原来那个病：
 * 加一档要改两处，忘一处就是静默错 ——
 * 拿字节去 `TextDecoder` 解码、或者拿文本去喂 pdf.js，**都不报错**。
 */
describe("viewer 注册表：六档全接 + 取数函数（#918 第 3 步）", () => {
  it("⭐ `PENDING_VIEWERS` 是空的 —— 六档全接完了", () => {
    /**
     * 这条断言不是形式主义：空数组会让下面几条 `for (const id of PENDING)`
     * **一条都不跑**（vacuous pass）。所以「必须为空」本身要钉一下，
     * 否则以后谁往 PENDING 里加一项，另外几条照样绿 —— 那才是假绿。
     *
     * ⚠️ 机制没删：下一个新 viewer 先落 PENDING（= 明确地这轮不做）。
     */
    expect([...PENDING_VIEWERS]).toEqual([]);
  });

  it("⭐ `VIEWERS` 覆盖 `VIEWER_IDS` 全集（少一档就是某个格式没人画）", () => {
    expect(Object.keys(VIEWERS).sort()).toEqual([...VIEWER_IDS].sort());
  });

  it("⭐ 每档都说清了「要读什么」：函数，或**明确的 null**", () => {
    for (const id of Object.keys(VIEWERS) as (keyof typeof VIEWERS)[]) {
      const entry = viewerFor(id)!;
      // `undefined` = 忘了写这一格（TypeScript 的 optional 会放过它）
      expect(entry.load === undefined, `${id} 的 load 是 undefined`).toBe(false);
      expect(["function", "object"], `${id} 的 load 既不是函数也不是 null`).toContain(
        typeof entry.load,
      );
    }
  });

  it("⭐ 要读文件的档一定要给 `load`；不读的只有三档：`unsupported` + 音视频（交给媒体元素流式取）", () => {
    /**
     * ⚠️ 2026-12-16 从「只有 `unsupported`」扩成了三档：
     *
     * | 档 | 不读的理由 |
     * |---|---|
     * | `unsupported` | 看不了 —— 读了也是白读 |
     * | `video` / `audio` | **故意不读字节**：几百 MB 读进 ArrayBuffer 再转 blob 白占内存；
     *    `<video src>` / `<audio src>` 直接拿 `assetUrl(path)` 流式取（同 `video-file.ts`） |
     *
     * ⚠️ 还是用**全集比较**：再多出第四档不读的，这里会红。
     */
    const noRead = (Object.keys(VIEWERS) as (keyof typeof VIEWERS)[]).filter(
      (id) => viewerFor(id)!.load === null,
    );
    expect(noRead.sort()).toEqual(["audio", "unsupported", "video"]);
  });

  it("音视频两档：props 把原件路径与 media 都传下去（组件不自己猜）", () => {
    expect(VIEWERS.video!.props(true, "C:\\x\\录屏.mp4")).toMatchObject({
      path: "C:\\x\\录屏.mp4",
      media: "video",
    });
    expect(VIEWERS.audio!.props(true, "C:\\x\\录音.wav")).toMatchObject({
      path: "C:\\x\\录音.wav",
      media: "audio",
    });
    // 音视频不走字节流 ⇒ ready() 不依赖 bytes（恒 true，打开即渲染卡片）
    expect(VIEWERS.video!.ready()).toBe(true);
    expect(VIEWERS.audio!.ready()).toBe(true);
  });

  it("model 档：读字节（GLTFLoader 吃 ArrayBuffer），props 把原件路径与 docked 传下去", () => {
    // 2026-12-19（issue #1616）：跟 pdf / docx 一样走 `load` 读字节，
    // 不是 `load: null`（那三档只有 unsupported / video / audio）。
    expect(typeof VIEWERS.model!.load).toBe("function");
    expect(VIEWERS.model!.props(true, "/tmp/模型.glb")).toMatchObject({
      path: "/tmp/模型.glb",
      docked: true,
    });
    expect(VIEWERS.model!.props(false, "/tmp/模型.glb")).toMatchObject({ docked: false });
  });

  it("`props()` 两种宿主都调得通（docked / 整页）", () => {
    // ⚠️ 第二个参数是**这一份的路径**（2026-11-25 多开时才加的）：
    //    `unsupported` 档要给「用系统程序打开」的按钮，得知道是哪份。
    //    传一个真路径而不是空串 —— 空串会让那条「不该拿空串去调 IPC」的
    //    负向判据在表这一层就绿了，测不到。
    for (const id of Object.keys(VIEWERS) as (keyof typeof VIEWERS)[]) {
      const entry = viewerFor(id)!;
      expect(() => entry.props(true, "/tmp/x.pdf"), `${id} docked 时 props 抛了`).not.toThrow();
      expect(() => entry.props(false, "/tmp/x.pdf"), `${id} 整页时 props 抛了`).not.toThrow();
    }
  });

  it("`unsupported` 的 props 把路径原样传下去（空串 = 调用方没给）", () => {
    const p = viewerFor("unsupported")!.props(true, "/tmp/合同.docx");
    expect(p).toMatchObject({ docked: true, path: "/tmp/合同.docx" });
  });
});

/**
 * ⭐ **`DocApp` 的接线**：右栏那个宿主**只查表**，不自己判格式。
 *
 * ## 为什么必须钉住这个
 *
 * #918 之前 `DocApp` 里有 `{#if kind === "sandboxedHtml"}` —— 也就是说
 * HTML 走一条 `if`、其余查表，**两种路由并存**。并存期间 `sandboxedHtml`
 * 一直没能进表（因为它被 `if` 拦在前面）。这类「半张表」比「没有表」更难发现：
 * 加一个格式，你在表里加了一行，界面上却什么都没变。
 *
 * 判据是文本级的，粒度刻意最小：不断言行号、不断言格式。
 */
const docAppSrc = stripComments(read("../components/dock/DocApp.svelte"));

describe("DocApp 的接线（#918 第 3 步）", () => {
  it("前提：源码真的读到了（否则下面全是假绿）", () => {
    expect(docAppSrc.length).toBeGreaterThan(500);
    expect(docAppSrc).toContain("dock-doc-app");
  });

  it("⭐ 真的查了注册表 —— `viewerFor(` 一删就红", () => {
    expect(docAppSrc).toContain("viewerFor(");
  });

  it("⭐ 不再自己判 `kind` 字符串（`if` 回来了就红）", () => {
    expect(docAppSrc).not.toContain('=== "sandboxedHtml"');
    expect(docAppSrc).not.toContain('=== "markdown"');
    expect(docAppSrc).not.toContain('=== "pdf"');
  });

  it("⭐ 不再自己读文件 —— 取数只走表里的 `load`", () => {
    // `ipc.call("docInfo")` 是允许的（宿主必须知道是哪一档）；
    // `readDocFile` 不许 —— 那是各 viewer 的事，散在这里就是第 N 处判据。
    expect(docAppSrc).not.toContain("readDocFile");
    expect(docAppSrc).not.toContain("readDocAnnotations");
  });
});

/**
 * ⭐ **md 的相对路径图片靠 `baseDir` 才有解**（2026-12-03，PR #1357）。
 *
 * ## 为什么钉在这里而不是在 `doc-path.test.ts`
 *
 * 那个文件钉的是**拼法**（`resolveDocSrc` 纯函数）。
 * “拼法对”和“有人把目录真的递下去了”是两件事 —— 前一节那个病（半张表）
 * 就是“函数早就写好了，没人接”。所以指到**表里**：`props()` 返回的东西
 * 里到底有没有 `baseDir`，且它必须来自**传进来的 path**。
 *
 * ⚠️ 注意 `path` 是**原件**：md 走 `show_embedded` 不开副本（`editing: None`），
 * 所以它的目录就是图片真正所在的那个目录。拿副本路径去算就会全错。
 */
describe("markdown 档把原件目录当 baseDir 传下去（#1357）", () => {
  it("⭐ `props(docked, path)` 里的 baseDir = path 的目录", () => {
    const p = VIEWERS.markdown!.props(true, "C:\\doc\\sub\\a.md");
    expect(p.baseDir).toBe("C:\\doc\\sub");
  });

  it("POSIX 同形（分隔符处理不分平台）", () => {
    const p = VIEWERS.markdown!.props(false, "/doc/a.md");
    expect(p.baseDir).toBe("/doc");
  });
});
