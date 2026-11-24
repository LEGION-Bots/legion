import { describe, it, expect } from "vitest";
import SRC from "./video-embed.ts?raw";
import META_SRC from "./video-meta.ts?raw";

/**
 * #719 第二刀 —— **没有 jsdom 也测不了的那一半**（TS 源码部分）。
 *
 * ## 为什么是源码级断言
 *
 * 这个仓库的测试环境是 node（没有 jsdom / testing-library，见
 * `mermaid-repair-wiring.test.ts` 的解释）。而这一刀改的东西**全在 DOM 操作里**：
 * 建 `<img>`、挂观察器、贴 meta。
 *
 * 纯函数那半边已经被 `video-embed.test.ts`（`parseVideoUrl` / `formatDuration`）
 * 和 `video.rs` 的 8 条锁住了。CSS 那半边在 `bubble-css.test.ts`（那边有现成的
 * `declsOf`）。这里只回答一个问题：
 *
 * > **那几件「不做就会静默出错」的事，到底在不在源码里？**
 *
 * ⚠️ 全是**负向**用例才是重点：正例绿了说明「写了」，负例绿了才说明
 * 「那个坑没被踩回去」。
 *
 * ⚠️ 文本级判据是**故意选的最小粒度** —— 不断言行号、不断言格式，
 * 只断言「这几件事同时出现在源码里」。改格式不会误红，删掉一定红。
 *
 * ⚠️⚠️ **这里是 `?raw`，但 CSS 那边不是**（`bubble-css.test.ts` 里写着实测）：
 *    本项目装了 `@tailwindcss/vite`，它把 `.css` 的 transform 接走了 ——
 *    `*.css?raw` / `?inline` / `?url` / `import.meta.glob(?raw)` **四种全部返回空串**
 *    （2026-11-16 实测）。`.ts?raw` 不受影响。
 *    我第一版就在这儿抄了 `bubble.css?raw` —— 下面第一条断言把它变成了红。
 */

describe("源码真的读到了（防止 `?raw` 拿到空串让后面全部假绿）", () => {
  it("两个文件都非空", () => {
    /**
     * ⚠️ 这条不是凑数：`?raw` 一旦拿到空字符串，
     * `toContain` 全红（好事），但 **`not.toContain` 全绿（坏事）**。
     * 先把「源码真的到手了」钉死。
     *
     * 真实战绩：写这个文件的当天，它抓出了「CSS 走 `?raw` 拿空串」那条。
     */
    expect(SRC.length).toBeGreaterThan(5000);
    expect(META_SRC.length).toBeGreaterThan(500);
  });
});

describe("⭐ 封面图：`referrerpolicy=no-referrer`（漏了就是静默灰块）", () => {
  it("构建 `<img>` 时挂了 `referrerPolicy`", () => {
    /**
     * 实测（2026-11-24，本机）：
     *
     * | 请求头 | `i0.hdslb.com` 的响应 |
     * |---|---|
     * | 无 Referer | 200 |
     * | `Referer: tauri://localhost` | **403** |
     * | `Referer: http://localhost:1420` | **403** |
     *
     * Tauri 的 webview 默认**会**带 referer ⇒ 漏了这行，所有 b 站封面
     * 会静默变成灰块：不报错、不红、只是图没了。
     *
     * ⇒ 这是**唯一**能让 b 站封面显示出来的开关，必须有。
     */
    expect(SRC).toContain('img.referrerPolicy = "no-referrer"');
  });

  it("封面加载失败要把 `<img>` 摘掉，而不是留着破图", () => {
    // 破图图标比「没有封面」更糟 —— 用户会以为功能坏了
    expect(SRC).toContain('img.addEventListener("error"');
    expect(SRC).toContain("img.remove()");
  });
});

describe("⭐ 安全：点击那一刻**重新 parse**，不从 DOM 读 src", () => {
  it("点击时调 `parseVideoUrl`，输入是 `data-video-href`", () => {
    /**
     * 判据（`video-embed.ts` 头部那张表）：拼好的 `embedUrl` 一旦存进 DOM，
     * 「iframe.src 的唯一入口」就破了 —— 改写 DOM 属性的人可以直接指定
     * 任意 src。所以点击时必须**拿原 URL 重新过一遍白名单**。
     */
    expect(SRC).toContain('parseVideoUrl(card.getAttribute("data-video-href")');
  });

  it("⭐ 负向：源码里**没有**从 DOM 读 src 的地方", () => {
    /**
     * ⚠️ 这条才是重点。`iframe.src = ref.embedUrl` 是**写**，
     * `getAttribute("src")` 是**读** —— 只要出现「读回来再用」，
     * 唯一入口就没了。
     */
    expect(SRC).not.toContain('getAttribute("src")');
    expect(SRC).not.toContain("getAttribute('src')");
  });

  it("iframe 的 src 只来自 `ref.embedUrl`", () => {
    expect(SRC).toContain("iframe.src = ref.embedUrl");
  });
});

