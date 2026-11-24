/**
 * `classifyLinkHref` 的判据（2026-10-31）。
 *
 * # 这个文件守什么
 *
 * 改之前，「哪种 md 语法能打开文件」**取决于扩展名**（`[]()` 能、`![]()` 图片不能），
 * 而且失败全静默（点了没反应 / 界面被顶掉 / 文件不存在）。
 *
 * 现在只有一条规则：**点任何链接或图片，都交给系统 open**。
 * 这个纯函数负责判断「该往哪儿去」。
 *
 * ⚠️ **为什么测纯函数而不是测点击**：项目里没有 jsdom（不想为一条测试加依赖），
 * 而 `classifyLinkHref` 特意抽成了不碰 DOM 的纯函数。DOM 那半截（事件委托）
 * 用快通道 + CDP 验。
 */

// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 同样的取舍见
//    `bubble-css.test.ts` 与 `src/lib/ipc/command-args.test.ts` 的注释。
//    这个测试跑在 node 环境，运行时没有任何问题，只是 tsc 不认识 `node:` 模块。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import {
  askChoicePayload,
  assetSrcToLocalPath,
  classifyLinkHref,
  imagePreviewOf,
} from "$lib/markdown/link-click";
import { ASK_CHOICE_PREFIX, needsAssetScheme } from "$lib/markdown/render-bubble";

