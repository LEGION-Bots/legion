/**
 * ⭐ **文档纸面 + 版心**的护栏闸门（#1023 第 2 步）。
 *
 * ══════════════════════════════════════════════════════════════
 * 这个文件守的是什么
 * ══════════════════════════════════════════════════════════════
 * 两条判据，都是「看起来对、量起来不对」那一类：
 *
 * | # | 判据 | 坏了长什么样 |
 * |---|---|---|
 * | ① | md 版心 **640**（不是 820） | 不报错，只是中文一行 55 字、读着累 |
 * | ② | DOM 文本的纸用 `--doc-sheet`，**不用 `--doc-paper`** | 深色主题下白纸白字，**看不见** |
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ ② 为什么必须是一条闸门（不是写在文档里就够）
 * ══════════════════════════════════════════════════════════════
 * `--doc-paper` 是 **PDF 画布的纸**：深色下是 `#f2f2f5`（偏白）。
 * PDF 的字在 canvas 图像里，不吃 `--text-1`，所以偏白是安全的 —— 它一直没事。
 *
 * 而 md / txt 的字是 **DOM 文本**，吃 `--text-1`（深色下 `#e6e6ec`）。
 * 拿 `--doc-paper` 给它们铺底 ⇒ `#f2f2f5` 底 + `#e6e6ec` 字 ⇒ 亮度差 12/255。
 *
 * 这个错**不会让任何测试变红**，也不会让 `check:tokens` 报错（token 存在、
 * 语法也对），只会让深色主题下那一栏变成一片糊。⇒ 得变成会红的东西。
 *
 * ⚠️ 反过来也钉着：`--doc-sheet` 必须真的存在（`app.css` 定义）。
 *    否则 `var(--doc-sheet)` 指向空气 ⇒ 整条 `background` 声明失效 ⇒
 *    纸消失，而 `check:tokens` 的 ⑤ 只在**基线为零**时才抓得住。
 *
 * ══════════════════════════════════════════════════════════════
 * 判据的粒度：**规则块内部**，不是「文件里出现过这个字符串」
 * ══════════════════════════════════════════════════════════════
 * 「文件里有 `.md` 和 `640px`」在注释里就能满足 —— 那是假绿。
 * 下面 `ruleBlock()` 取的是**花括号之间**那段，只有真声明才算。
 * 同样必须先 `stripComments`：这个仓的注释里写满了 `--doc-paper` / `820px`
 * （就是解释「为什么不用它」），不剔注释，② 那条会**假红**。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 markdown-view-wiring.test.ts）
import { readFileSync } from "node:fs";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** 剔注释（块注释 + 行注释）—— 见文件头「为什么必须剔」 */
const stripComments = (src: string) =>
  src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

/**
 * 取一个 CSS 规则块的**声明部分**（`选择器 { … }` 里 `…` 那一段）。
 *
 * ⚠️ 按花括号配对扫，不用正则 —— 正则写不出「嵌套」这层
 * （`@media` 里套规则，或者 `:global(...)` 本身带括号）。
 *
 * ⚠️ 找不到返回 `null` 而**不是空串**：空串会让「这个属性不存在」和
 * 「这个选择器根本没了」长得一样，而后者才是更常见的错。
 */
function ruleBlock(src: string, selector: string): string | null {
  const at = src.indexOf(`${selector} {`);
  if (at < 0) return null;
  const open = src.indexOf("{", at);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}") {
      depth--;
      if (depth === 0) return src.slice(open + 1, i);
    }
  }
  return null;
}

const mdSrc = stripComments(read("./MarkdownView.svelte"));
const txtSrc = stripComments(read("./PlainTextView.svelte"));
const imgSrc = stripComments(read("./ImageView.svelte"));
const xlsxSrc = stripComments(read("./XlsxView.svelte"));
const dockSrc = stripComments(read("./dock/DocApp.svelte"));
const appCss = stripComments(read("../../app.css"));

