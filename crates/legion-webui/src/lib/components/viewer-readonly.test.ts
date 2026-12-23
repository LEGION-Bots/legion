/**
 * ⭐⭐ **viewer 链只读护栏**（#1023 第 4 步）。
 *
 * ## 钉的是一条定位，不是一条样式
 *
 * 煊 2026-11-25 拍定：
 *
 * > legion-show 本身就是给 agent 一个能够展示文档报告给用户的窗口。我们只做 quicklook。
 * > 用户想编辑，点「外部打开」用系统默认程序去编辑。
 *
 * ⇒ 六档 viewer + 宿主 `DocApp` 里**不许出现可写控件**。
 *
 * ## 为什么需要它（不是「现在没有就不用钉」）
 *
 * `editing` 这个字段名天生让人误读 —— 它是**标注用的副本路径**，原件永不被改，
 * 跟「在编辑文档」毫无关系。看它一眼就想顺手加个 editable，那一刻 quicklook
 * 就变成「半个编辑器」：保存、冲突、undo、编码，每一件都不是这个窗口的活。
 *
 * 判据得钉在**结构**上：不是「我们记得不做」，是「做了就红」。
 *
 * ## ⭐ 清单从哪来：`viewer-registry.ts` 那张表，不是我列的人名
 *
 * 「六档 viewer」这件事的单一事实源是 `document/viewer-registry.ts` 里的 `VIEWERS` 表
 * （每个 viewer id 一行，写着它用哪个 `component`）。**这里从那张表解析出组件名**，
 * 而不是自己抄一份名单 —— 抄的名单会过期，而过期的护栏最坏：它绿着，但守的不是现在的东西。
 *
 * 新加一档 viewer ⇒ 必须往 `VIEWERS` 里注册（否则 `viewerFor()` 返回 null、
 * `viewer-registry.test.ts` 先红）⇒ 它自动进本文件的判据，不用改这里。
 *
 * ## ⚠️ 测不到什么（别假装覆盖了）
 *
 * - **运行期被 `{@html}` 插进来的内容**：md 正文里写 `<textarea>`，marked 会原样渲染出来。
 *   本文件扫的是**组件源码**，不是渲染结果 —— 那条路属于 `html` 层的消毒，不在这层。
 * - **`<svelte:element this="input">`**：动态标签名躲得过正则（当前仓里 0 处）。
 * - **第三方内部**：`pdf.js` 的文本层若带 `contenteditable`，源码里看不见，只有真机能验。
 */
import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 dock.test.ts）
import { readFileSync } from "node:fs";

/** ⚠️ 用 `import.meta.url` 相对定位，不用 `process.cwd()`（CI 里踩过）。 */
const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/**
 * 剥注释 —— **必须**，这个仓的注释很厚，而且大段复述代码。
 *
 * 现成证据：`MarkdownInput.svelte` 的注释里写着 `<textarea>` / `<input>` 十来次
 * （讲设计取舍），真控件只有 2 个。不剥的话扫描器分不清它数到的是代码还是散文。
 *
 * ## ⚠️ 只剥「块注释 + 整行 `//`」，行尾 `//` 刻意不动
 *
 * 行尾注释里也可能写着 `<textarea>`，不剥 ⇒ 计数偏大 ⇒ **假红**（删注释就好）。
 * 反过来若为了消掉这种假红把行尾一刀切，`https://…` 这类字符串会被截断 ⇒ 可能**假绿**。
 *
 * **宁可假红，不可假绿。** 这是本文件唯一的取舍。
 */
const stripComments = (src: string) =>
  src
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/^\s*\/\/.*$/gm, "");

/**
 * 四个可写入口。
 *
 * ⚠️ **大小写不敏感是故意的**：`<Input>` / `<Textarea>` 是 shadcn 的 Svelte 组件
 * （`LoginPage` / `HotkeyPanel` 就在用），它们渲染出来**就是真输入框**。
 * 只认小写原生标签的话，viewer 里写一句 `<Input />` 就能大摇大摆过去 —— 那是最典型的假绿。
 *
 * 用**计数**不用「有没有」：只查出现与否的话，注入第一个会被抓到，注入第二个就抓不到了
 * —— 判据会随着时间悄悄变松。
 */
const WRITABLE: Array<[string, RegExp]> = [
  ["<textarea>", /<textarea\b/gi],
  /**
   * ⭐ 认得命名空间组件写法 `<InputGroup.Input>`（不是放宽，是补口径）。
   *
   * shadcn 把 input 收进 `InputGroup` 后，模板里写的是 `<InputGroup.Input>`。
   * 旧正则 `/<input\b/` 匹配不到它 —— `Input` 前面是点号，不是 `<`。
   * 1468 号需求把搜索框换成 InputGroup 后这条就假红（DocApp 明明只有
   * 一个搜索框，却数出 0 个 input）。`(?:[\w-]+\.)?` 只多认「组件名.」
   * 这一段，Root/Addon/textarea 都不含 `input`，仍不计入 —— 判据没松。
   */
  ["<input>", /<(?:[\w-]+\.)?input\b/gi],
  ["contenteditable", /contenteditable\b/gi],
  ["element.contentEditable =", /\.contentEditable\s*=/g],
];