describe("classifyLinkHref", () => {
  // ───────────────────────── 页内锚点 ─────────────────────────
  // 拦了的话目录跳转就废了 —— 这是**唯一**放行的情况

  it("页内锚点不拦（交给浏览器）", () => {
    expect(classifyLinkHref("#section").kind).toBe("anchor");
    expect(classifyLinkHref("#").kind).toBe("anchor");
  });

  // ───────────────────────── URL ─────────────────────────

  it("http / https / mailto 都当 URL 交给系统", () => {
    expect(classifyLinkHref("https://example.com").kind).toBe("url");
    expect(classifyLinkHref("http://example.com").kind).toBe("url");
    expect(classifyLinkHref("mailto:a@b.c").kind).toBe("url");
  });

  /**
   * ⚠️ **URL 不许解码**。
   *
   * `%20` / `%2F` 在 URL 里是**有语义的**（前者是空格，后者是路径分隔符），
   * 解开之后再交给系统 open 就是另一个地址了。
   */
  it("URL 保持原样，不解码", () => {
    const r = classifyLinkHref("https://x.com/a%20b");
    expect(r.kind).toBe("url");
    expect(r.target).toBe("https://x.com/a%20b");
  });

  // ───────────────────────── 绝对路径 ─────────────────────────

  it("POSIX 绝对路径", () => {
    const r = classifyLinkHref("/Users/x/a.md");
    expect(r.kind).toBe("path");
    expect(r.target).toBe("/Users/x/a.md");
  });

  it("file:// 转成本地路径", () => {
    const r = classifyLinkHref("file:///Users/x/a.md");
    expect(r.kind).toBe("path");
    expect(r.target).toBe("/Users/x/a.md");
  });

  /** `file://localhost/...` 的 host 段要剥掉，否则会得到一个不存在的路径。 */
  it("file://localhost 剥掉 host 段", () => {
    const r = classifyLinkHref("file://localhost/Users/x/a.md");
    expect(r.kind).toBe("path");
    expect(r.target).toBe("/Users/x/a.md");
  });

  /** 中文/空格文件名会被 marked percent-encode，解码后才找得到。 */
  it("file:// 里的 %20 要解码", () => {
    const r = classifyLinkHref("file:///Users/x/a%20b.md");
    expect(r.kind).toBe("path");
    expect(r.target).toBe("/Users/x/a b.md");
  });

  /**
   * ⭐ **Windows 盘符**（2026-10-31 抓出来的真 bug）。
   *
   * `C:` 里的 `C` 会被 `URL_SCHEME`（`^[a-z][a-z0-9+.-]*:`）匹配成 scheme `"c"`，
   * 不在白名单 ⇒ 曾被判成 `empty` **直接丢弃**。
   *
   * 根因：`WINDOWS_DRIVE` 那行检查写在 scheme 判断**之后**，永远执行不到。
   * ⇒ 现在盘符判断提到 scheme 之前（第 ⓪ 步）。
   *
   * ⚠️ 这条在 macOS 上跑，测的是**纯字符串逻辑**，跟真实平台无关。
   */
  it("Windows 盘符当路径，不当 scheme", () => {
    expect(classifyLinkHref("C:\\x\\a.md").kind).toBe("path");
    expect(classifyLinkHref("C:/x/a.md").kind).toBe("path");
    // 单个字母 + 冒号但**没有斜杠** ⇒ 不是盘符（可能是别的东西）
    expect(classifyLinkHref("C:weird").kind).not.toBe("path");
  });

  /**
   * ⭐ **marked 编码过的盘符**（2026-11-15，#530 实测抓出来的）。
   *
   * `renderBubbleMarkdown` 走的是 marked，而 marked 会对链接 href 做 `encodeURI`：
   *
   *     [x](C:\Users\a.md)  →  <a href="C:%5CUsers%5Ca.md">
   *
   * 盘符正则要求分隔符**紧跟冒号**，而那里的位置被 `%5C` 占了 ⇒ 匹配不上
   * ⇒ 落进 scheme 分支，scheme `"c"` 不在白名单 ⇒ `empty` ⇒ **点了没反应**。
   *
   * ⚠️ 也就是说：渲染侧放行了、DOM 里有 `<a href>`，但点不动 —— 「看起来修好了」的假绿。
   *
   * 下面的字串是**真实现场**（`probe-530.html` 在 Windows 上跑出来的），不是手造的。
   */
  it("⭐ marked 编码过的盘符（`C:%5C…`）也当路径", () => {
    const r = classifyLinkHref("C:%5CUsers%5Ckalul%5Ca.md");
    expect(r.kind).toBe("path");
    // target 必须是解码后的真路径，否则系统 open 还是找不到
    expect(r.target).toBe("C:\\Users\\kalul\\a.md");

    // 正斜杠被编码成 %2F 也一样
    const fwd = classifyLinkHref("C:%2FUsers%2Fkalul%2Fa.md");
    expect(fwd.kind).toBe("path");
    expect(fwd.target).toBe("C:/Users/kalul/a.md");
  });

  /**
   * ⚠️ 上一条的**负向护栏**：只给「解码后是盘符」这一种情况解码。
   *
   * URL 里的 `%5C` / `%20` 是有语义的，解码了就毁—— 所以 http 那条**一个字都不能变**。
   */
  it("负向：非盘符的 %5C 不被这层解码（URL 保持原样）", () => {
    const r = classifyLinkHref("http://x/a%5Cb");
    expect(r.kind).toBe("url");
    expect(r.target).toBe("http://x/a%5Cb");
    // 解码后才像盘符、但原文本来就带分隔符的，走 ⓪ 不走 ⓪b（结果一致，这里守行为不变）
    expect(classifyLinkHref("C:\\x\\a.md").target).toBe("C:\\x\\a.md");
  });

  // ───────────────────────── 相对路径 ─────────────────────────

  /**
   * 相对路径是**已知会失败**的那一类。
   *
   * 它按 legion 进程的 cwd（`crates/legion-webui`）解析，不是按 agent 的家目录，
   * 所以基本必然找不到。但仍然走 open（只有一条代码路径），
   * 失败时由 UI 额外解释原因（`editor.linkRelative`）。
   *
   * ⇒ **这一条必须能被识别出来**，否则用户会看到一个没头没脑的「文件不存在」。
   */
  it("相对路径被识别成 relative", () => {
    expect(classifyLinkHref("bench/a.md").kind).toBe("relative");
    expect(classifyLinkHref("./a.md").kind).toBe("relative");
    expect(classifyLinkHref("../a.md").kind).toBe("relative");
  });

  /**
   * ⚠️ marked 会把中文 percent-encode（`报告.md` → `%E6%8A%A5%E5%91%8A.md`），
   * 解码后才是人看得懂、且 Rust 找得到的路径。
   */
  it("相对路径里的中文要解码", () => {
    const r = classifyLinkHref("%E6%8A%A5%E5%91%8A.md");
    expect(r.kind).toBe("relative");
    expect(r.target).toBe("报告.md");
  });

  /**
   * ⭐ **盘符路径里的中文 / 空格**（#680，2026-11-19 实测抓出来的）。
   *
   * 上一条测的是「解码后**才**是盘符」（`C:%5C…`）；这条是相反的漏网之鱼：
   *
   *     md      `[报告](C:/x/工具开销基准-报告-DSH.md)`
   *     渲染    `<a href="C:/x/%E5%B7%A5%E5%85%B7...md">`   ← marked encodeURI
   *
   * 此时 **正斜杠 `C:/` 直接就命中了 `WINDOWS_DRIVE`** ⇒ 第 ⓪ 步 return
   * ⇒ 永远走不到下面的解码分支 ⇒ target 带着 `%E5%B7%A5` 交给 Rust
   * ⇒ `Path::exists()` 永远是 false ⇒ 点下去报「文件不存在」。
   *
   * ⚠️ 这不是假想：legion 里的报告/导出文件**基本全是中文名**，
   * 这条课正好挡在「用 `[]()` 交付文件」的路上。
   *
   * ⚠️ 为什么 #530 没盖住：它只修了反斜杠。`C:%5Cx` 里冒号后面是 `%`，
   * 正则要求分隔符紧跟冒号 ⇒ 匹配不上 ⇒ 掉到 ⓪b 分支去解码。
   * 正斜杠的写法压根儿没经过那道解码。
   */
  it("⭐ 盘符路径里的中文 / 空格要解码", () => {
    const cn = classifyLinkHref(
      "C:/Users/kalul/Documents/%E5%B7%A5%E5%85%B7%E5%BC%80%E9%94%80%E5%9F%BA%E5%87%86-%E6%8A%A5%E5%91%8A-DSH.md",
    );
    expect(cn.kind).toBe("path");
    expect(cn.target).toBe("C:/Users/kalul/Documents/工具开销基准-报告-DSH.md");

    // 空格 `%20` 同样
    const sp = classifyLinkHref("C:/Users/kalul/My%20Documents/a%20b.pdf");
    expect(sp.kind).toBe("path");
    expect(sp.target).toBe("C:/Users/kalul/My Documents/a b.pdf");

    // ⚠️ 负向护栏：不带盘符的一串 URL 编码**不能被这层碰**
    const url = classifyLinkHref("https://x/%E5%B7%A5/a%20b");
    expect(url.kind).toBe("url");
    expect(url.target).toBe("https://x/%E5%B7%A5/a%20b");
  });

  /**
   * ⚠️ **裸 `%` 会让 `decodeURIComponent` 抛 URIError**（`100%完成.md` 就是）。
   * 抛出去的话整条点击链路断掉 ⇒ `safeDecode` 降级成原串。
   *
   * 判据：**不许抛异常**。抛了就是「点一下界面没反应，控制台一片红」。
   */
  it("裸 % 不抛异常（safeDecode 的崩溃点）", () => {
    expect(() => classifyLinkHref("100%完成.md")).not.toThrow();
    const r = classifyLinkHref("100%完成.md");
    expect(r.kind).toBe("relative");
    expect(r.target).toBe("100%完成.md"); // 解码失败就原样保留
  });

  /**
   * ⚠️ 纠正交接文档的一处说法：`a%2Fb` 解码后是 `a/b`，**不以 `/` 开头**
   * ⇒ 是 `relative`，不是 `path`。
   *
   * 只有 `%2Fxxx`（解码后以 `/` 开头）才是 `path`。
   * 这条行为要钉住，否则将来有人会以为是 bug。
   */
  it("%2F 只在解码后以 / 开头时才算绝对路径", () => {
    expect(classifyLinkHref("a%2Fb").kind).toBe("relative");
    expect(classifyLinkHref("%2FUsers%2Fx").kind).toBe("path");
    expect(classifyLinkHref("%2FUsers%2Fx").target).toBe("/Users/x");
  });

  // ───────────────────────── 不该打开的 ─────────────────────────

  /**
   * 危险 scheme 必须被挡掉。
   *
   * ⚠️ 这是**第二道闸** —— `render-bubble.ts` 的 `isSafeHref` 已经挡了一层
   * （别让危险的 href 进 DOM），这里挡的是「别把它交给系统 open」。
   */
  it("危险 scheme 一律 empty", () => {
    expect(classifyLinkHref("javascript:alert(1)").kind).toBe("empty");
    expect(classifyLinkHref("data:text/html,<script>").kind).toBe("empty");
    expect(classifyLinkHref("vbscript:x").kind).toBe("empty");
  });

  /**
   * ⭐ `data:image/png;base64,...` 也判 `empty`（虽然它是**安全**的，渲染时放行）。
   *
   * 理由不是安全，是**它没有对应文件可以 open**。
   * ⇒ 所以 CSS 里 `img:not([src^="data:"])` 才给 `cursor: pointer` ——
   *   光标是承诺，别对做不到的事做承诺。
   */
  it("data:image 判 empty（没有文件可开，虽然渲染是安全的）", () => {
    expect(classifyLinkHref("data:image/png;base64,iVBORw0KGgo=").kind).toBe("empty");
    // 渲染白名单里它是**放行**的（那是另一条判据）
  });

  it("空值一律 empty", () => {
    expect(classifyLinkHref("").kind).toBe("empty");
    expect(classifyLinkHref("   ").kind).toBe("empty");
    expect(classifyLinkHref(null).kind).toBe("empty");
    expect(classifyLinkHref(undefined).kind).toBe("empty");
  });

  // ───────────────────────── 边界 ─────────────────────────

  it("前后空白会被 trim", () => {
    expect(classifyLinkHref("  /Users/x/a.md  ").kind).toBe("path");
    expect(classifyLinkHref("  /Users/x/a.md  ").target).toBe("/Users/x/a.md");
  });

  /** `?query` / `#frag` 不属于文件路径，要切掉（否则会当成文件名的一部分）。 */
  it("路径里的 ? 和 # 要切掉", () => {
    expect(classifyLinkHref("/Users/x/a.md?v=1").target).toBe("/Users/x/a.md");
    expect(classifyLinkHref("/Users/x/a.md#L10").target).toBe("/Users/x/a.md");
  });
});

