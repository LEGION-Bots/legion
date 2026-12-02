/**
 * ⭐ **文档阅读器（`MarkdownView`）的接线闸门** —— #910 发现 3 的回归测试。
 *
 * ══════════════════════════════════════════════════════════════
 * 这个 bug 是什么（一句话）
 * ══════════════════════════════════════════════════════════════
 * 同一个 md，在聊天气泡里能出代码着色和图解，在文档阅读器里是**裸 `marked`**。
 * er 在 Windows 真机上量到的就是这条：报告页里 `svg` 数量 = 0。
 *
 * 根因不是「少写了功能」，是**两套渲染器**：渲染函数早就有（`renderBubbleMarkdown`，
 * 带 hljs / mermaid 占位 / 两道安全闸），文档那边没接 —— 因为它被当成「另一个渲染面」。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 这个文件测的是**接线**，不是渲染逻辑
 * ══════════════════════════════════════════════════════════════
 * 渲染逻辑已经被 `render-bubble.test.ts`（几十条纯函数）和 `mermaid-figure.test.ts`
 * 盖住了。这里只回答一个问题：**`MarkdownView.svelte` 到底有没有用它。**
 *
 * 为什么需要这一层（不是我多疑，是这个仓踩过两次）：
 * · `9336a0b` 修过「用户气泡不渲染 markdown」，`652c649` 又退回纯文本，
 *   **中间没有任何东西变红** —— 因为测试测的是渲染器本身，不是「谁在调它」。
 * · `#730` 里把 `self.log_to_file(...)` 删掉，7 条 Rust 测试全绿（函数还在，只是没人调）。
 *
 * ⚠️ 判据是**文本级**的，粒度刻意最小：不断言行号、不断言格式。
 *    格式改动不会误红，删掉调用一定红。
 *
 * ⚠️ 必须 `stripComments`：这个仓的 JSDoc 很厚，注释里就写着 `marked.parse`
 *    （「原来是裸 `marked.parse`」）—— 不剔注释，那条负向断言会**假红**。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 `bubble-css.test.ts`）
import { readFileSync } from "node:fs";

/**
 * ⚠️ 用 `import.meta.url` 相对定位，不用 `process.cwd()`：
 *    vitest 的 cwd 在不同 runner 上不一定是包根（CI 里踩过）。
 */
const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** 剔注释（块注释 + 行注释）—— 见文件头「为什么必须剔」 */
const stripComments = (src: string) =>
  src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

const viewSrc = stripComments(read("./MarkdownView.svelte"));

describe("MarkdownView 用的是同一个渲染器（#910 发现 3）", () => {
  it("前提：源码真的读到了（否则下面几条全是假绿）", () => {
    expect(viewSrc.length).toBeGreaterThan(1_000);
    // 一个只有这个文件才有的锚点
    expect(viewSrc).toContain("md md-doc");
  });

  it("⭐ 走 `renderBubbleMarkdown(`，**不再**自己调 `marked.parse(`", () => {
    expect(viewSrc).toContain("renderBubbleMarkdown(");
    /**
     * ⚠️ 负向那半才是这次的重点：`marked.parse(` 一回来，文档就又是
     * 「另一套渲染」—— 而且不报错、不崩，只是少着色少图。
     */
    expect(viewSrc).not.toContain("marked.parse(");
    expect(viewSrc).not.toContain('from "marked"');
  });

  it("⭐ `askButtons: false` —— 文档里不出选项按钮", () => {
    /**
     * 这里没有输入框：`[选项](legion://ask)` 渲染成按钮的话，
     * 点下去什么也不会发生。判据：**不做「看着能点、点了没反应」的控件**。
     */
    expect(viewSrc).toContain("askButtons: false");
  });
});

