// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 同样的取舍见
//    `src/lib/ipc/command-args.test.ts` 的注释。而这个测试跑在 node 环境，
//    运行时没有任何问题，只是 tsc 不认识 `node:` 模块。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * ⚠️ 从 TS 那边拿上限，**不抄一个 500 进来** ——
 * 抄进来就变成「两处都写 500、谁都没错」，漂移时这条闸门反而测不出来。
 */
import { FIGURE_HEIGHT } from "./mermaid-figure";

/**
 * ⚠️⚠️ **为什么读 CSS 要走 `node:fs`，而不是 `import ... from "./bubble.css?raw"`**
 *
 * 实测（2026-11-16，四种形式**全部返回空字符串**）：
 *
 * | 写法 | 结果 |
 * |---|---|
 * | `import css from "./bubble.css?raw"` | `""` |
 * | `import css from "./bubble.css?inline"` | `""` |
 * | `import u from "./bubble.css?url"` | `""` |
 * | `import.meta.glob(..., { query: "?raw", eager: true })` | `""` |
 *
 * 根因：本项目装了 `@tailwindcss/vite`，它把 `.css` 的 transform 整个接走了。
 * ⚠️ 注意 `ipc/command-args.test.ts` 里那个 `import.meta.glob + ?raw` 的先例
 * **不能照搬到 CSS** —— 它读的是 `.rs` / `.ts`，没碰到这类 transform。
 *
 * 这正是这类坑的典型形状：工具静默给了一个「合法但空」的结果。
 * 幸好下面第一条用例就断言「真的读到了规则」，否则整套测试会全绿而什么都没测。
 */
const cssText = readFileSync(fileURLToPath(new URL("./bubble.css", import.meta.url)), "utf8");
if (!cssText) throw new Error("bubble.css 读出来是空的 —— 下面所有断言都会是假绿");

/**
 * 气泡里图片的**尺寸规约**（issue #578）。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 先读这段：这个文件**测不到什么**
 * ══════════════════════════════════════════════════════════════
 * 项目的 vitest 环境是 **node**（没有 jsdom / happy-dom），
 * `getBoundingClientRect()` 根本不存在 ⇒ 「800×600 渲染成多大」**在这里量不到**。
 *
 * 布局效果只能在真浏览器里验：本次改动是这么验的（数据见 issue #578 的实测表）——
 *
 * | 场景 | 改前 | 改后 |
 * |---|---|---|
 * | 800×600 | 77×58（cover 裁切） | 388×291（比例 1.333 保持） |
 * | 4000×3000 | 77×58 | 388×291 |
 * | 1000×4000 竖长 | 77×58 | 77×310（高度吃满 60vh） |
 * | 200×100 小图 | 77×58（**被放大**） | 200×100（不被放大） |
 * | `<p>字<img>字</p>` | 与文字同行 | 独占一行（图距段顶 30px） |
 *
 * ⇒ **本文件钉的是「CSS 里写了什么」，不是「浏览器排出什么」。**
 *    它防的是**回退**（有人手滑把 `height: 58px` 加回来 / 把 `block` 去掉），
 *    不证明效果。别把这里的绿灯当成布局已验证 —— 那是假绿。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么值得写（#299 同款病的第二次）
 * ══════════════════════════════════════════════════════════════
 * 同一个 `height: 58px` 咬过两次：
 *   · #299（2026-11-09）`.ProseMirror img { height: 58px }` 无差别命中
 *     ProseMirror 自动插入的零宽占位图，把两行段落撑成 81.9px；
 *   · #578（2026-11-16）`.md-body img { height: 58px }` 无差别命中气泡里
 *     **所有** markdown 图片，把 800×600 的原图裁成 77×58。
 *
 * 判据：**宽泛选择器 + 「本意是某个特定元素」= 必然踩雷。**
 * 消息落盘只有 markdown 一种格式，「用户粘贴的附件」和「agent 写的配图」
 * 序列化后长得一样 —— 语义在落盘那层就丢了，CSS 无从区分。
 */

/**
 * 从 CSS 文本里取出某条规则的声明表。
 *
 * 为什么手写而不是用 CSSOM：node 环境没有 `document` / `styleSheets`，
 * 而装 jsdom 要动 `package.json` + 锁文件（worktree 的 `node_modules` 是
 * 软链到主仓的，`npm install` 会写回主仓）。为一个断言的解析器不值得。
 *
 * ⚠️ 选择器按**行首锚点**精确匹配，不用 `includes`：
 *    本文件里还有 `.md-body img:not([src^="data:"])` 这条规则，
 *    用子串匹配会先撞上它，测出来的就不是主规则了。
 */