/**
 * ⭐ **图片路径要不要转 `asset://`**（2026-10-31，t1 真机实测出来的 bug）。
 *
 * # 这个判断守什么
 *
 * 症状：`![x](/Users/.../real-shot.png)` 显示「失效」，**但文件明明存在**。
 *
 * 根因：webview 不允许页面直接加载 `/Users/x/a.png` —— 它会被当成
 * **http 相对路径**去请求（dev 下 = `localhost:1420/Users/x/a.png`）⇒ 404。
 * 而「文件不存在」也是 404 ⇒ **两种原因表现一模一样**，t1 用它自己的对照实验
 * （真图 vs 不存在的图）证明了这个不可区分。
 *
 * 解法：本地绝对路径过 `convertFileSrc()` ⇒ `asset://localhost/...`。
 *
 * ⚠️ 单测只能验「**该不该转**」这个判断 —— `convertFileSrc` 在快通道里是
 * 恒等变换（原样返回），所以「转完之后能不能加载」只能真机验。
 * 这正是「判据要放在能区分两种做法的地方」那条：这里能区分的是**判断对不对**，
 * 不是**协议通不通**。
 */
/**
 * 选项点下去，**发出去的那条消息**长什么样。
 *
 * ══════════════════════════════════════════════════════════
 * 为什么需要这个前缀（不是 UI 装饰）
 * ══════════════════════════════════════════════════════════
 * 选项文案是 agent 从**自己的视角**写的：“让我看 #72” / “你去吃饭”。
 * 用户点了第一条，文案原样变成一条用户消息。agent 下一轮按用户口吻读，
 * 就成了「让**我(用户)**看」⇒ “好的，你去看吧，我呆着”。
 *
 * 前缀是在告诉对面：**这不是你打的，是你给的选项被选中了**。
 */