/** 从 `app.css` 读 `--sp-*` 的值。读到空 = 阶梯表没了，用它的地方会红。 */
function spacingLadder(): Map<string, number> {
  const out = new Map<string, number>();
  for (const line of appCss.split("\n")) {
    const m = line.match(/(--sp-[a-z0-9]+):\s*(\d+)px/);
    if (m) out.set(m[1], Number(m[2]));
  }
  return out;
}

/**
 * 把 CSS `padding` 简写展开成四边（1 / 2 / 3 / 4 值）。看到不认识的写法就报错，不静默过。
 *
 * `label` 只用来写报错文案 —— 这条函数服务好几条规则（`.stage` / `.md` / `.pre`）。
 */
function paddingSides(block: string, label: string): Record<string, number> {
  const decl = block
    .split("\n")
    .map((l) => l.trim())
    .find((l) => l.startsWith("padding:"));
  expect(decl, `\`${label}\` 里没有 \`padding\``).toBeDefined();
  const raw = (decl as string).replace("padding:", "").replace(";", "").trim().split(/\s+/);
  expect([1, 2, 3, 4], `padding 简写只有 1~4 个值，读到的是 ${JSON.stringify(raw)}`).toContain(raw.length);
  const ladder = spacingLadder();
  /**
   * `0` / `0px` ⇒ 0（真正的问题值）；纯 px ⇒ 字面量（能算，但`check:tokens` 会拦）；
   * `var(--sp-N)` ⇒ 去阶梯表里查。其它一律报错：不猜。
   */
  const px = raw.map((v) => {
    if (v === "0" || v === "0px") return 0;
    const lit = v.match(/^(\d+)px$/);
    if (lit) return Number(lit[1]);
    const tok = v.match(/^var\((--sp-[a-z0-9]+)\)$/);
    if (tok) {
      const n = ladder.get(tok[1]);
      expect(n, `\`${tok[1]}\` 不在阶梯表里（拼错，或者阶梯表没读到）`).toBeDefined();
      return n as number;
    }
    throw new Error(`不认识的 padding 分量 \`${v}\`：只认 0 / px / var(--sp-N)`);
  });
  const [t, r = t, b = t, l = r] = px;
  return { top: t, right: r, bottom: b, left: l };
}

describe("前提 —— 源码真的读到了（否则下面全是假绿）", () => {
  it("五个文件都有内容，且各自有一个只属于它的锚点", () => {
    expect(dockSrc.length).toBeGreaterThan(1_000);
    expect(dockSrc).toContain("dock-doc-app");
    expect(mdSrc).toContain("md md-doc");
    expect(txtSrc).toContain("plain-text-view");
    expect(imgSrc).toContain("image-view");
    expect(appCss).toContain("--doc-sheet:");
  });
});