function declsOf(css: string, selector: string): Record<string, string> {
  // 先剥注释 —— CSS 注释可以出现在任何位置，注释里的 `height: 58px`
  // 不该被当成声明（本文件的注释里恰好就写了它）
  const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "");
  const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const re = new RegExp(`^[ \\t]*${escaped}[ \\t]*\\{([^}]*)\\}`, "m");
  const m = stripped.match(re);
  if (!m) throw new Error(`bubble.css 里找不到规则：${selector}`);
  const out: Record<string, string> = {};
  for (const piece of m[1].split(";")) {
    const i = piece.indexOf(":");
    if (i < 0) continue;
    const prop = piece.slice(0, i).trim().toLowerCase();
    if (prop) out[prop] = piece.slice(i + 1).trim();
  }
  return out;
}

const img = declsOf(cssText, ".md-body img");

/**
 * ⭐ 选项卡片之间的间距（legion-ask 的两个优化之一）。
 *
 * ══════════════════════════════════════════════════════════
 * ⚠️ 这里测的是「CSS 里写了什么」，**不证明看起来够不够宽**
 * ══════════════════════════════════════════════════════════
 * 12px 是不是有气口是**眼睛的判断**（煊看真机截图定的），这里测不到。
 *
 * 真浏览器实测（2026-11-20，渲一条含三个选项的消息）：
 *
 * | 卡片之间 getComputedStyle 的 margin-top | 塌陷后实际间距 |
 * |---|---|
 * | `8px`（改前） | 8px |
 * | `12px`（改后） | 12px |
 *
 * ⇒ 卡片的 margin **不会叠加成 24px** —— 相邻 `<p>` 会塌陷取大值。
 */
describe("选项卡片间距", () => {
  const optP = declsOf(cssText, ".md-body p:has(> .lg-ask-choice)");

  /** 前提行：解析器失手返回空对象时，下面的断言会假绿 */
  it("前提：解析器真的读到了这条规则", () => {
    expect(optP["margin"]).toBeDefined();
  });

  it("⭐ 走 --sp-3（12px）—— 8px 在真机上被判「挤」", () => {
    expect(optP["margin"]).toBe("var(--sp-3) 0");
  });

  /**
   * ⚠️ 别为了这一处把全局段落间距也放大。
   *
   * 12px 只该给**带边框的卡片**，普通正文段落继续保持 6px ——
   * 否则整篇消息都变松散，而且那个变化没人会想到是这里引起的。
   */
  it("全局段落间距没被顺手改掉", () => {
    expect(declsOf(cssText, ".md-body p")["margin"]).toBe("0");
    expect(declsOf(cssText, ".md-body p + p")["margin-top"]).toBe("6px");
  });

  it("⭐ 负向：写回 --sp-2，上面那条必须会红", () => {
    const bad = `.md-body p:has(> .lg-ask-choice) {\n  margin: var(--sp-2) 0;\n}`;
    const d = declsOf(bad, ".md-body p:has(> .lg-ask-choice)");
    expect(d["margin"]).toBe("var(--sp-2) 0");
    expect(d["margin"]).not.toBe("var(--sp-3) 0");
  });
});

describe("气泡图片尺寸规约（#578）", () => {
  /**
   * ⚠️ 这条是**其它所有断言的前提**，别删。
   *
   * 如果解析器失手返回了空对象，`expect(decls.height).not.toBe("58px")`
   * 会因为 `undefined !== "58px"` 而**通过** —— 那就是假绿。
   * 先用一条已知肯定存在的声明（`max-width: 100%`，改前改后都有）
   * 证明「我真的读到了这条规则」。
   */
  it("前提：解析器真的读到了 `.md-body img`（否则下面全是假绿）", () => {
    expect(Object.keys(img).length).toBeGreaterThanOrEqual(5);
    expect(img["max-width"]).toBe("100%");
  });

  it("⭐ 不许再写死高度 —— 58px 咬过两次了", () => {
    // 判据：任何固定像素高度都会让图被压成条（宽高比由内在比例推出来）
    expect(img["height"]).toBe("auto");
    expect(img["height"]).not.toMatch(/^\d+(\.\d+)?px$/);
  });

  it("必须有 max-height 上限 —— 否则竖长图能把气泡撑到无限高", () => {
    expect(img["max-height"]).toBeDefined();
    // 用 vh 而不是 px：窗口高度变了不该重新调这个数
    expect(img["max-height"]).toMatch(/vh$/);
  });

  it("⭐ 不裁切 —— 这条规则的本意不是缩略图", () => {
    expect(img["object-fit"]).not.toBe("cover");
    expect(img["object-fit"]).toBe("contain");
  });

  it("独占一行 —— 图被行内排版时才量不出真实宽高", () => {
    expect(img["display"]).toBe("block");
  });

  it("block 之后必须给 margin —— 否则紧贴上一行文字", () => {
    expect(img["margin"]).toBeDefined();
    expect(img["margin"]).not.toBe("0");
  });

  it("宽度保持 auto —— 小图不该被放大（200×100 变 388×194 就是错）", () => {
    expect(img["width"]).toBe("auto");
  });

  it("max-width: 100% 不能丢 —— 超宽图必须被容器宽度兜住", () => {
    expect(img["max-width"]).toBe("100%");
  });

  /**
   * 反向验证的**静态版**：证明上面那组断言真的会红。
   *
   * 光看源码里「现在是 auto」不算数 —— 得让解析器吃一份**改坏了的 CSS**，
   * 确认每条断言都能把它揪出来。这是「护栏被撞红才是证据」的落地。
   */
  it("⭐ 负向：把 58px 塞回去，高度那两条必须同时失败", () => {
    const bad = `.md-body img {
      max-width: 100%;
      height: 58px;
      display: inline;
      object-fit: cover;
    }`;
    const d = declsOf(bad, ".md-body img");
    expect(d["height"]).toBe("58px");
    expect(d["height"]).not.toBe("auto"); // 「不许固定高度」会红
    expect(d["height"]).toMatch(/^\d+(\.\d+)?px$/); // 像素判据会红
    expect(d["max-height"]).toBeUndefined(); // 「必须有上限」会红
    expect(d["display"]).not.toBe("block"); // 「独占一行」会红
    expect(d["object-fit"]).toBe("cover"); // 「不裁切」会红
  });

  it("选择器按行首锚定 —— 不会误取 `img:not([src^=\"data:\"])` 那条", () => {
    const other = declsOf(cssText, '.md-body img:not([src^="data:"])');
    expect(other["cursor"]).toBe("pointer");
    // 主规则里没有 cursor —— 两条确实是分开的规则
    expect(img["cursor"]).toBeUndefined();
  });
});