describe("askChoicePayload（选项点下去发什么）", () => {
  /**
   * ⚠️ 前提行，别删。
   *
   * 前缀被改成空串的话，下面每一条 `"[选择] …"` 的期望值会**一起变成**
   * 裸文案 —— 如果那时有人顺手把期望值也改了，测试全绿但功能没了。
   */
  it("前提：前缀真的不是空串", () => {
    expect(ASK_CHOICE_PREFIX.trim().length).toBeGreaterThan(0);
  });

  it("⭐ 加前缀 —— 让对面知道这条消息是选项来的", () => {
    expect(askChoicePayload("让我看 #72")).toBe("[选择] 让我看 #72");
  });

  it("两条不同选项发出去的东西必须不同（文案即数据，不是 index）", () => {
    expect(askChoicePayload("让我看 #72")).not.toBe(askChoicePayload("你去吃饭"));
  });

  it("空 / 全空白 ⇒ 空串（别发一条只有前缀的空消息）", () => {
    expect(askChoicePayload("")).toBe("");
    expect(askChoicePayload("   ")).toBe("");
    expect(askChoicePayload("\n\t ")).toBe("");
  });

  /**
   * ⚠️ 不 trim 正文。
   *
   * 原来就是原样发（`onChoice(text)`），加前缀不该顺手改掉别的行为 ——
   * 那种「顺手优化」是回滚时最难看出来的一种。
   */
  it("不 trim 正文，只加前缀", () => {
    expect(askChoicePayload("  两边有空格  ")).toBe("[选择]   两边有空格  ");
  });

  it("markdown 特殊字符原样保留（不在这一层转义）", () => {
    expect(askChoicePayload("[x](y) #7 `code`")).toBe("[选择] [x](y) #7 `code`");
  });
});