describe("① 纸宽跟容器走（#1023 用户验收：「md这个页面宽度被定死了」）", () => {
  it("⭐ `.md` 不设固定版心 —— 横向留白全交给 `.stage` 的 padding", () => {
    const block = ruleBlock(mdSrc, ".md");
    expect(block).not.toBeNull();
    // ⚠️ 判据是「这个属性不存在」，不是「不等于某个值」：
    //    断 `not.toContain("640px")` 的话，改成 820px 就绕过去了。
    //    宽栏下重新出现「一张又窄又飘的纸」正是这个属性回来导致的。
    expect(block).not.toContain("max-width");
    // 横向 margin 也必须是 0：`auto` 会再造一份横向留白，
    // 跟 `.stage` 的 padding 各管一半 —— 调一个另一个不跟。
    //
    // ⚠️ 2026-11-27：这里原来钉的是 `margin: var(--sp-4) 0;`（上一版的写法）。
    //    那个值本身上下就不为 0，跟 `⑤/⑥` 那条「四边一样粗」直接矛盾 ——
    //    现在改成完全不出 margin。判据仍是「横向为 0」，不是钉死某个字符串
    //    （拉 `margin: 0 auto` 依旧要红）。
    expect(block).not.toContain("auto");
    expect(block).not.toMatch(/margin:\s*[^;]*var\(--sp-/);
  });

  it("纯文本那档跟 md 同形：也不设固定版心", () => {
    const block = ruleBlock(txtSrc, ".wrap pre");
    expect(block).not.toBeNull();
    expect(block).not.toContain("max-width");
  });

  it("⚠️ 已取消的固定版心一处都不许留（注释里也算 —— 留了说明文档没跟上）", () => {
    expect(mdSrc).not.toContain("max-width: 640px");
    expect(txtSrc).not.toContain("max-width: 640px");
    expect(mdSrc).not.toContain("820px");
  });
});

describe("② 纸面：DOM 文本用 `--doc-sheet`，不用 `--doc-paper`", () => {
  /**
   * ⚠️ 这一组是**同一个判据的三个使用点**，不是三条独立规矩 ——
   * 加一档新的文本 viewer，就在 `CASES` 里加一行。
   */
  const CASES: Array<[name: string, src: string, selector: string]> = [
    ["markdown", mdSrc, ".md"],
    ["plainText", txtSrc, ".wrap pre"],
    ["image", imgSrc, ".wrap img"],
    /**
     * ⚠️ xlsx 是 2026-11-28 补进来的 —— 它原来**不在** CASES 里，
     * 所以带着 `--doc-paper` 上线了（深色下量到 240,240,240 的亮白纸），
     * 而这条闸门当时是绿的。漏的不是判据，是**覆盖面**。
     * 加一档新的 DOM 文本 viewer，就在这里加一行——这是这条注释自己的要求。
     */
    ["xlsx", xlsxSrc, "table"],
  ];

  for (const [name, src, selector] of CASES) {
    it(`${name} —— \`${selector}\` 铺 \`var(--doc-sheet)\``, () => {
      const block = ruleBlock(src, selector);
      expect(block).not.toBeNull();
      expect(block).toContain("background: var(--doc-sheet);");
    });

    it(`${name} —— ⚠️ 绝不能是 \`var(--doc-paper)\`（深色下白纸白字）`, () => {
      const block = ruleBlock(src, selector);
      expect(block).not.toBeNull();
      expect(block).not.toContain("--doc-paper");
    });
  }

  it("⭐ `--doc-sheet` 真的定义在 app.css 里，且双主题", () => {
    const line = appCss.split("\n").find((l) => l.includes("--doc-sheet:"));
    expect(line, "--doc-sheet 未定义 ⇒ 所有纸面一起消失").toBeDefined();
    expect(line).toContain("light-dark(");
  });

  it("`--doc-paper` 仍然是 PDF 的纸（没被改名 / 没被删）", () => {
    expect(appCss).toContain("--doc-paper: light-dark(");
    // pdf 那一档继续用它 —— 这是「两类纸」分工的一半，动了就只剩一半
    const pdfSrc = stripComments(read("./DocViewer.svelte"));
    expect(ruleBlock(pdfSrc, ".pages :global(.page)")).toContain("var(--doc-paper)");
  });

  /**
   * ⚠️ 第三档：字色也不能用 `--doc-ink`。
   *
   * 2026-11-28 在真机上量到的：xlsx 的单元格文字是 `rgb(103,164,255)` ——
   * 一整张表全是蓝字。因为 `--doc-ink` 是**手绘墨迹**的色（深色 `#5b9dff`），
   * 那是 markdown 笔迹用的，不是正文色。
   *
   * 这个错比白纸更隐蔽：蓝字配浅底**看得见**，所以不报错、不黑屏，
   * 只是很难读，而且没人会想到去查「为什么字是蓝的」。
   */
  it("⭐ xlsx 单元格字色是 `--text-1`，不是 `--doc-ink`（否则整表蓝字）", () => {
    /**
     * ⚠️ 这里**不用** `ruleBlock(xlsxSrc, "td")`。
     *
     * 因为 XlsxView 里有两个块都含 `td`：
     *
     * ```css
     *   th,
     *   td { … }          ← indexOf("td {") 命中这个
     *
     *   td { color: … }   ← 而真正的字色在这儿
     * ```
     *
     * 实测就是这么红的（2026-11-28）：命中后缀块，里面没 color。
     * 跟裁 pptx 时 `<Relationship` 命中 `<Relationships` 是**同一个形状**
     * —— 前缀匹配没防。
     *
     * 所以判据改成全文件级：`--doc-ink` 在剥过注释的源码里**一处都不许有**，
     * 且 `color: var(--text-1)` 得真的声明过。注释已经被 `stripComments`
     * 剥了，不会因为「注释里写了为什么不用它」而假红。
     */
    expect(xlsxSrc).not.toContain("--doc-ink");
    expect(xlsxSrc).toContain("color: var(--text-1);");
  });

  /**
   * ⚠️ 表格是网格，外面**不该**再套一圈纸张留白。
   * 行号列和列头已经是天然边距；再套一圈，观感是「一张纸里贴了个表格」。
   */
  it("xlsx 的 `.tablewrap` 没有纸张留白（padding 为 0）", () => {
    const wrap = ruleBlock(xlsxSrc, ".tablewrap");
    expect(wrap).not.toBeNull();
    expect(wrap).toContain("padding: 0;");
  });
});

describe("③ 纸变白之后，代码块必须跟着改方向（否则 0/255）", () => {
  /**
   * ⚠️ 这一组守的是「同一类病的第三次」：
   * 纸 = `--doc-sheet`（浅色 `#ffffff`）之后，`pre` / `th` 要是还用 `--pane-2`
   * （浅色也是 `#ffffff`）⇒ 底色差 **0/255** —— 代码块和表格直接隐形，
   * 不报错、不掉样式表，看起来就是「没样式」。
   */
  const PANEL_SIZED = ["pre", "th"] as const;

  for (const tag of PANEL_SIZED) {
    it(`\`.md :global(${tag})\` 下沉到 \`--sunken\`，不是 \`--pane-2\``, () => {
      const block = ruleBlock(mdSrc, `.md :global(${tag})`);
      expect(block).not.toBeNull();
      expect(block).toContain("background: var(--sunken);");
      expect(block).not.toContain("var(--pane-2)");
    });
  }

  it("行内 code 仍下沉一档（`--sunken-2`）", () => {
    expect(ruleBlock(mdSrc, ".md :global(code)")).toContain("background: var(--sunken-2);");
  });
});

describe("④ 页面区底：只有宿主管，且只在真有 viewer 时铺", () => {
  it("`.stage` 自己**不**铺底色", () => {
    const block = ruleBlock(dockSrc, ".stage");
    expect(block).not.toBeNull();
    expect(block).not.toContain("background");
  });

  it("⭐ 底色挂在 `.stage[data-paper=\"1\"]` 上，用 `--doc-bg`", () => {
    const block = ruleBlock(dockSrc, '.stage[data-paper="1"]');
    expect(block, "页面区底那一条没了 ⇒ 纸浮不起来").not.toBeNull();
    expect(block).toContain("background: var(--doc-bg);");
  });

  it("⚠️ `data-paper` 由「有 viewer 且数据到位」控制（空态 / 报错不许跟着变）", () => {
    /**
     * 判据是**模板里那处绑定**，不是「文件里出现过 data-paper」。
     * 改成无条件 `"1"` 的话，空态、报错、读取中会一起换底 —— 那是没要求过的观感变动。
     */
    expect(dockSrc).toContain('data-paper={ViewerComp && ready ? "1" : "0"}');
  });

  it("viewer **自己**不铺页面区底（一处判据，不然两处互相覆盖）", () => {
    // image 那档原来铺的是界面色 `--sunken`，纸面之后由宿主统一铺 `--doc-bg`
    const block = ruleBlock(imgSrc, ".wrap");
    expect(block).not.toBeNull();
    expect(block).not.toContain("background");
  });
});

/**
 * ⑤ 页面区底有了还不够 —— **纸四周得看得见那一圈**。
 *
 * ## 这一条是补一个真的漏掉的验收
 *
 * 2026-11-27 第一版交付（#1103）只做了「`--doc-bg` 托底 + 纸铺 `--doc-sheet`」，
 * 验收时发现**纸贴着栏边**：那时纸宽是固定版心 + `margin: … auto`，
 * 而默认右栏只有 620 ⇒ 容器比版心窄 ⇒ `auto` 算出 0。
 *
 * 后果是阴影（`0 4px 18px`）全被裁在纸外，屏幕上不是「一张纸」，是「一块矩形铺满」。
 * ⇒ **换背景做了、纸面感没做**，而两者在代码里只差一条
 * `padding` —— 所以它必须在这里被钉住，不能只活在注释里。
 *
 * ## 判据是「四边都 > 0」，不是「等于 16」
 *
 * 具体值属设计（详见 `DocApp.svelte` 里那条注释），但这里不钉数字：
 * 调宽度不该连测试一起改（那会让测试变成「改完顺手改」的东西）。
 * 钉的是**性质**：四边都得留出底色，否则阴影被裁、纸浮不起来。
 *
 * ## ⚠️ 为什么得认 `var(--sp-N)`
 *
 * 第一版只认 `\d+px`，而真正合规矩的写法是 `var(--sp-4) var(--sp-3) var(--sp-6)`
 * （`check:tokens` 的间距闸门要求新代码走阶梯）。写死 px 会红 frontend 四闸门 ——
 * 尺子要是只认 px，就会把**正确的写法**判成格式错，那是假红。
 *
 * 所以阶梯值从 `app.css` 读（那是唯一真相源，不在这里抄第二份）。
 */
describe("⑤ 纸四周留边（没有它，纸面感只剩一半）", () => {
  /** 从 `app.css` 读 `--sp-*` 的值。读到空 = 阶梯表没了，下面会红。 */

  it("⭐ `.stage[data-paper=\"1\"]` 四边都有 padding（> 0）", () => {
    const block = ruleBlock(dockSrc, '.stage[data-paper="1"]');
    expect(block, "页面区底那一条没了 ⇒ 纸浮不起来").not.toBeNull();
    const sides = paddingSides(block as string, '.stage[data-paper="1"]');
    for (const [side, v] of Object.entries(sides)) {
      expect(v, `${side} 没留边 ⇒ 纸贴到栏边，阴影被裁掉`).toBeGreaterThan(0);
    }
  });

  it("⚠️ padding **不能**挂在裸 `.stage` 上（空态 / 报错也得跟着缩，那是没要求过的观感变动）", () => {
    const block = ruleBlock(dockSrc, ".stage");
    expect(block).not.toBeNull();
    expect(block).not.toContain("padding");
  });
});

/**
 * ⑥ 四边一样粗（2026-11-27 用户第二次验收：「md 纸张上下边距比左右两边粗... 希望能一样」）
 *
 * ## 当时真实长什么样
 *
 * | 档 | 纸到栏边 上/左右/下 | 原因 |
 * |---|---|---|
 * | md  | 32 / 16 / 48 | `.stage` 的 16/16/32 **再叠**上 `.md` 的 `margin: 16 0 16` |
 * | txt | 32 / 16 / 32 | 同上 |
 *
 * 所以问题不是「某个数写错了」，是**同一个距离有两个来源**。这里判的是这条性质，
 * 不是具体数值 —— 钉数值的话换个 token 就绕过去了。
 */
describe("⑥ 纸的四周距离：一处来源、四边相等", () => {
  /** `margin` 声明展开后四边都是 0 就算「没写」。没声明也算。其它形状返回四边值。 */
  function marginSides(block: string, label: string): Record<string, number> | null {
    const decl = block
      .split("\n")
      .map((l) => l.trim())
      .find((l) => l.startsWith("margin:"));
    if (!decl) return null;
    const raw = decl.replace("margin:", "").replace(";", "").trim().split(/\s+/);
    expect([1, 2, 3, 4], `\`${label}\` 的 margin 简写只有 1~4 个值，读到 ${JSON.stringify(raw)}`).toContain(raw.length);
    const ladder = spacingLadder();
    const px = raw.map((v) => {
      if (v === "0" || v === "0px") return 0;
      const lit = v.match(/^(\d+)px$/);
      if (lit) return Number(lit[1]);
      const tok = v.match(/^var\((--sp-[a-z0-9]+)\)$/);
      if (tok) {
        const n = ladder.get(tok[1]);
        expect(n, `\`${tok[1]}\` 不在阶梯表里`).toBeDefined();
        return n as number;
      }
      throw new Error(`\`${label}\` 的 margin 有不认识的写法 \`${v}\``);
    });
    const [t, r = t, b = t, l = r] = px;
    return { top: t, right: r, bottom: b, left: l };
  }

  it("前提：两个选择器都真的找到了", () => {
    expect(ruleBlock(mdSrc, ".md"), "`.md` 那条规则没了").not.toBeNull();
    expect(ruleBlock(txtSrc, ".wrap pre"), "`.wrap pre` 那条规则没了").not.toBeNull();
    expect(ruleBlock(dockSrc, '.stage[data-paper="1"]')).not.toBeNull();
  });

  it("⭐ `.stage[data-paper=\"1\"]` 四边**相等**（用户：「希望能一样」）", () => {
    const block = ruleBlock(dockSrc, '.stage[data-paper="1"]');
    const s = paddingSides(block as string, '.stage[data-paper="1"]');
    expect(
      { top: s.top, right: s.right, bottom: s.bottom, left: s.left },
      `四边不相等 ⇒ 上下跟左右不一样粗：${JSON.stringify(s)}`,
    ).toEqual({ top: s.top, right: s.top, bottom: s.top, left: s.top });
  });

  it("⭐ md / txt 的纸**不再自己写 margin**（纸外距离只留 `.stage` 一处来源）", () => {
    for (const [label, src, sel] of [
      ["md", mdSrc, ".md"],
      ["txt", txtSrc, ".wrap pre"],
    ] as const) {
      const block = ruleBlock(src, sel);
      const m = marginSides(block as string, label);
      if (m === null) continue;
      expect(
        m,
        `\`${label}\` 自己写了非零 margin ⇒ 跟 \`.stage\` 的 padding 叠在一起，上下会比左右粗`,
      ).toEqual({ top: 0, right: 0, bottom: 0, left: 0 });
    }
  });

  it("⭐ md / txt 的纸**内**边距四边相等，且两档一致", () => {
    const md = paddingSides(ruleBlock(mdSrc, ".md") as string, "md");
    const txt = paddingSides(ruleBlock(txtSrc, ".wrap pre") as string, "txt");
    expect(md, `md 纸内上下跟左右不一样粗：${JSON.stringify(md)}`).toEqual({
      top: md.top, right: md.top, bottom: md.top, left: md.top,
    });
    expect(txt, `txt 纸内上下跟左右不一样粗：${JSON.stringify(txt)}`).toEqual({
      top: txt.top, right: txt.top, bottom: txt.top, left: txt.top,
    });
    expect(md, "md 和 txt 都是「一页文本」，纸内边距该一样").toEqual(txt);
  });
});

/**
 * ⭐ **docx 的纸面判据**（2026-11-28，#1022）。
 *
 * ## 它为什么跟 md / txt **相反**
 *
 * md / txt 的字是纯 DOM 文本，吃 `--text-1`，所以纸必须跟主题走（`--doc-sheet`）。
 * docx **不是**：它的字色由 `docx-preview` 的 `.docx { color: black }` 钉死，
 * 而且文档自己的 `w:color` 会以内联样式盖上来 —— `drawing.docx` 实测：
 * **112 个 span 里 20 个带内联 color，全是深色**（有纯蓝 `rgb(0,0,255)`）。
 *
 * 把那 20 个铺在深色纸上 ⇒ 深色字压深灰底，**读不清**。
 * 所以 docx 用 `--doc-paper`（白纸）+ 不覆盖字色 —— 跟 PDF 页面视图同一个视觉家族。
 *
 * ## 这里钉的三条
 *
 * | # | 判据 | 坏了长什么样 |
 * |---|---|---|
 * | ① | 纸面必须是 `--doc-paper` | 换成 `--doc-sheet` ⇒ 深色下 20 个 span 消失 |
 * | ② | **不许**在这里声明 `color` | 一改 `color: var(--text-1)` ⇒ 白纸白字，且**所有测试照绿** |
 * | ③ | 覆盖 `.docx-wrapper` 的样式得带前缀 | 特异性不够 ⇒ 被库注入的灰底覆盖，深色下一块浅灰 |
 *
 * ⚠️ ② 是最容易「顺手改坏」的一条：它看着像「跟主题站队」，
 * 实际是把 18% 的文字变成不可读。没有任何运行时断言会挂 —— 只有这条会。
 */
const docxSrc = stripComments(read("./DocxView.svelte"));

describe("docx 的纸面：白纸黑字，不跟主题走（#1022）", () => {
  it("前提：DocxView 源码真的读到了", () => {
    expect(docxSrc.length).toBeGreaterThan(1_000);
    expect(docxSrc).toContain('data-testid="docx-view"');
  });

  it("① ⭐ 纸面是 `--doc-paper`（白纸），**不是** `--doc-sheet`", () => {
    /**
     * 找 `section.docx` 那条覆盖规则里的 background。
     *
     * ⚠️ 不写死选择器全串（`:global(.docx-wrapper > section.docx)` 里空格/箭头
     * 改一次就误红）。取「含 `section.docx` 且含 `background`」那条块就够。
     */
    const blocks = docxSrc.split("}").filter((b) => b.includes("section.docx") && b.includes("background"));
    expect(blocks.length, "找不到给 `section.docx` 铺底的规则 —— 纸面没人管了").toBeGreaterThan(0);
    const joined = blocks.join("}");
    expect(joined).toContain("var(--doc-paper)");
    expect(joined, "纸面用了 `--doc-sheet`：深色下文档自带的 20/112 个深色 span 会消失").not.toContain(
      "var(--doc-sheet)",
    );
  });

  it("② ⭐ 这里**不许**声明字色 —— docx 的字必须保持 `docx-preview` 的黑", () => {
    /**
     * 只要出现 `color: var(--text-…)` 或 `color: var(--doc-…)`，
     * 就是把文档内容的颜色交给主题。那条路实测过：读不清。
     *
     * 白名单只有 `background` / `border-…` / `box-shadow` / `fill` 之类 ——
     * 本组件也不该有 `color:` 开头的声明。
     */
    const colorDecls = docxSrc
      .split("\n")
      .map((l) => l.trim())
      .filter((l) => /^color\s*:/.test(l));
    expect(
      colorDecls,
      "DocxView 声明了字色 —— 文档自带的深色文字会跟主题打架（见本块注释 ②）",
    ).toEqual([]);
  });

  it("③ ⭐ 覆盖库的样式时带 `.sheet` 前缀（否则被注入的灰底反超）", () => {
    /**
     * `docx-preview` 在运行时往容器里插 `<style>`，里面有
     * `.docx-wrapper { background: gray }` 和 `.docx-wrapper>section.docx { background: white }`。
     *
     * 注入的排在后面 ⇒ **同等特异性下它赢**。所以我们的每条覆盖都必须多带一层前缀
     * （`.sheet :global(...)`），否则会「看起来写了却没生效」。
     */
    const overrides = [...docxSrc.matchAll(/(\.sheet\s+:global\([^)]*\.docx[^)]*\))/g)].map((m) => m[1]);
    expect(overrides.length, "找不到带 `.sheet` 前缀的 docx 覆盖规则").toBeGreaterThan(0);
  });
});