const writableHits = (src: string) =>
  WRITABLE.flatMap(([name, re]) => Array.from({ length: src.match(re)?.length ?? 0 }, () => name));

const writableCount = (src: string) => writableHits(src).length;

// ─────────────────────────────────────────────────────────────
// 一、尺子先验
// ─────────────────────────────────────────────────────────────

describe("扫描器本身（尺子先验）", () => {
  /**
   * ⭐ 正对照：用聊天输入框 —— 它**必须**有可写控件（那就是让人打字的地方）。
   *
   * 没有这一条，下面那些 `toEqual([])` 全可能是**空转的**：
   * 正则写错、文件没读到、剥离把整份源码吃光 —— 任一种都是全 0 全绿。
   */
  it("认得可写控件：聊天输入框里有（它不是 viewer，本来就该有）", () => {
    const hits = writableHits(stripComments(read("./MarkdownInput.svelte")));
    expect(hits.length, "扫描器连输入框都数不到 ⇒ 下面的 0 全是假绿").toBeGreaterThan(0);
    expect(hits).toContain("<textarea>");
    expect(hits).toContain("<input>");
  });

  /**
   * ⭐⭐ 剥离的**双向**证：剥之前远比剥之后多，且剥完还剩得下。
   *
   * 一个断言同时证明两件事：剥离真的发生了（否则前后一样多），
   * 而且没有剥过头（否则可能是把整份源码吃光了）。
   *
   * `MarkdownInput.svelte` 天生适合当样本：注释里十来处关键字，真控件 2 个。
   */
  it("⭐ 剥注释真的在干活（前后差 ≥ 3，且剥完还剩得下）", () => {
    const raw = read("./MarkdownInput.svelte");
    const stripped = stripComments(raw);
    expect(
      writableCount(raw) - writableCount(stripped),
      "剥前剥后差不多 ⇒ 剥离没生效（块注释 / 整行 // 没被去掉）",
    ).toBeGreaterThanOrEqual(3);
    expect(writableCount(stripped), "剥完一个都不剩 ⇒ 剥过头了").toBeGreaterThan(0);
  });

  it("⭐ 认得 InputGroup.Input 命名空间写法（1468 搜索框换组件后补的口径）", () => {
    // 正对照：`<InputGroup.Input>` 渲染出来就是真 input，必须数到 1
    expect(writableCount(stripComments("<InputGroup.Input bind:value />"))).toBe(1);
    expect(writableHits(stripComments("<InputGroup.Input />"))).toContain("<input>");
    // 负对照：同组的 Root / Addon 不是输入控件，不能因为前缀就误伤
    expect(writableCount(stripComments("<InputGroup.Root>"))).toBe(0);
    expect(writableCount(stripComments("<InputGroup.Addon>x</InputGroup.Addon>"))).toBe(0);
    // 变体：原生 / shadcn 简写 / 命名空间，三种写法都认，且各只算 1
    expect(writableCount(stripComments("<input />"))).toBe(1);
    expect(writableCount(stripComments("<Input />"))).toBe(1);
  });

  it("明确记下盲区：动态标签名挡不住（不是「应该能挡」）", () => {
    // 写在这里，免得下一个人以为这一层是全覆盖的
    expect(writableCount(stripComments('<svelte:element this="input" />'))).toBe(0);
  });
});

// ─────────────────────────────────────────────────────────────
// 二、viewer 链 = 0（清单从 registry 那张表推）
// ─────────────────────────────────────────────────────────────

const REGISTRY = "../../lib/document/viewer-registry.ts";

/**
 * 从 `VIEWERS` 表里解析出组件名。
 *
 * 锚的是 `component: () => import("$lib/components/XxxView.svelte"),` 这个形状
 * （#1451 改成 loader 了）—— 类型声明里那行是
 * `component: () => Promise<{ default: Component<any, any, any> }>;`，没有组件名，不会误命中。
 */
const registryComponents = (): string[] => {
  const src = stripComments(read(REGISTRY));
  return [
    ...src.matchAll(/^\s*component:\s*\(\)\s*=>\s*import\(\s*"\$lib\/components\/([A-Z]\w+)\.svelte"\s*\),?\s*$/gm),
  ].map((m) => m[1]);
};