describe("needsAssetScheme", () => {
  it("本地绝对路径要转", () => {
    expect(needsAssetScheme("/Users/x/a.png")).toBe(true);
    expect(needsAssetScheme("/tmp/shot.png")).toBe(true);
  });

  it("Windows 盘符要转（别被当成 scheme）", () => {
    expect(needsAssetScheme("C:\\Users\\x\\a.png")).toBe(true);
    expect(needsAssetScheme("D:/x/a.png")).toBe(true);
  });

  it("data URL 不转（自带数据，已经是可加载的 URL）", () => {
    expect(needsAssetScheme("data:image/png;base64,iVBORw0KGgo=")).toBe(false);
  });

  it("远程图不转（浏览器直接能加载）", () => {
    expect(needsAssetScheme("https://x.com/a.png")).toBe(false);
    expect(needsAssetScheme("http://x.com/a.png")).toBe(false);
  });

  /** ⚠️ 幂等：已经转过的别再转一遍（否则会套成 `asset://localhost/asset://…`）。 */
  it("已经转过的 asset:// 不重复转", () => {
    expect(needsAssetScheme("asset://localhost/Users/x/a.png")).toBe(false);
  });

  /**
   * ⚠️ 相对路径**不转** —— 诚实取舍。
   *
   * 它在气泡里本来就不工作（按 legion 进程的 cwd 解析，不是 agent 的家），
   * 转成 `asset://` 只会得到一个更莫名其妙的失败。保持原样，让「失效」语义一致。
   */
  it("相对路径不转（本来就不工作，别换个方式失败）", () => {
    expect(needsAssetScheme("bench/a.png")).toBe(false);
    expect(needsAssetScheme("./a.png")).toBe(false);
  });

  it("空值不转", () => {
    expect(needsAssetScheme("")).toBe(false);
  });
});

/**
 * ⭐ **`asset://` → 本地路径的还原**（2026-10-31，我自己踩的回归）。
 *
 * # 这个文件守什么
 *
 * 为了让图片显示，`render-bubble` 把 `src` 转成了 `asset://localhost/%2FUsers%2F…`。
 * 但点击链路里 `SAFE_SCHEMES` 只认 `http/https/mailto` ⇒ `asset` 判成 `empty`
 * ⇒ **图片显示出来了，但点了没反应**。
 *
 * ⚠️ 这个回归特别隐蔽：看到图片显示出来就会以为"改对了"，
 * 不会再去点一下。**所以这两件事必须各有一条测试**：
 *
 * | 环节 | 测试 |
 * |---|---|
 * | 转（让图能显示） | `needsAssetScheme` |
 * | **还原（让图能点开）** | ⭐ `assetSrcToLocalPath` |
 *
 * 格式来自 Rust 源码 `webview/mod.rs::convert_file_src`：
 * `format!("{origin}/{percent_encode(path)}")`，不是猜的。
 */
