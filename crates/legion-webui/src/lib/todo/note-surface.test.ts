// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 同样的取舍见
//    `src/lib/markdown/bubble-css.test.ts` 的注释。测试跑在 node 环境，运行时没问题。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/**
 * ⭐ **便条卡片的表面必须能托住 markdown 的结构色**（2026-12-07）
 *
 * ══════════════════════════════════════════════════════════════
 * 这个文件防的是哪种事故
 * ══════════════════════════════════════════════════════════════
 * 便条里的表格**渲染出来了但看不见**：`.md-body` 的结构色（表头底 `--sunken`、
 * 单元格边框 `--border-soft`）是按「白表面」选的，而卡片当时就是 `--sunken`
 * ⇒ 表头跟卡片**同一个颜色**（实测对比度 **1.000**），边框 1.027。
 *
 * 没有报错、没有警告，DOM 里 7 行表格一格不少。**只有量才知道它是隐形而不是不存在。**
 *
 * ⚠️ 所以这里的判据**不是**「代码里写了哪个字符串」，而是
 *    「**表头压在当前卡片底色上，还算不算看得见**」—— 从三个文件里把真值捞出来自己算：
 *
 * | 源 | 提供什么 |
 * |---|---|
 * | `src/app.css` | token 的**实际值**（`light-dark(#f0f0f3, #101015)`） |
 * | `TodoDrawer.svelte` | `.note-item` **引用了哪个** token |
 * | `markdown/bubble.css` | 表头 `.md-body th` **引用了哪个** token |
 *
 * 这样 token 值改了、或者哪一头换了引用，都会红 —— 而只比字符串的话，
 * 把 `--sunken` 调成纯白照样全绿。
 *
 * ⚠️ **本文件测不到布局**（vitest 是 node 环境，没有 `getComputedStyle`）。
 *    浏览器里的实测数据写在 PR 正文里，别把这里的绿灯当成「肉眼看过了」。
 */

function read(rel: string): string {
  const text = readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");
  if (!text) throw new Error(`${rel} 读出来是空的 —— 下面所有断言都会是假绿`);
  return text;
}

const appCss = read("../../app.css");
const bubbleCss = read("../markdown/bubble.css");
const drawer = read("./TodoDrawer.svelte");