describe("⭐ 懒加载：两层都不能漏", () => {
  it("meta 只在滚到可见时抓（`IntersectionObserver`）", () => {
    expect(SRC).toContain("new IntersectionObserver(");
    expect(SRC).toContain("rootMargin");
  });

  it("⭐ 负向：没有 `IntersectionObserver` 时**什么都不抓**", () => {
    /**
     * ⚠️ 这一段判据容易写反：直觉会想「没有 IO 就退化成立即全抓」。
     * 那样等于在**没验证过的环境**里偷偷发 N 个外部请求 —— 正好违反
     * 整个设计的出发点（打开聊天不该有外连）。
     *
     * 正确的降级是：**保持占位**，什么都不发。
     */
    expect(SRC).toContain('typeof IntersectionObserver === "undefined"');
    expect(SRC).toContain("? null");
  });

  it("iframe 仍然是「用户点了才建」", () => {
    // 第一刀的判据，第二刀不许破
    expect(SRC).toContain('root.addEventListener("click"');
    expect(SRC).toContain("cover.replaceWith(iframe)");
  });

  it("异步回来要检查卡片还在不在（流式 `{@html}` 会重建 DOM）", () => {
    /**
     * ⚠️ 不检查的话：往一个已经被丢弃的节点上贴 `<img>` 不报错，只是白干 ——
     *   看起来像「封面有时候显示有时候不显示」，最难查的那种。
     */
    expect(SRC).toContain("card.isConnected");
  });
});

describe("⭐ HTML 内容模型：卡片根元素必须是 phrasing content", () => {
  it("`buildCard` 用 `<span>` 而不是 `<div>`", () => {
    /**
     * 真实战纪（2026-11-24，快通道真机）：第二刀把根元素从占位的 `<span>`
     * 改成 `<div>`，结果渲染出这个：
     *
     * ```html
     * <p>[再看一次同一条](<div class="lg-video-embed">…</div>
     * ```
     *
     * `<div>` 是块级，**不允许进 `<p>`** —— 浏览器当场把 `<p>` 闭合，
     * 正文和卡片全错位。而当时**全部单测都是绿的**：它们读的是源码字符串，
     * 没有一个真的解析 HTML。
     *
     * ⇒ 这条锁住的就是「那个标签叫什么」。
     */
    expect(SRC).toContain('const card = document.createElement("span")');
    // 负向：不许改回 div（看着像卡片不等于该用 div）
    expect(SRC).not.toContain('const card = document.createElement("div")');
  });
});

describe("元信息缓存（`video-meta.ts`）", () => {
  it("缓存的是 **Promise** 而不是结果（同帧两条同视频只发一次）", () => {
    /**
     * 存结果的话：第二次进来时第一发还在路上 ⇒ 打两次。
     * 判据就在「`.then(...)` 之后才 `set`」这个顺序上。
     *
     * ⚠️ 断言用完整名 `videoMetaCache.set` 而不是 `cache.set` ——
     *    后者会被截短命中（形状匹配的老毛病）。
     */
    const setIdx = META_SRC.indexOf("videoMetaCache.set(key, p)");
    const thenIdx = META_SRC.indexOf(".then((m) =>");
    expect(setIdx).toBeGreaterThan(-1);
    expect(thenIdx).toBeGreaterThan(-1);
    expect(setIdx).toBeGreaterThan(thenIdx);
  });

  it("⭐ 缓存是**进程级单例**（不是每个 `attachVideoEmbeds` 一份）", () => {
    /**
     * 真实战纪：第一版把 `new Map()` 写在 `createVideoMetaCache()` 里，
     * 于是**两条消息各一份** —— 同一个视频在 `__calls` 里出现两次。
     *
     * ⇒ 这条钉死「Map 不在函数体里 new」。
     */
    expect(META_SRC).toContain("export const videoMetaCache = new Map<string, Promise<VideoMeta | null>>()");
    // 负向：函数体内不许再 new 一个 Map
    expect(META_SRC).not.toContain("const cache = new Map");
  });

  it("缓存有上限（跑一周的 webview 不会无限涨）", () => {
    expect(META_SRC).toContain("MAX_ENTRIES");
    // 淘汰逻辑真的在
    expect(META_SRC).toContain("videoMetaCache.delete(oldest.value)");
  });

  it("⭐ 永不 reject（`attachVideoEmbeds` 里是 fire-and-forget）", () => {
    // 一个未处理的 rejection 会在控制台炸一串红字，而「没封面」根本不是异常
    expect(META_SRC).toContain(".catch(() => null)");
  });

  it("全空 = `null`（调用方只该判一件事）", () => {
    expect(META_SRC).toContain("m.title || m.author || m.coverUrl ? m : null");
  });
});