describe("assetSrcToLocalPath", () => {
  it("macOS 形态能还原", () => {
    const p = "/Users/mima0000/Documents/legion_home/workspace/t1/probe/real-shot.png";
    const url = `asset://localhost/${encodeURIComponent(p)}`;
    expect(assetSrcToLocalPath(url)).toBe(p);
  });

  it("Windows 形态能还原（http://asset.localhost）", () => {
    const p = "C:\\Users\\x\\a.png";
    const url = `http://asset.localhost/${encodeURIComponent(p)}`;
    expect(assetSrcToLocalPath(url)).toBe(p);
  });

  it("中文和空格路径能还原", () => {
    const p = "/Users/x/报告 2026.png";
    const url = `asset://localhost/${encodeURIComponent(p)}`;
    expect(assetSrcToLocalPath(url)).toBe(p);
  });

  /**
   * ⭐ **还原之后必须能被 `classifyLinkHref` 认成 path**。
   *
   * 这条是**端到端的那一步**：光"能还原"不够，还原出来的东西
   * 必须能进 open 链路。少了这条，还原函数再对也没用。
   */
  it("还原后 classify 认得出是本地路径", () => {
    const p = "/Users/x/a.png";
    const url = `asset://localhost/${encodeURIComponent(p)}`;
    const t = classifyLinkHref(assetSrcToLocalPath(url));
    expect(t.kind).toBe("path");
    expect(t.target).toBe(p);
  });

  /**
   * ⚠️ **不还原会被判成 empty** —— 这就是 bug 的原貌。
   * 把这条钉住，防止将来有人"简化"掉还原步骤。
   */
  it("不还原的话会被判成 empty（bug 原貌）", () => {
    const url = `asset://localhost/${encodeURIComponent("/Users/x/a.png")}`;
    expect(classifyLinkHref(url).kind, "asset 不在 SAFE_SCHEMES 里").toBe("empty");
  });

  it("非 asset 协议原样返回（幂等）", () => {
    expect(assetSrcToLocalPath("/Users/x/a.png")).toBe("/Users/x/a.png");
    expect(assetSrcToLocalPath("https://x.com/a.png")).toBe("https://x.com/a.png");
    expect(assetSrcToLocalPath("data:image/png;base64,x")).toBe("data:image/png;base64,x");
    expect(assetSrcToLocalPath("")).toBe("");
  });

  it("畸形 asset URL 不抛异常（原样返回）", () => {
    expect(() => assetSrcToLocalPath("asset://")).not.toThrow();
    expect(() => assetSrcToLocalPath("asset://localhost/%ZZ")).not.toThrow();
  });
});

/**
 * `imagePreviewOf` —— 点图片时该给 lightbox 什么（2026-11-15, issue #542）。
 *
 * # 这个函数守什么
 *
 * 图片预览有两个**不能合并**的字段：
 * · `src` —— 能直接显示的地址（要 `asset://`，不能是裸路径）
 * · `localPath` —— 只有本地文件才有，决定三个按钮能不能点
 *
 * 合并的话总有一头是错的：把 `asset://` 当路径传给 Rust（文件不存在），
 * 或者把 `data:` 当路径（根本没这个文件）。这个 describe 就是钉住这两头。
 */
describe("imagePreviewOf", () => {
  it("⭐ 本地图：src 保留 asset://，localPath 是还原后的绝对路径", () => {
    const url = `asset://localhost/${encodeURIComponent("/Users/x/a.png")}`;
    const r = imagePreviewOf(url);
    // ⚠️ src **不能**被还原成裸路径 —— 浏览器加载不了
    expect(r.src).toBe(url);
    expect(r.localPath).toBe("/Users/x/a.png");
  });

  it("Windows 盘符路径也能拿到 localPath（不会被当成 URL scheme）", () => {
    const r = imagePreviewOf("C:\\Users\\kalul\\Temp\\a.png");
    expect(r.localPath).toBe("C:\\Users\\kalul\\Temp\\a.png");
  });

  it("远程图：localPath 是 null（没有本地文件可指）", () => {
    const r = imagePreviewOf("https://example.com/a.png");
    expect(r.src).toBe("https://example.com/a.png");
    expect(r.localPath).toBeNull();
  });

  it("data URL：src 原样保留（它自己就能显示），localPath 是 null", () => {
    const d = "data:image/png;base64,iVBORw0KGgo=";
    const r = imagePreviewOf(d);
    expect(r.src).toBe(d);
    expect(r.localPath).toBeNull();
  });

  it("相对路径：localPath 是 null（Rust 侧按 cwd 解析，给了也是错的）", () => {
    expect(imagePreviewOf("./a.png").localPath).toBeNull();
    expect(imagePreviewOf("img/a.png").localPath).toBeNull();
  });

  it("⭐ src 永远等于传入值 —— 不管哪种来源", () => {
    // 这条是“别把两个字段搞混”的总闸：谁能显示就用谁，不做任何变换。
    for (const s of [
      "https://x/a.png",
      "data:image/png;base64,AA",
      "/Users/x/a.png",
      `asset://localhost/${encodeURIComponent("/a.png")}`,
    ]) {
      expect(imagePreviewOf(s).src).toBe(s);
    }
  });
});