/**
 * ══════════════════════════════════════════════════════════════
 * mermaid 骨架高度（#693 续，2026-11-20）
 * ══════════════════════════════════════════════════════════════
 *
 * ## 这条闸门守的是什么
 *
 * 煊 2026-11-20 真机报的：
 * 「每次切过来骨架高度比较小，加载出来的 mermaid 比较大，
 *   那么 mermaid card 就会长高，然后我的滚动条也跟着被移动上去了。」
 *
 * ⇒ **骨架高度 < 图高 = 长高 = 把用户在读的内容推走。**
 *
 * 判据只有一条：**骨架高度必须等于图的高度上限。**
 * 图的显示高被 `maxHeight = FIGURE_HEIGHT` 钳住，所以取同一个值
 * 就能保证「骨架 → 图」这一步**只可能缩回，永不长高**。
 *
 * ⚠️ 这是**跨文件**的一致性问题（CSS 一个数、TS 一个数），
 *    正是那种「改一处忘一处、然后在真机上才炸」的形状 ——
 *    所以它值得一条闸门，而不是只写注释。
 *
 * ## 这个文件量不到什么（如实写）
 *
 * 项目 vitest 是 node 环境，没有布局引擎 ⇒ **量不到「滚动条到底动没动」**。
 * 这里只证明「CSS 里写的数等于 TS 里的上限」，属于**必要条件**。
 * 滚动行为本身要在真浏览器 / 真窗口里看（本次实测数据见 issue #693）。
 */
describe("mermaid 骨架高度（#693）", () => {
  const sel = '.lg-figure-body[data-state="loading"]';
  const skel = declsOf(cssText, sel);

  it("前提：真的读到了 loading 态那条规则（否则下面全是假绿）", () => {
    expect(Object.keys(skel).length).toBeGreaterThan(0);
  });

  it("⭐ 骨架高 == 图的高度上限 —— 这是「永不长高」的唯一取法", () => {
    expect(skel["height"]).toBe(`${FIGURE_HEIGHT}px`);
  });

  /**
   * 把上面那条换成「大于等于」就没牙了：`600px` 也能过，
   * 但它会让每张矮图多缩 100px。判据要卡死具体值。
   */
  it("不是「够大就行」—— 必须是那个精确值", () => {
    const px = Number.parseInt(skel["height"] ?? "", 10);
    expect(Number.isNaN(px)).toBe(false);
    expect(px).toBe(FIGURE_HEIGHT);
    expect(px).not.toBeGreaterThan(FIGURE_HEIGHT);
  });

  it("⭐ 负向：塞回 300px，上面两条必须同时变红", () => {
    const bad = `${sel} { height: 300px; }`;
    const d = declsOf(bad, sel);
    // 前提：负向样本真的被解析出来了（否则下面两条红得毫无意义）
    expect(d["height"]).toBe("300px");
    // ↓ 「骨架高 == 上限」那条会红
    expect(d["height"]).not.toBe(`${FIGURE_HEIGHT}px`);
    // ↓ 「必须是那个精确值」那条也会红
    expect(Number.parseInt(d["height"], 10)).not.toBe(FIGURE_HEIGHT);
  });
});