describe("文档阅读器的 DOM 增强接上了", () => {
  it("图解：`attachMermaidFigures(` + 共用文案装配", () => {
    expect(viewSrc).toContain("attachMermaidFigures(");
    // 文案必须走共用那一份，不许在这里内联一份（否则加 i18n 键时必然漏一边）
    expect(viewSrc).toContain("mermaidFigureLabels()");
  });

  it("⭐ 附件卡片：`attachFileCards(node, false)` —— 接上但**不可点**", () => {
    /**
     * 两个错法都得挡：
     * · 不接 ⇒ `[data-file-card]` 占位渲染成**空 span**，文件名整个消失
     * · 接成 `true` ⇒ 卡片看着能点，而这页是 http 环境、没有 ipc ⇒ 点了没反应
     */
    expect(viewSrc).toContain("attachFileCards(node, false)");
  });

  it("图片失效占位接上了（否则绝对路径的图只剩一个破图图标）", () => {
    expect(viewSrc).toContain("attachImageFallback(");
  });

  it("⭐⭐ 不许接要 ipc 的增强（这个页面会 throw，不是「大概能用」）", () => {
    /**
     * `ViewerApp` 走 `http-adapter`，绝大部分命令**没有 HTTP 端点**，
     * `ipc.call` 直接抛 `外部 viewer 不支持 "xxx"`。
     * 所以链接点击 / 卡片点击 / 灯箱这三样都不该挂。
     */
    expect(viewSrc).not.toContain("attachLinkClick(");
    expect(viewSrc).not.toContain("attachCardClick(");
    /**
     * ⭐ #1285：`attachPathCards` 也要 `ipc`（`pathsExist`）—— 同上，不能挂。
     *
     * 不挂的后果是：文档里的 `[x](/abs/a.pdf)` **保持普通链接**，不会变成卡片。
     * 这是有意的取舍：一个不报错但点不动的卡片（“看着能点，没反应”）
     * 比一条普通链接差。
     */
    expect(viewSrc).not.toContain("attachPathCards(");
    expect(viewSrc).not.toContain("ipc.call(");
    expect(viewSrc).not.toContain('from "$lib/ipc"');
  });
});

describe("hljs 着色在三个面上都生效（bubble.css）", () => {
  /**
   * ⚠️ 必须走 `node:fs`：`import css from "*.css?raw"` 在本项目的
   *    tailwind vite 插件下**返回空串**（四种写法都踩过，详见 `bubble-css.test.ts`）。
   */
  const css = readFileSync(new URL("../markdown/bubble.css", import.meta.url), "utf8");

  it("前提：CSS 真的读到了", () => {
    expect(css.length).toBeGreaterThan(10_000);
  });

  /**
   * ⭐ 三个面共用同一份着色规则：聊天气泡、md 阅读器、代码视图。
   *
   * ⚠️ 2026-11-28 加第三面（`.code-view`）：代码视图是「从 md 代码块里长出来的」
   * 一档，配色必须跟 md 里那段一模一样 —— 用户左栏看 md、右栏看 `legion_show`
   * 打开的同一份 `.rs`，两个颜色不一致就是错。
   *
   * 断言写**完整选择器字面量**：只查 `.md-doc` 在不在的话，`CodeView` 那半漏了
   * 也不会红（而漏了的表现是「代码视图里全是黑白」，不报错）。
   */
  it("⭐ 着色规则覆盖 `.md-doc`（文档阅读器）和 `.code-view`（代码视图）", () => {
    expect(css).toContain(":is(.md-body, .md-doc, .code-view) .hljs-keyword");
  });

  it("⭐ 负向：不许留只覆盖 `.md-body` 的 hljs 规则（改一半＝文档里全是黑白）", () => {
    expect(css).not.toContain(".md-body .hljs-");
  });
});