describe("⭐ viewer 链不许有可写控件（quicklook 不能变成半个编辑器）", () => {
  it("前提：registry 里真解析出了六档（解析断了 = 下面的判据形同不存在）", () => {
    const names = registryComponents();
    /**
     * ⚠️ 用 `>= 6` 不写 `=== 6`：加第七档 viewer 时该自动进来，
     * 而不是逼人回来改这个数字（改数字的那一刻，人很容易顺手把判据放宽）。
     */
    expect(names.length, "从 VIEWERS 表里解析到的组件太少 —— 正则或表结构变了").toBeGreaterThanOrEqual(6);
    // 已知那六档，少一个都说明解析漏了
    for (const must of [
      "DocViewer",
      "MarkdownView",
      "HtmlReportView",
      "ImageView",
      "PlainTextView",
      "UnsupportedView",
    ]) {
      expect(names, `registry 里没解析到 ${must}`).toContain(must);
    }
  });

  it("⭐⭐ registry 里每一档的组件：可写控件 = 0", () => {
    for (const name of registryComponents()) {
      const file = `./${name}.svelte`;
      const src = read(file);
      expect(src.length, `${file} 读出来是空的 ⇒ 假绿`).toBeGreaterThan(500);
      const hits = writableHits(stripComments(src));
      expect(hits, `${file} 里出现了可写控件：${hits.join(", ")}`).toEqual([]);
    }
  });

  it("⭐⭐ 宿主 `DocApp`：编辑控件 = 0，恰好 1 个搜索框（1468 号需求）", () => {
    /**
     * 为什么单独点名：`DocApp` 是**摆 viewer 的那个壳**，不是 viewer 本身，
     * 所以 `VIEWERS` 表里没有它。它的工具栏（外部打开 / 打开到目录 / 另存为）
     * 就在用户眼皮底下 —— 往那儿放一个**编辑**输入框会破坏 quicklook 定位。
     *
     * ## ⭐ 1468 号需求起的精确化（不是放水）
     *
     * 煊要「找回以前打开过的 doc」，空态新增一个**搜索框**（`Input`）。它搜的是
     * 「最近打开列表」的文件名 / 路径，**不碰任何文档内容** —— 跟「把 viewer 变成
     * 编辑器」是两回事，不违反 2026-11-25 那条 quicklook 定位。
     *
     * 所以判据从「`input` 也必须是 0」精确成：
     *
     * | 控件 | 判据 | 理由 |
     * |---|---|---|
     * | `textarea` / `contenteditable` | **仍然 = 0** | 这些才是编辑文档内容的入口 |
     * | `input`（含 `<Input>`） | **恰好 1** | 就是那个搜索框；多塞一个编辑框照样红 |
     *
     * 用「恰好 1」而不是「≥1」：判据会随时间变松（注入第二个就抓不到）—— 计数钉死。
     */
    const src = read("./dock/DocApp.svelte");
    expect(src.length, "DocApp 读出来是空的 ⇒ 假绿").toBeGreaterThan(5_000);
    const hits = writableHits(stripComments(src));
    const editing = hits.filter((h) => h !== "<input>");
    expect(editing, `DocApp 里出现了编辑控件：${editing.join(", ")}`).toEqual([]);
    expect(
      hits.filter((h) => h === "<input>").length,
      "只允许空态搜索框这一个 input（多一个就可能是编辑框）",
    ).toBe(1);
  });
});

// ─────────────────────────────────────────────────────────────
// 三、负结论：兜底为什么不扫全目录
// ─────────────────────────────────────────────────────────────
/**
 * ## ⚠️ 为什么不扫整个 `components/` 目录兜底（试过，形状是错的）
 *
 * 写过两版：
 *
 * | 范围 | 实测出来的问题 |
 * |---|---|
 * | 全目录递归 | 把 `ui/`（shadcn 基础件）、`settings/`、`app2/` 全圈进来，白名单膨胀到八九项 |
 * | `components/` 顶层 | 把 `LoginPage` / `HotkeyPanel` 也拖进来（它们用 `<Input>` 组件，登录页要输密码） |
 *
 * 两版的共同毛病：它守的东西（某处有个输入框）**本来就不该被拦**。
 * 那不是泛化，是扩大打击面 —— 最后一定有人为了让闸门绿去加白名单，判据就废了。
 *
 * 而它想防的风险（新 viewer 漏网）已经被上面那条解决了，且更强：
 * viewer 必须往 `VIEWERS` 表注册才显示得出来，注册了就自动进判据。
 * 这是**结构**保证，不是名单。
 *
 * ⇒ 判据收窄到「registry 里每一档 + DocApp 宿主」。宁可漏掉一个无关的 `SelectionToolbar`，
 * 也不要造一条会被人绕过去的闸门。
 */