/**
 * ⭐ 视频卡封面上的点击归谁（#719 第四刀，2026-11-24 煊报「点封面弹出 lightbox」）。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 这一节钉的是**源码形状**，不是行为
 * ══════════════════════════════════════════════════════════════
 * 事件委托那半截没有 jsdom，这里量不到（见文件头那句「DOM 那半截用快通道 + CDP 验」）。
 *
 * 行为证据是真机实测（快通道 + CDP，两个监听都挂上，跟 `MarkdownBody` 同序）：
 *
 * | 场景 | 修前 | 修后 |
 * |---|---|---|
 * | 点封面 | `openImage` 被调 **1 次**（弹出灯箱） | `openImage` **0 次**，iframe 418×235 原地长出 |
 * | 点「在原站打开」 | 走 `open`（`kind: "url"`） | 一样走 `open` |
 * | 点播放键（三角） | — | 播放（三角 `pointer-events: none`，事件落到 button） |
 *
 * ⇒ 这里只防两件具体的事：**豁免被删掉**、**豁免范围被放大成整卡**。
 *   别把这一节的绿灯当成「点击行为已验证」—— 那是假绿。
 */
describe("视频卡封面的点击归属（#719）", () => {
  const src = readFileSync(
    fileURLToPath(new URL("./link-click.ts", import.meta.url)),
    "utf8",
  );

  it("前提：真的读到了 attachLinkClick（否则下面全是假绿）", () => {
    expect(src).toContain("export function attachLinkClick");
    // 本文件的读法得跟 bubble-css.test.ts 一致：按源码文本，不按 AST
    expect(src.length).toBeGreaterThan(1000);
  });

  it("⭐ 视频卡里的 `<img>` 不算正文图片（用事件路径判，不用 closest）", () => {
    /**
     * 为什么必须是 `imgEl = null` 而不是 `return`：
     * 置空之后走的是现有的「`rawAttr === null` ⇒ return」那条早退 ——
     * **不 `preventDefault`**，事件继续往视频卡的 `<button>` 上走，播放照旧。
     * 而 `return` 会让点击在这里被吃掉。
     */
    expect(src).toContain("e.composedPath()");
    expect(src).toContain('classList.contains("lg-video-embed")');
    expect(src).toContain("imgEl = null");
  });

  it("⭐ 负向：不许退回 `imgEl.closest(\".lg-video-embed\")`", () => {
    /**
     * ## 真机实测的单变量对照（2026-11-24，快通道 + CDP）
     *
     * 同一个探针、同一份注入、同一个点击坐标（点**封面图本身**，不是卡片中心）：
     *
     * | 判据 | `openImage` 被调 | 结论 |
     * |---|---|---|
     * | `imgEl?.closest(".lg-video-embed")` | **1 次** | 红 |
     * | `e.composedPath().some(...)` | **0 次** | 绿 |
     *
     * 机制：`attachVideoEmbeds` 的监听器比本函数**早挂**（`MarkdownBody` 里的顺序），
     * 它先跑、先把 `.lg-video-cover` `replaceWith` 成 iframe —— 那一步把 cover 的
     * `parentNode` 置 **null**，`closest()` 走到 cover 就断了。
     *
     * ⇒ 这条负向防的就是有人把判据「简化」回 `closest`：代码更短、看着更对，
     *    但它在真机上是**错的**（而且这里永远不会报红）。
     */
    const code = src.replace(/\/\*[\s\S]*?\*\//g, "");
    expect(code).not.toMatch(/imgEl\?\.closest\("\.lg-video-embed"\)/);
  });

  it("⭐ 负向：不许把整张视频卡一起豁免（那会废掉「在原站打开」）", () => {
    /**
     * 卡片底下那行「bilibili · 在原站打开」是**真正的 `<a>`**，它得走系统浏览器。
     *
     * 写成 `if (target.closest(".lg-video-embed")) return;` 很省事，
     * 但它把那个 `<a>` 也一起豁免了 —— 用户点「在原站打开」会**点了没反应**，
     * 而且没有任何报错。
     */
    expect(src).not.toMatch(/closest\("\.lg-video-embed"\)\)\s*return/);
  });
});