describe("文档阅读器能滚动 + 字号跟聊天同源（2026-11-26）", () => {
  /**
   * ⭐ 这一层为什么必须存在（不是多疑）：
   *
   * 六档 viewer 里 `PlainTextView` / `ImageView` / `DocViewer` 都有自己的滚动容器，
   * html 靠 iframe 自己滚 —— **markdown 曾经是唯一没接的那一档**，症状是
   * 「右栏里报告滚不动」（煊实测）。根因不是容器塌了，是缺一层 `overflow: auto`：
   * 量出来 `article` 自己长到 8357px、`.stage` `overflow: visible`、
   * `.docapp` `overflow: hidden` ⇒ 多出来的被剪掉，祖先链上没有一个能滚。
   *
   * ⚠️ 判据是**规则块内部**，不是「文件里出现过这个字符串」：
   * 后者在「规则被删、只剩注释里一句」时照样绿 —— 这个仓踩过。
   */
  it("前提：样式块真的读到了（否则下面几条全是假绿）", () => {
    expect(viewSrc).toContain(".md {");
  });

  it("⭐ `.scroll` 是滚动容器：`overflow-y: auto` + `min-height: 0`", () => {
    const m = viewSrc.match(/\.scroll\s*\{([^}]*)\}/);
    expect(m, "找不到 `.scroll` 规则 —— 滚动容器被删了").not.toBeNull();
    const body = m![1];
    expect(body).toContain("overflow-y: auto");
    /**
     * ⚠️ `min-height: 0` 是这条规则的**一半**：flex 子项默认 `min-height: auto`
     *    会撑到内容高度，于是 `overflow` 写了也不滚（「改了没生效」的经典形态）。
     *    少了它这条闸门就该红。
     */
    expect(body).toContain("min-height: 0");
  });

  it("⭐ 模板真的把 `article` 包进 `.scroll`（不是只写了 CSS）", () => {
    expect(viewSrc).toMatch(/<div class="scroll"[^>]*>\s*<article class="md md-doc"/);
  });

  it("⭐ 字号 / 行高读 token，不硬写（原来 15px / 1.78 比聊天高 19%）", () => {
    const m = viewSrc.match(/\.md\s*\{([^}]*)\}/);
    expect(m, "找不到 `.md` 规则").not.toBeNull();
    const body = m![1];
    expect(body).toContain("font-size: var(--fs-body)");
    expect(body).toContain("line-height: var(--lh-body)");
    // 负向：不许退回硬写像素
    expect(body).not.toMatch(/font-size:\s*\d+px/);
  });
});

describe("代码块 / 表格的颜色不能在文档面板上消失（2026-11-26）", () => {
  /**
   * ⭐ 这个 bug 长什么样：**不是掉样式表，是颜色撞在一起**。
   *
   * 右栏文档 app 的面板本身是 `var(--sunken)`（`DockPane.svelte` 的 `.panel`），
   * 而 `pre` / `th` 的背景也是 `var(--sunken)` ⇒ 真机上两边都是 `rgb(240,240,243)`，
   * **差 0**。表格更隐蔽：格线 `--border-soft`(#ededf0) 对面板 #f0f0f3 差 3/255。
   * 用户看到的就是「代码块和表格的样式没了」（煊 2026-11-26 实测截图）。
   *
   * ⚠️ 判据是**规则块内部**（同上面那条）：只断言「文件里出现过 `--pane-2`」
   *    在规则被改回去、只剩注释提一句时照样绿。
   */
  const rule = (sel: string): string => {
    const re = new RegExp(sel.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + "\\s*\\{([^}]*)\\}");
    const m = viewSrc.match(re);
    expect(m, `找不到规则 \`${sel}\` —— 规则被删/改名了`).not.toBeNull();
    return m![1];
  };

  it("前提：能取到规则块（否则下面全是假绿）", () => {
    expect(rule(".md :global(pre)")).toContain("background");
  });

  it("⭐ 代码块**下沉**一档（`--sunken`），不是跟纸同色的 `--pane-2`", () => {
    /**
     * ⚠️ **2026-11-27 方向反转**（#1023 纸面）。
     *
     * 判据没变 —— **块不能跟底同色**。变的是坐标系：
     *
     * | | 底是什么 | `--pane-2` 相对底 | 结论 |
     * |---|---|---|---|
     * | 11-26 | 面板 `--sunken` | 更亮（差 15） | 浮起一档 |
     * | 现在 | 纸 `--doc-sheet`（#ffffff） | **同值（差 0）** | 只能往下沉 |
     *
     * 所以这不是「改测试迁就实现」，是同一个判据在新坐标系下换个方向。
     * 纸已是最亮那一档，`--pane-2` 没地方可浮。
     */
    const body = rule(".md :global(pre)");
    expect(body).toContain("background: var(--sunken)");
    expect(body).not.toContain("background: var(--pane-2)");
  });

  it("⭐ 表头同样下沉一档（`--pane-2` 跟纸同值）", () => {
    const body = rule(".md :global(th)");
    expect(body).toContain("background: var(--sunken)");
    expect(body).not.toContain("background: var(--pane-2)");
  });

  it("⭐ 表格格线用默认档 `--border`（`--border-soft` 在这个底上差 3/255）", () => {
    const m = viewSrc.match(/\.md :global\(th\),\s*\.md :global\(td\)\s*\{([^}]*)\}/);
    expect(m, "找不到 `th, td` 规则").not.toBeNull();
    expect(m![1]).toContain("border: 1px solid var(--border)");
    expect(m![1]).not.toContain("var(--border-soft)");
  });

  it("⭐ 行内 code 下沉更深一档 + 描边（抄聊天那行在这里等于没有）", () => {
    const body = rule(".md :global(code)");
    expect(body).toContain("background: var(--sunken-2)");
    expect(body).toContain("border: 1px solid var(--border)");
    // `pre` 里的 code 要摘掉边框（否则每段代码块里套一层框）
    expect(rule(".md :global(pre code)")).toContain("border: none");
  });
});