/** 剥 CSS 注释。⚠️ 必须剥：这些文件里的注释**本身写着** `background: var(--sunken)` 之类的例子。 */
function stripComments(css: string): string {
  return css.replace(/\/\*[\s\S]*?\*\//g, "");
}

/**
 * 取一条规则里某个属性的**全部**声明（后写的覆盖先写的 = CSS 层叠）。
 * ⚠️ 只取第一条匹配是假的：`.note-item` 里 `border` 之后还有 `border-left`，
 *    而 `background` 前面那大段注释里也写着 `background:` 的字样。
 */
function declsOf(css: string, selector: string, prop: string): string | undefined {
  const stripped = stripComments(css);
  const esc = selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  const re = new RegExp(`^[ \\t]*${esc}[ \\t]*\\{([^}]*)\\}`, "m");
  const m = stripped.match(re);
  if (!m) throw new Error(`找不到规则：${selector}`);
  let out: string | undefined;
  for (const piece of m[1].split(";")) {
    const i = piece.indexOf(":");
    if (i < 0) continue;
    if (piece.slice(0, i).trim().toLowerCase() === prop) out = piece.slice(i + 1).trim();
  }
  return out;
}

/**
 * `var(--x)` → `--x`，**要求整个值就是这个 var**（用于 `background: var(--x)`）。
 * 用它而不用下面的 `tokenIn`：`background` 如果写成 `var(--a) var(--b)` 这种
 * 多值，就该红 —— 那是没人预期的形状。
 */
function tokenRef(value: string | undefined): string | undefined {
  const m = value?.match(/^var\(\s*(--[a-z0-9-]+)\s*\)$/i);
  return m ? m[1] : undefined;
}

/** 从**含多个分量**的值里抽出那唯一的 `var(--x)`（用于 `border-left: 3px solid var(--x)`）。 */
function tokenIn(value: string | undefined): string | undefined {
  const all = value?.match(/var\(\s*(--[a-z0-9-]+)\s*\)/gi) ?? [];
  if (all.length !== 1) return undefined;
  return all[0].match(/--[a-z0-9-]+/i)?.[0];
}

/** 从 app.css 取 `--token: light-dark(#浅, #深);` 的两个真值。找不到就抛，不返回 undefined。 */
function tokenPair(name: string): { light: string; dark: string } {
  const m = stripComments(appCss).match(
    new RegExp(`${name}\\s*:\\s*light-dark\\(\\s*(#[0-9a-fA-F]{6})\\s*,\\s*(#[0-9a-fA-F]{6})\\s*\\)`),
  );
  if (!m) throw new Error(`app.css 里找不到 ${name} 的 light-dark(#hex, #hex) 定义`);
  return { light: m[1], dark: m[2] };
}

/** WCAG 相对亮度。 */
function luminance(hex: string): number {
  const toLin = (c: number) => (c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  const h = hex.replace("#", "");
  const [r, g, b] = [0, 2, 4].map((i) => toLin(parseInt(h.slice(i, i + 2), 16) / 255));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string): number {
  const [la, lb] = [luminance(a), luminance(b)];
  const [hi, lo] = la > lb ? [la, lb] : [lb, la];
  return (hi + 0.05) / (lo + 0.05);
}

/**
 * 阈值是**贴着实测值往下留一点**定的，两个方向都验过（见下面的「旧值必须红」用例）：
 *
 * | 判据 | 浅色实测 | 深色实测 | 阈值 | 旧值（改前）浅 / 深 |
 * |---|---|---|---|---|
 * | 表头底 vs 卡片底 | 1.137 | 1.120 | ≥ 1.10 | **1.000 / 1.000** ⇒ 红 |
 * | 卡片边框 vs 卡片底 | 1.476 | 1.192 | ≥ 1.15 | 1.168 / **1.046** ⇒ 深色红 |
 *
 * ⚠️ **边框那条旧值在浅色下是 1.168，它过得了 1.15。** 这不是阈值定低了 ——
 *    1.168 正是本单判定「`td` 边框隐形」的那个量值（`--border-soft` 压在白底上）。
 *    拿同一个量值去画卡片边界，等于把刚修的那个病换个地方重演。
 *    ⇒ 浅色这一侧不作为合格线，自检只断言**深色**必须红；浅色改用
 *      `--border-strong`（1.476）是「既然要改，就一次改到能读出」的选择。
 */
const MIN_HEADER_CONTRAST = 1.1;
const MIN_BORDER_CONTRAST = 1.15;

const cardBgToken = tokenRef(declsOf(drawer, ".note-item", "background"));
const cardBorderToken = tokenIn(declsOf(drawer, ".note-item", "border-left"));
/** shorthand `border: 1px solid var(--x)` 里的那个 token —— 卡片的四边底色。 */
const cardBorderColorToken = tokenIn(declsOf(drawer, ".note-item", "border"));
const thToken = tokenRef(declsOf(bubbleCss, ".md-body th", "background"));
const drawerBgToken = tokenRef(declsOf(drawer, ".drawer", "background"));

describe("便条卡片的表面（markdown 结构色的基准）", () => {
  it("前提：四个引用都解析得到 token（解析失败要说清是哪一头，别静默跳过）", () => {
    expect(cardBgToken, ".note-item 的 background 不是 var(--token)").toBeTruthy();
    expect(cardBorderToken, ".note-item 的 border-left 不是 var(--token)").toBeTruthy();
    expect(thToken, ".md-body th 的 background 不是 var(--token)").toBeTruthy();
    expect(drawerBgToken, ".drawer 的 background 不是 var(--token)").toBeTruthy();
  });

  it("卡片底必须是 surface（--pane-2），不是下沉色", () => {
    expect(cardBgToken).toBe("--pane-2");
  });

  it("卡片底不许再用 --sunken（那就是表格隐形的那一版）", () => {
    // 负向：直接看 .note-item 规则体内有没有把它当 background
    const stripped = stripComments(drawer);
    const m = stripped.match(/^[ \t]*\.note-item[ \t]*\{([^}]*)\}/m);
    expect(m, "找不到 .note-item 规则").toBeTruthy();
    expect(m![1]).not.toMatch(/background\s*:\s*var\(\s*--sunken\s*\)/);
  });

  it("前提：抽屉底本身就是 surface —— 卡片跟它同色，边界只能靠边框", () => {
    // ⚠️ 这条不是凑数：它撑着下一条的理由。抽屉改回 --pane 之后，
    //    「卡片必须靠 --border-strong 才看得见」这个判断要重新算。
    expect(drawerBgToken).toBe("--pane-2");
  });

  it("卡片边框要用 --border-strong（同色背景下 --border-soft 读不出来）", () => {
    expect(cardBorderToken).toBe("--border-hi"); // border-left 就是那条竖条
    const border = declsOf(drawer, ".note-item", "border");
    expect(border, ".note-item 没有 shorthand border").toBeTruthy();
    expect(border).toContain("var(--border-strong)");
  });

  it("前提：表头底色是 --sunken（这条撑着「卡片必须是 surface」的理由）", () => {
    expect(thToken).toBe("--sunken");
  });

  it("表头压在卡片底色上，浅色 / 深色都必须看得见（≥ 1.10）", () => {
    const card = tokenPair(cardBgToken!);
    const th = tokenPair(thToken!);
    expect(contrast(th.light, card.light)).toBeGreaterThanOrEqual(MIN_HEADER_CONTRAST);
    expect(contrast(th.dark, card.dark)).toBeGreaterThanOrEqual(MIN_HEADER_CONTRAST);
  });

  it("卡片边框压在卡片底色上，浅色 / 深色都必须看得见（≥ 1.15）", () => {
    // ⚠️ 算的是**卡片实际引用的那个 token**，不是写死 `--border-strong`。
    //    第一版就是硬编码的，注入回 `--border-soft` 照样绿 ——
    //    「判据名字比它实际管的事更宽」的老毛病，自己喂自己。
    const card = tokenPair(cardBgToken!);
    const border = tokenPair(cardBorderColorToken!);
    expect(contrast(border.light, card.light)).toBeGreaterThanOrEqual(MIN_BORDER_CONTRAST);
    expect(contrast(border.dark, card.dark)).toBeGreaterThanOrEqual(MIN_BORDER_CONTRAST);
  });

  /**
   * ⭐ **尺子自检**：拿**改前的那对 token** 算，上面两条判据必须真的红。
   *
   * 没有这条，前两条可能是「阈值定太低，什么都过」—— 绿得毫无意义。
   *
   * ⚠️ 这里**硬编码改前的 token 名**（`--sunken` / `--border-soft`），
   *    不能用 `cardBgToken` / `thToken` —— 那两个跟着被测对象走，注入一改，
   *    自检的语义就漂了（第一版就这么错的：注入卡片底后自检自己红了）。
   *    自检验的是一个**历史事实与阈值的数学关系**，它就不该变。
   */
  it("尺子自检：改前的卡片底（--sunken）下，表头对比度判据必须失败", () => {
    const oldCard = tokenPair("--sunken");
    const th = tokenPair("--sunken"); // 改前：表头底和卡片底是同一个 token
    expect(contrast(th.light, oldCard.light)).toBeLessThan(MIN_HEADER_CONTRAST);
    expect(contrast(th.dark, oldCard.dark)).toBeLessThan(MIN_HEADER_CONTRAST);
  });

  it("尺子自检：改前的边框（--border-soft）压在 surface 上，深色必须失败", () => {
    const card = tokenPair("--pane-2");
    const oldBorder = tokenPair("--border-soft");
    expect(contrast(oldBorder.dark, card.dark)).toBeLessThan(MIN_BORDER_CONTRAST);
    // ⚠️ 浅色这一侧**不断言失败**：1.168 确实过得了 1.15。
    //    但它恰好就是「td 边框在白底上隐形」的同一个量值 ⇒ 不作为合格标准。
    //    这里只钉住「它比 border-strong 弱」这个事实，防止有人以为两者等价。
    expect(contrast(oldBorder.light, card.light)).toBeLessThan(
      contrast(tokenPair("--border-strong").light, card.light),
    );
  });
});