/**
 * ⭐ 视频卡（#719 第二刀）—— **横卡骨架 + 播放键盖在封面上**。
 *
 * ⚠️ 跟本文件其它条目一样的边界：这里钉的是「CSS 里写了什么」，
 * **不证明浏览器排出什么**。真正的观感（88px 高度、半透明会不会太淡）
 * 只能真机看 —— 这一组防的是**回退**：有人把 16:9 加回 `.lg-video-cover`、
 * 或者把播放键改成排在旁边。
 */
describe("视频卡：横卡骨架 + 播放键盖在封面上（#719）", () => {
  it("缩略图槽是固定宽度（封面晚到也不许重排）", () => {
    const d = declsOf(cssText, ".md-body .lg-video-thumb");
    expect(d["width"]).toBe("128px");
    expect(d["flex"]).toBe("0 0 auto");
    // ⭐ 有它才装得下绝对定位的封面 / 播放键 / 时长角标
    expect(d["position"]).toBe("relative");
  });

  /**
   * ⭐ 缩略图槽**不能**用 `aspect-ratio` 定高（2026-11-24 煊报「封面没拉伸铺满」）。
   *
   * ## 真浏览器实测（本文件测不到，数据在这里）
   *
   * 卡片 418×96，缩略图槽：
   *
   * | 写法 | 槽的高 | 结果 |
   * |---|---|---|
   * | `width: 128px; aspect-ratio: 16/9` | **72** | 左侧下半 24px 一直露卡片底色 |
   * | 去掉 ratio，交给 stretch | **74**（= cover 高） | 跟上文字列一样高 |
   *
   * 机制：`aspect-ratio` 让交叉轴尺寸**由比例算出 ⇒ 不再是 `auto`**，
   * 而 flex 的 `align-items: stretch` **只在交叉轴为 `auto` 时生效** ⇒ 拉不动。
   *
   * ⇒ 这里钉的就是那个坑：谁把 `aspect-ratio` 加回来，上面那条「铺满」就必须红。
   */
  it("⭐ 负向：缩略图槽不许用 `aspect-ratio` 定高（它会压掉 stretch）", () => {
    const d = declsOf(cssText, ".md-body .lg-video-thumb");
    expect(d["aspect-ratio"]).toBeUndefined();
    // 正面要求：高度得能跟着卡片长
    expect(d["align-self"]).toBe("stretch");
    /**
     * `min-height` 是没封面、也没文字时的 16:9 底线 ——
     * 没有它，卡片会塔成一条缝。
     */
    expect(d["min-height"]).toBe("72px");
  });

  /**
   * ⭐ 卡内的图**不继承正文图片的排版**（2026-11-24 同一个截图报）。
   *
   * `.md-body img` 的 `margin: var(--sp-2) 0`（8px）会无差别命中卡片里的
   * 封面图 —— 实测把封面往下顶 8px，底部溢出被槽的 `overflow: hidden` 裁掉。
   * `border-radius` 同理（卡片自己已经圆角 + overflow 裁了）。
   *
   * ⚠️ 这是**容器级**规则，不是逐个类重置：将来卡里再长出新图不用再想一遍。
   */
  it("⭐ 卡内图片要重置正文 img 的 margin（否则封面被顶偏 8px）", () => {
    const d = declsOf(cssText, ".md-body .lg-video-embed img");
    expect(d["margin"]).toBe("0");
    expect(d["border-radius"]).toBe("0");
    /**
     * ⚠️ 前提：正文那条真的有 margin —— 否则「需要重置」这件事本身不存在，
     *    上面两条就成了测一个假问题。
     */
    expect(img["margin"]).toBe("var(--sp-2) 0");
  });

  it("封面是 object-fit: cover（不拉变形）", () => {
    const d = declsOf(cssText, ".md-body .lg-video-cover-img");
    expect(d["object-fit"]).toBe("cover");
    expect(d["position"]).toBe("absolute");
  });

  it("⭐ 播放键绝对定位居中 + 不吃事件", () => {
    const d = declsOf(cssText, ".md-body .lg-video-play");
    expect(d["position"]).toBe("absolute");
    expect(d["transform"]).toBe("translate(-50%, -50%)");
    /**
     * ⚠️ 必须有 `pointer-events: none`：否则点在三角上的事件 target 是这个
     *    `<span>`，hover 态和点击目标都多绕一层。
     */
    expect(d["pointer-events"]).toBe("none");
  });

  it("⭐ 播放键用相对色，不写死黑白", () => {
    const d = declsOf(cssText, ".md-body .lg-video-play");
    expect(d["background"]).toContain("var(--foreground)");
    expect(d["color"]).toBe("var(--background)");
    // 写死 `rgba(0,0,0,.45)` 会在暗主题的亮封面上看着像个洞
    expect(d["background"]).not.toMatch(/#[0-9a-fA-F]{3,8}/);
    expect(d["color"]).not.toMatch(/#[0-9a-fA-F]{3,8}/);
  });

  it("⭐ 负向：`.lg-video-cover` **不再**带 `aspect-ratio`", () => {
    const d = declsOf(cssText, ".md-body .lg-video-cover");
    /**
     * 第一版把 cover 和 frame 绑在同一个 `aspect-ratio: 16/9` 上，于是
     * 820px 宽的气泡里卡片高 426px —— 实测反馈「一张白卡，真的不知道是什么」。
     *
     * ⇒ 这条负向断言防的就是有人「顺手统一一下」把它加回去。
     */
    expect(d["aspect-ratio"]).toBeUndefined();
  });

  it("iframe 仍然是 16:9（点击后的播放器尺寸）", () => {
    const d = declsOf(cssText, ".md-body .lg-video-frame");
    expect(d["aspect-ratio"]).toBe("16 / 9");
  });

  it("文本列要 min-width: 0（否则 ellipsis 不生效）", () => {
    const d = declsOf(cssText, ".md-body .lg-video-body");
    expect(d["min-width"]).toBe("0");
  });

  it("⭐ `<span>` 根元素仍当 flex 容器用（标签 ≠ 盒子模型）", () => {
    /**
     * 卡片根元素必须是 `<span>`（能合法待在 `<p>` 里，见 `video-embed.ts`），
     * 但布局照旧是 flex column —— 有人看到 `display: flex` 会觉得「那不如用 div」，
     * 那就把 HTML 内容模型又踩回去了。
     */
    const d = declsOf(cssText, ".md-body .lg-video-embed");
    expect(d["display"]).toBe("flex");
    expect(d["flex-direction"]).toBe("column");
  });

  it("iframe 是 `display: block`（绕开 inline 基线间隙）", () => {
    const d = declsOf(cssText, ".md-body .lg-video-frame");
    expect(d["display"]).toBe("block");
  });
});
/**
 * 视频**文件**卡的样式（#962，`lib/markdown/video-file.ts`）。
 *
 * ⚠️ 这里测不到「长多大」—— node 环境没有 `getBoundingClientRect`。
 * 能测的只有**声明存不存在**，而下面这几条恰好都是「漏了会静默坏」的那种：
 * 一块多出来的基线间隙、一张按比例算歪的盒子、一个什么都不说的黑框。
 */
describe("视频文件卡（#962）", () => {
  /**
   * ⚠️ `<video>` 是 inline 替换元素 ⇒ 不写 `display: block` 就会吃基线间隙
   * （同 `.md-body img` 2026-10-31 那条、`.lg-video-frame` 那条）。
   * 这个病没有报错、没有红，只有「底下一小条空隙」，靠看图才发现。
   */
  it("⭐ `<video>` 必须 display: block（否则吃基线间隙）", () => {
    const d = declsOf(cssText, ".md-body .lg-vfile-player");
    expect(d["display"]).toBe("block");
  });

  it("`<video>` 按 16:9 算高，且有 max-height 兜住竖屏视频", () => {
    const d = declsOf(cssText, ".md-body .lg-vfile-player");
    expect(d["aspect-ratio"]).toBe("16 / 9");
    expect(d["max-height"]).toBe("60vh");
  });

  /**
   * ⭐ 播不了时**不能留一块黑框**（三种现场：文件被删 / 扩展名对但容器是 mov /
   * 远程 404 —— 黑框下长得一模一样，用户只会觉得「这软件的视频坏了」）。
   */
  it("⭐ 降级文字要 display: block（它替掉的是整块播放器）", () => {
    const d = declsOf(cssText, ".md-body .lg-vfile-failed");
    expect(d["display"]).toBe("block");
  });

  /**
   * ⚠️ 占位是 `inline` —— 它住在 `<p>` 里，跟旁边文字同一行。
   * 写成 block 会让「一句话里夹个视频占位」把段落劈成两段。
   */
  it("占位保持 inline（它住在 `<p>` 里）", () => {
    const d = declsOf(cssText, ".md-body [data-video-file]");
    expect(d["display"]).toBe("inline");
  });
});

/**
 * 音频卡的样式（#1495）。
 *
 * ⚠️ 最关键的一条：**音频播放器不能挂 `.lg-vfile-player`** —— 那个类带
 * `aspect-ratio: 16 / 9` + `max-height: 60vh`（给视频黑边算的），套在
 * `<audio>` 上会撑出一个空的 16:9 大盒子。
 *
 * ⚠️ 这里钉不住「`createPlayer()` 真选了另一个类」（那要真 DOM）；
 * 能钉住的是「两条规则是分开的」+「音频那条没有 aspect-ratio」。
 * 谁把 audio 挂到 video 类上，视觉立刻坏 —— 真机一眼可见。
 */
describe("音频卡（#1495）", () => {
  it("⭐ 音频播放器有自己的规则：display block + width 100%", () => {
    const d = declsOf(cssText, ".md-body .lg-vfile-player-audio");
    expect(d["display"]).toBe("block");
    expect(d["width"]).toBe("100%");
  });

  /**
   * ⭐ 反面判据：视频的 16:9 **绝对不许漏到音频这条来**。
   * 漏了的话 `<audio>` 会变成一个空大盒子（不是黑框，是更怪的空白）。
   */
  it("⭐ 音频播放器**没有** aspect-ratio / max-height（那是给视频算的）", () => {
    const d = declsOf(cssText, ".md-body .lg-vfile-player-audio");
    expect(d["aspect-ratio"]).toBeUndefined();
    expect(d["max-height"]).toBeUndefined();
  });

  it("视频播放器的 16:9 还在（别为了音频把它删了）", () => {
    const d = declsOf(cssText, ".md-body .lg-vfile-player");
    expect(d["aspect-ratio"]).toBe("16 / 9");
  });

  it("音频图标不继承 `▶` 的 padding-left（`♪` 本身就居中）", () => {
    const d = declsOf(cssText, '.md-body .lg-video-thumb[data-media="audio"] .lg-video-play');
    expect(d["padding-left"]).toBe("0");
  });
});

/**
 * ⭐ 列表标记（2026-12-07）—— 「`- x` 渲染成缩进的无点文字」。
 *
 * ══════════════════════════════════════════════════════════════
 * 这条闸门在防什么
 * ══════════════════════════════════════════════════════════════
 * `app.css` 有一条全局 `ul, ol, menu { list-style: none }`（2026-11-11 给
 * shadcn 的 `Sidebar.Menu` 去小黑点加的）。那条注释的「影响面」写的是
 * 「全仓只有 PartnersSection 用过 `<ul>`… 没有其他地方依赖默认圆点」——
 * **那天是真的，后来 markdown 渲染开始产 `<ul><li>` 就不成立了**。
 *
 * 于是 `- 无序项` 渲染成「缩进 20px、标记位置空着」的一行行文字，
 * 看起来像排版坏了。这个 bug 从「全局归零」那天起一直存在，
 * 只是没有人把它和列表联系起来 —— **全局规则的影响面是会过期的**。
 *
 * ⚠️ 修法必须是「只在 `.md-body` 里把标记要回来」。
 *    直接删掉 app.css 那条全局规则是错的：侧栏的小黑点会一起回来。
 *    所以最后一条用例专门盯着 app.css，防止有人这么「修」。
 */
describe("列表标记（2026-12-07）", () => {
  /**
   * ⚠️ **这里不能用上面那个 `declsOf`** —— 它只取**第一条**匹配的规则。
   *
   * `.md-body ol` 在本文件里出现两次：一次在合并规则里
   * （`.md-body ul,` / `.md-body ol { margin; padding-left }`），
   * 一次是下面单独给 `list-style` 的。`declsOf` 会先撞上合并那条，
   * 于是 `list-style` 读出来是 `undefined` —— **被测代码是对的，
   * 尺子只量了半条**。（这条是本次实测踩到的：断言红在「找不到」，不在「值不对」。）
   *
   * 真实浏览器里同名规则是**层叠合并**的，所以这里也按合并取：
   * 后出现的覆盖先出现的，跟 CSS 一致。
   */
  function declsMerged(css: string, selector: string): Record<string, string> {
    const stripped = css.replace(/\/\*[\s\S]*?\*\//g, "");
    const escaped = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const re = new RegExp(`^[ \\t]*${escaped}[ \\t]*\\{([^}]*)\\}`, "gm");
    const out: Record<string, string> = {};
    let hit = 0;
    for (const m of stripped.matchAll(re)) {
      hit++;
      for (const piece of m[1].split(";")) {
        const i = piece.indexOf(":");
        if (i < 0) continue;
        const prop = piece.slice(0, i).trim().toLowerCase();
        if (prop) out[prop] = piece.slice(i + 1).trim();
      }
    }
    if (!hit) throw new Error(`bubble.css 里找不到规则：${selector}`);
    return out;
  }

  /**
   * 前提：两件事都要成立，否则下面全是假绿 ——
   * ① 新规则读得到（`list-style`）；
   * ② **合并真的把两条规则叠起来了**：`.md-body ol` 的 `padding-left`
   *    住在第 118 行那条合并规则里、`list-style` 住在第 148 行，
   *    合并后两个键必须同时在场。（`ul` 那边命中不了合并规则 ——
   *    它那行是 `.md-body ul,`，带逗号，按行首锚定本来就该不匹配。）
   */
  it("前提：解析器读到了新规则，且同名规则真的按层叠合并了", () => {
    const ul = declsMerged(cssText, ".md-body ul");
    expect(ul["list-style"]).toBeDefined();
    const ol = declsMerged(cssText, ".md-body ol");
    expect(ol["padding-left"]).toBe("20px"); // 来自合并规则那一块
    expect(ol["list-style"]).toBe("decimal"); // 来自新加那一块
  });

  it("⭐ 无序列表是 disc、有序列表是 decimal", () => {
    expect(declsMerged(cssText, ".md-body ul")["list-style"]).toBe("disc");
    expect(declsMerged(cssText, ".md-body ol")["list-style"]).toBe("decimal");
  });

  it("嵌套换形状 —— 两层都是圆点就分不出层级", () => {
    expect(declsMerged(cssText, ".md-body ul ul")["list-style"]).toBe("circle");
    expect(declsMerged(cssText, ".md-body ul ul ul")["list-style"]).toBe("square");
    expect(declsMerged(cssText, ".md-body ol ol")["list-style"]).toBe("lower-alpha");
  });

  /**
   * ⚠️ 任务列表**必须是 none**：它的方框是 `span.md-task-box` 画的，
   * 再长一个圆点就是「• ☑ 已完成」两个记号。
   *
   * 这条不是形式检查 —— `.md-body ul`（0,1,1）和 `.md-body .md-tasklist`
   * （0,2,0）是**靠 specificity 打架**的，谁赢没有报错、只有长得对不对。
   */
  it("⭐ 任务列表不能长出圆点（`- [x]` 的方框是 span 画的）", () => {
    expect(declsMerged(cssText, ".md-body .md-tasklist")["list-style"]).toBe("none");
  });

  it("⭐ 负向：把 none 写回 `.md-body ul`，上面几条必须会红", () => {
    const bad = `.md-body ul {\n  list-style: none;\n}`;
    expect(declsOf(bad, ".md-body ul")["list-style"]).toBe("none");
    expect(declsOf(bad, ".md-body ul")["list-style"]).not.toBe("disc");
  });

  /**
   * ⭐ 全局归零**不许被顺手删掉** —— 那是给侧栏菜单去小黑点的。
   *
   * 判据：这条 bug 的修法只能是「在 `.md-body` 里要回来」，
   * 不能是「把全局规则去掉」。
   */
  it("⭐ app.css 的全局 `ul, ol, menu { list-style: none }` 还在（别用删全局来修这个 bug）", () => {
    const appCss = readFileSync(fileURLToPath(new URL("../../app.css", import.meta.url)), "utf8");
    const d = declsOf(appCss, "ul,\n  ol,\n  menu");
    expect(d["list-style"]).toBe("none");
  });
});

/**
 * ══════════════════════════════════════════════════════════════
 * 表格横向滚动（2026-12-07）
 * ══════════════════════════════════════════════════════════════
 *
 * 病的形状（**静默失效**，不报错、不报红）：
 *
 * `#1326` 给表格加了滚动容器 `.md-table { overflow-x: auto }`，
 * 但里面的 `table` 一直是默认 `width: auto` —— **在受限容器里它是
 * shrink-to-fit**，永远不会比容器宽 ⇒ 外层 `overflow-x` 从来没有
 * 东西可滚，是**死代码**。宽表的结果是被压扁 + 硬断行，而不是滚动。
 *
 * 真浏览器实测（2026-12-07，快通道 1471 量 DOM）：
 *
 * | | 容器 clientWidth | table 宽 | scrollWidth − clientWidth | 能滚 |
 * |---|---|---|---|---|
 * | 改前（`width: auto`） | 438px | 438px | 0 | ❌ |
 * | 改后（`max-content`） | 438px | 1241px | **803px** | ✅ |
 *
 * ⚠️⚠️ **这个文件测不到上面那张表。**
 *
 * vitest 环境是 `node`（**没装 jsdom / happy-dom**，`getBoundingClientRect`
 * 和 `scrollWidth` 根本不存在）—— 和本文件开头图片那段的处境一模一样。
 * 所以这里钉的是**「CSS 里写了什么」**，防的是回退（谁把 `max-content`
 * 删了 / 换回 `auto`）。**别把这里的绿灯当成「滚动已验证」—— 那是假绿。**
 * 真布局由 CDP 实测 + PR 里的数字背书。
 */
describe("表格横向滚动（2026-12-07）", () => {
  /**
   * ⚠️ 选择器是 `:is(.md-body, .md-doc) .md-table` —— **不是 `.md-body .md-table`**。
   *
   * 改名前这两条会直接报「找不到规则」而不是静默通过，
   * 这是有意留的：选择器本身就是判据对象（漏一个渲染面 = 那个面不滚），
   * 所以它改名了，判据必须跟着改名——而不是盲目改成 includes 让它继续绿。
   */
  const SEL = ":is(.md-body, .md-doc) .md-table";

  /** 外层滚动容器（#1326 加的） */
  const wrap = declsOf(cssText, SEL);
  /** ⭐ 本次修的那条：`table` 自己的宽度 */
  const table = declsOf(cssText, `${SEL} > table`);

  /**
   * 前提：解析器真的读到了**这一条**规则。
   *
   * 没有它的话，`declsOf` 一旦失手（选择器写错、规则被挪进注释里），
   * 下面两条 `toBe` 会拿 `undefined` 去比 —— 这里会红，不至于假绿。
   * 但显式列出来，是为了让「量错对象」和「值不对」分得开。
   */
  it("前提：解析器读到了 `.md-table > table` 这条规则", () => {
    expect(table["margin"]).toBe("0"); // 已知会有的声明，证明规则真被取到
  });

  /**
   * ⭐ 核心：表格按**内容**宽度长，而不是缩到容器宽。
   *
   * `max-content` 是那个「让 table 不再 shrink-to-fit」的开关 ——
   * 少了它，外层 `overflow-x: auto` 永远是死代码（本次病的根）。
   */
  it("⭐ table 是 width: max-content —— 少了它外层 overflow 就是死代码", () => {
    expect(table["width"]).toBe("max-content");
  });

  /**
   * ⭐ 配对的一半：窄表不许被撑过头。
   *
   * 只有 `max-content` 时，窄表会缩到**内容宽**（比容器窄）——
   * 那本身没问题；但内容**比容器窄一点点**时，表格会贴着左边缘、
   * 右边留一道空，看起来像没排满。
   * `min-width: 100%` 让它「至少占满一行」，跟改前的观感一致。
   *
   * ⚠️ 这两句是**一对**，删任何一句都不行（跟外层那对 `fit-content`
   *    + `max-width` 同一个道理，见 bubble.css 的注释）。
   */
  it("⭐ table 是 min-width: 100% —— 窄表至少占满一行", () => {
    expect(table["min-width"]).toBe("100%");
  });

  /**
   * 防回退：`width: auto` 一旦写回来，上面第一条立刻红。
   * 这条单列出来，是因为它是**病的原名**——写 `auto` 的人多半是
   * 「为了让表格别撑破容器」，正好撞在病根上。
   */
  it("⭐ 负向：table 的 width 不许是 auto / 100%", () => {
    expect(table["width"]).not.toBe("auto");
    expect(table["width"]).not.toBe("100%");
  });

  /**
   * 外层那对**配对**声明，删任何一句都会坏：
   *  · 只有 `fit-content` ⇒ 宽表把消息撑破（外层不再收窄）
   *  · 只有 `max-width`   ⇒ 窄表被摊成 `max-width` 那么宽
   */
  it("外层仍是 fit-content + max-width: 100% + overflow-x: auto（三件套）", () => {
    expect(wrap["width"]).toBe("fit-content");
    expect(wrap["max-width"]).toBe("100%");
    expect(wrap["overflow-x"]).toBe("auto");
  });

  /**
   * ⭐⭐ **两个渲染面都要吃到**（2026-12-07 追加）。
   *
   * `.md-body` = 聊天气泡 / 便条卡片；`.md-doc` = 文档阅读器。
   * 两边用**同一个** `renderBubbleMarkdown`，都产出 `<div class="md-table">`。
   * 但原来这里只写了 `.md-body` ⇒ 文档阅读器里的 `.md-table` 是个裸 div：
   * 实测 `overflow-x: visible`、溢出 0、**滚不动**。同一个病的第三个面。
   *
   * 判据直接咬选择器文本：`：is(` 里必须**同时**有两个前缀。
   * 写回单一 `.md-body` ⇒ 这条立刻红。
   */
  it("⭐⭐ 选择器同时覆盖 .md-body 和 .md-doc（漏一个面 = 那个面不滚）", () => {
    // 前提：得真找到那条规则（declsOf 找不到会抛，这里的 wrap 已经证明了）
    expect(wrap["overflow-x"]).toBe("auto");
    // 核心：`：is(...)` 里两个前缀必须都在
    const isBlock = cssText.match(/:is\(([^)]*)\)\s*\.md-table\s*\{/);
    expect(isBlock, "没找到 `：is(...) .md-table {}` 形式的选择器").not.toBeNull();
    const prefixes = isBlock![1];
    expect(prefixes).toContain(".md-body");
    expect(prefixes).toContain(".md-doc");
  });

  /**
   * 负向：**定义源唯一** —— `.md-table` 的滚动能力只在 `bubble.css` 定义一处，
   * 文档阅读器（`MarkdownView.svelte`）不允许再自己写一份。
   *
   * ⚠️ 第一版这条写成了「整个文件不许出现 `overflow-x`」，**自己红了** ——
   * 而那个 `overflow-x: auto` 属于 `.md :global(pre)`（代码块横滚，正确且必要）。
   * 那是典型的「尺子量错对象」：想锁表格，量到了代码块。
   * 改成咬 `md-table` 这个类名本身。
   *
   * `MarkdownView` 可以继续管表格的**内观**（边框 / 底色 / padding 那些
   * `:global(table)` 规则），但**滚动容器**归 bubble.css。
   */
  it("负向：MarkdownView 不再自己写一份 .md-table 滚动（单一定义源）", () => {
    const view = readFileSync(
      fileURLToPath(new URL("../components/MarkdownView.svelte", import.meta.url)),
      "utf8",
    );
    expect(view).not.toContain("md-table");
  });
});