describe("文档阅读器能划词引用 / 复制（2026-11-26）", () => {
  /**
   * ⭐ 判据只看**接线**：md 是普通 DOM，不走 html 那条 iframe `postMessage` 桥，
   * 但组件（`SelectionToolbar`）和插入路径（`quoteIntoInput`）必须是**同一份**，
   * 落点必须复用 `toolbarAt()`（`document/html.ts` 的纯函数，那边 8 条测试盖着）。
   *
   * ⚠️ 真实行为（拖选 → 工具栏浮出 → 引用插进输入框 / 复制出「已复制」）
   *    在浏览器里人肉量过，不在这个文件里 —— 这里只防「有人把它拆了」。
   */
  it("用的是同一个工具栏 + 同一条插入路径", () => {
    expect(viewSrc).toContain("<SelectionToolbar");
    expect(viewSrc).toContain("quoteIntoInput(");
    expect(viewSrc).toContain("copyText(");
  });

  it("落点复用 `toolbarAt(`，选区走 `window.getSelection()`（不手写第二份夹取逻辑）", () => {
    expect(viewSrc).toContain("toolbarAt(");
    expect(viewSrc).toContain("window.getSelection()");
  });

  it("⭐ 工具栏在滚动容器**外面**（放进 `overflow: auto` 会跟着内容滚走）", () => {
    const m = viewSrc.match(/\.md-wrap\s*\{([^}]*)\}/);
    expect(m, "找不到 `.md-wrap` 规则").not.toBeNull();
    expect(m![1]).toContain("position: relative");
    /** 模板顺序：article 收尾 → `.scroll` 收尾 → 工具栏。挪进去这条就红。 */
    expect(viewSrc).toMatch(/<\/article>\s*<\/div>\s*\{#if sel\}\s*<SelectionToolbar/);
  });

  it("说了「输入框不在」的情况（外部窗口 `ViewerApp` 没有聊天区）", () => {
    expect(viewSrc).toContain("markdown-no-input");
    expect(viewSrc).toContain("dock.docApp.noInput");
  });
});

/**
 * ⭐ **文档阅读器不折注入块**（issue #1318）。
 *
 * 剥壳（`collapseInjected`）默认是**开**的 —— 新调用点忘了传也落在止血那一侧。
 * 所以「不该折的面」必须**显式关**，而这条闸门就是钉那个「显式」：
 * 哪天有人觉得「默认开就够了」把这行删掉，报告里的注入原文引用会被吃掉，
 * 而**没有任何测试会红**（渲染逻辑是对的，只是用错了面）。
 */
describe("文档阅读器显式关掉注入块折叠（#1318）", () => {
  const renderBubbleSrc = stripComments(read("../markdown/render-bubble.ts"));

  it("前提：源码真的读到了", () => {
    expect(renderBubbleSrc).toContain("renderBubbleMarkdown");
  });

  it("⭐ 默认开 —— 忘了传也是「折」的那一侧", () => {
    expect(renderBubbleSrc).toContain("opts?.collapseInjected ?? true");
  });

  it("⭐ MarkdownView 显式传 collapseInjected: false", () => {
    expect(viewSrc).toContain("collapseInjected: false");
  });
});