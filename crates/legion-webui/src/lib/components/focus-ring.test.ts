/**
 * #1793 ⑤ —— 焦点环「半透明 → 实色」（2026-12-27）。
 *
 * ## 锁了什么
 *
 * | 项 | 改前 | 改后 |
 * |---|---|---|
 * | `ring-ring/50`（`lib/components/ui/` 22 条 + `tailwind.css` 3 条 + `TagInput` 1 条） | 50% alpha，环压在白底实测 **1.69:1** | 实色 `ring-ring` |
 * | `tailwind.css` 的 bubble `focus-visible:ring-ring/30` | 30% alpha | 实色 |
 * | `--ring` 浅色 | `oklch(0.65)` #8f8f8f —— 实色后压 `--sunken` 2.84 / `--secondary` 2.97 / `--bg` 2.60 ❌ | `oklch(0.60)` #808080 —— 全层 ≥ 3.17 ✅ |
 * | `MessagesPanel.svelte` `.card:focus-visible` | `var(--accent-line, var(--border))` → **1.26:1** ❌ | `var(--ring)`；#1793 nested-interactive 后该规则已删（卡不再可聚焦），环改由盖满卡的 Button（ui/button 的 `ring-ring`） |
 *
 * ## ⚠️ 为什么是「读 CSS 文本 + 算数」而不是渲染断言
 *
 * 同 `todo/contrast-tiers.test.ts`：vitest 没有 DOM 环境，CSS 文件又被 stub 成空串。
 * 这一层保证「透明度不许偷偷回来 / 档位不许退回去」；**真渲染的对照**
 * （CDP 真键盘 Tab + 读 computed boxShadow）数字写在 PR 与 `tailwind.css` 注释里。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 composer-frame.test.ts）
import { readFileSync, readdirSync, statSync } from "node:fs";
// @ts-expect-error —— TS2307：同上
import { join } from "node:path";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");
const srcRoot = new URL("../../", import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1");

const stripCss = (s: string) =>
  s.replace(/\/\*[\s\S]*?\*\//g, "").replace(/<!--[\s\S]*?-->/g, "");

const tailwind = stripCss(read("../../tailwind.css"));
const appCss = stripCss(read("../../app.css"));

function walk(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    if (name === "node_modules" || name === ".svelte-kit" || name.startsWith(".")) continue;
    const p = join(dir, name);
    const st = statSync(p);
    if (st.isDirectory()) walk(p, out);
    else if (/\.(svelte|css|ts|js|mjs)$/.test(name) && !/\.test\.ts$/.test(name)) out.push(p);
  }
  return out;
}

// ─────────────────────────────── 颜色算术 ───────────────────────────────

const srgbToLin = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);

/** `#rrggbb` → 相对亮度（0..1） */
function hexLum(hex: string): number {
  const h = hex.replace("#", "");
  const [r, g, b] = [0, 2, 4].map((i) => srgbToLin(parseInt(h.slice(i, i + 2), 16) / 255));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** `oklch(L 0 0)`（无彩灰阶）→ 相对亮度：C=0 时线性 RGB 三分量都等于 L³。 */
const grayLum = (L: number) => L ** 3;

const contrast = (a: number, b: number) => {
  const hi = Math.max(a, b);
  const lo = Math.min(a, b);
  return (hi + 0.05) / (lo + 0.05);
};

/** 从 tailwind.css 的 `tok: light-dark(oklch(L 0 0), …)` 取浅支的 L；取不到 → null。 */
function grayTokenL(src: string, tok: string): number | null {
  const m = new RegExp(`${tok}:\\s*light-dark\\(\\s*oklch\\(([\\d.]+)\\s+0\\s+0\\)`).exec(src);
  return m ? Number(m[1]) : null;
}

/** 从 app.css / tailwind.css 的 `tok: light-dark(#浅, #深)` 取一支的 hex。 */
function hexToken(src: string, tok: string, branch: 0 | 1): string | null {
  const m = new RegExp(`${tok}:\\s*light-dark\\(([^,]+),\\s*([^)]+)\\)`).exec(src);
  if (!m) return null;
  const pick = m[branch + 1].trim();
  return pick.startsWith("#") ? pick : null;
}

// ─────────────────────────────── ① 不许有半透明焦点环 ───────────────────────────────

describe("① `ring-ring` 不许带 alpha（半透明焦点环）", () => {
  const files = walk(srcRoot);
  const offenders: string[] = [];
  for (const f of files) {
    const text = stripCss(readFileSync(f, "utf8"));
    const m = /ring-ring\/\d+/.exec(text);
    if (m) offenders.push(`${f.slice(srcRoot.length)} :: ${m[0]}`);
  }

  it("src 里一处 `ring-ring/NN` 都不剩（注释里提旧值不算 —— 已剥注释）", () => {
    expect(files.length, "walk 没扫到文件（路径算错了 = 假绿）").toBeGreaterThan(200);
    expect(offenders).toEqual([]);
  });

  it("反面对照：曾经有 26 处 —— `focus-visible:ring-ring`（实色）确实在（没被误删成没有环）", () => {
    const hits = files.filter((f) => f.endsWith(".svelte") && /focus-visible:ring-ring\b/.test(stripCss(readFileSync(f, "utf8"))));
    expect(hits.length).toBeGreaterThanOrEqual(13);
    expect(tailwind).toMatch(/focus-visible:ring-ring\b/);
  });
});

// ─────────────────────────────── ② token 档位 ───────────────────────────────

describe("② `--ring` 浅色档 = oklch(0.60)（0.65 实色后仍有三层底不达标）", () => {
  it(":root 的 light-dark 浅支 = 0.60", () => {
    expect(grayTokenL(tailwind, "--ring")).toBeCloseTo(0.6, 3);
  });

  it("`[data-theme=\"light\"]` 段同值（不许单边改）", () => {
    const i = tailwind.indexOf(':root[data-theme="light"]');
    expect(i, "切不出 light 段").toBeGreaterThan(0);
    const m = /--ring:\s*oklch\(([\d.]+)\s+0\s+0\)/.exec(tailwind.slice(i));
    expect(m).not.toBeNull();
    expect(Number(m![1])).toBeCloseTo(0.6, 3);
  });

  it("`--sidebar-ring` 跟 `--ring` 走同一档", () => {
    expect(grayTokenL(tailwind, "--sidebar-ring")).toBeCloseTo(0.6, 3);
    const i = tailwind.indexOf(':root[data-theme="light"]');
    const m = /--sidebar-ring:\s*oklch\(([\d.]+)\s+0\s+0\)/.exec(tailwind.slice(i));
    expect(m, "切不出 light 段的 --sidebar-ring").not.toBeNull();
    expect(Number(m![1])).toBeCloseTo(0.6, 3);
  });
});

// ─────────────────────────────── ③ 算数：≥ 3.0 ───────────────────────────────

describe("③ WCAG 1.4.11：实心焦点环对每一层浅色底都 ≥ 3.0", () => {
  const ringL = grayTokenL(tailwind, "--ring")!;

  // app.css 里的浅色面（#hex）
  const appSurfaces: [string, string | null][] = [
    ["--bg", hexToken(appCss, "--bg", 0)],
    ["--sunken", hexToken(appCss, "--sunken", 0)],
    ["--pane", hexToken(appCss, "--pane", 0)],
    ["--accent", hexToken(appCss, "--accent", 0)],
  ];
  // tailwind.css 里的浅色面（oklch 灰阶）
  const graySurfaces: [string, number | null][] = [
    ["--card", grayTokenL(tailwind, "--card")],
    ["--sidebar", grayTokenL(tailwind, "--sidebar")],
    ["--secondary", grayTokenL(tailwind, "--secondary")],
  ];

  for (const [name, hex] of appSurfaces) {
    it(`浅色环 vs ${name}(${hex}) ≥ 3.0`, () => {
      expect(ringL, "取不到 --ring 浅支").not.toBeNull();
      expect(hex, `取不到 ${name} —— 正则失配就是假绿`).not.toBeNull();
      const r = contrast(grayLum(ringL), hexLum(hex!));
      expect(r, `${name} 上只有 ${r.toFixed(2)}:1`).toBeGreaterThanOrEqual(3);
    });
  }

  for (const [name, L] of graySurfaces) {
    it(`浅色环 vs ${name}(L=${L}) ≥ 3.0`, () => {
      expect(L, `取不到 ${name}`).not.toBeNull();
      const r = contrast(grayLum(ringL), grayLum(L!));
      expect(r, `${name} 上只有 ${r.toFixed(2)}:1`).toBeGreaterThanOrEqual(3);
    });
  }

  it("深色环（0.556）对深色面也 ≥ 3.0", () => {
    const m = /--ring:\s*light-dark\([^,]+,\s*oklch\(([\d.]+)\s+0\s+0\)/.exec(tailwind);
    expect(m, "切不出深色支").not.toBeNull();
    const darkRing = grayLum(Number(m![1]));
    const darkSurfaces: [string, string | null][] = [
      ["dark --bg", hexToken(appCss, "--bg", 1)],
      ["dark --sunken", hexToken(appCss, "--sunken", 1)],
      ["dark --pane", hexToken(appCss, "--pane", 1)],
      ["dark --accent", hexToken(appCss, "--accent", 1)],
    ];
    for (const [name, hex] of darkSurfaces) {
      expect(hex, `取不到 ${name}`).not.toBeNull();
      const r = contrast(darkRing, hexLum(hex!));
      expect(r, `${name} 上只有 ${r.toFixed(2)}:1`).toBeGreaterThanOrEqual(3);
    }
  });
});

// ─────────────────────────────── ④ 消息卡片的焦点圈 ───────────────────────────────

/**
 * ⚠️ 2026-12-27（#1793 nested-interactive）：旧那条 `.card:focus-visible { outline: 2px solid var(--ring) }`
 * 已删 —— 卡片本身不再可聚焦（focus 落在那颗盖满卡的 Button 上，环由 ui/button 的
 * `focus-visible:ring-ring` 画）。这条锁：「不许回到 `.card` 自己画 outline」+ overlay 按钮还在。
 */
describe("④ MessagesPanel 的焦点圈：卡不再自己画 outline，改由盖满卡的 Button（ui/button 的 ring-ring）", () => {
  const msgPanel = stripCss(read("../messages/MessagesPanel.svelte"));

  it("旧那条 `.card:focus-visible` 规则不许回来（那时代它落过 `--border` 1.26:1）", () => {
    expect(msgPanel).not.toMatch(/\.card:focus-visible/);
    // ⚠️ 别写成全文件 not.toMatch(/var\(--accent-line/) —— `.refresh:hover` 还在用
    //    `var(--accent-line, var(--border))`（另一回事，不是焦点环），会假红。
  });

  it("整卡可点 = 盖满卡的 ghost Button（focus 落在它身上）", () => {
    expect(msgPanel).toContain('data-testid="message-card-open"');
    expect(msgPanel).toMatch(/class="pointer-events-auto absolute inset-0 h-auto w-auto rounded-\[var\(--r-sm\)\] p-0/);
  });
});

// ────────────────── ⑤ 环宽统一 2px（煊 2026-12-27 15:14：太粗 + 被截） ──────────────────

describe("⑤ 焦点环宽统一 2px（全站不再有 3px 环）", () => {
  const files = walk(srcRoot);
  // ⚠️ 拼出来而不是写字面量：tailwind 的 content 扫描器会把源码里出现的类名
  //    当候选 —— 真写 3px 环的类名，会把它又编回 CSS（实测踩到过）。
  const RING3 = new RegExp("ring-" + "3(?!\\d)|ring-\\[" + "3px\\]");

  it("src 里一处 3px 焦点环（两种写法）都不剩（注释已剥）", () => {
    const offenders: string[] = [];
    for (const f of files) {
      const text = stripCss(readFileSync(f, "utf8"));
      const m = RING3.exec(text);
      if (m) offenders.push(`${f.slice(srcRoot.length)} :: ${m[0]}`);
    }
    expect(files.length, "walk 没扫到文件（路径算错了 = 假绿）").toBeGreaterThan(200);
    expect(offenders).toEqual([]);
  });

  it("反面对照：`ring-2` 确实在（没被误删成没有环）", () => {
    const n = files.filter((f) => /ring-2/.test(stripCss(readFileSync(f, "utf8")))).length;
    expect(n).toBeGreaterThanOrEqual(15);
    expect(tailwind).toMatch(/ring-2\b/);
  });

  it("bubble.css 的两个手写焦点环：2px 实色 var(--ring)（原 3px 50% alpha）", () => {
    const bubble = stripCss(read("../../lib/markdown/bubble.css"));
    const shadows = bubble.match(/box-shadow:\s*0 0 0 [^;]+;/g) ?? [];
    expect(shadows.filter((s) => s.includes("var(--ring)"))).toEqual([
      "box-shadow: 0 0 0 2px var(--ring);",
      "box-shadow: 0 0 0 2px var(--ring);",
    ]);
    expect(bubble).not.toMatch(/0 0 0 3px/);
  });
});

// ────────────────── ⑥ 环被裁：容器留 gutter（#1793 ⑤ 续） ──────────────────

describe("⑥ todo 左树的溢出容器留了 gutter（环画在盒子外，贴边就被裁）", () => {
  const panel = stripCss(read("../todo/TodoPanel.svelte"));
  const ruleOf = (sel: string) => {
    const i = panel.indexOf(`${sel} {`);
    if (i === -1) return "";
    const j = panel.indexOf("}", i);
    return j === -1 ? "" : panel.slice(i, j);
  };

  it("`.tnav` 有 padding-inline / margin-inline（1 格 = 4px）", () => {
    const r = ruleOf(".tnav");
    expect(r, "切不出 .tnav 规则").not.toBe("");
    expect(r).toMatch(/padding-inline:\s*calc\(var\(--spacing\) \* 1\)/);
    expect(r).toMatch(/margin-inline:\s*calc\(var\(--spacing\) \* -1\)/);
  });

  for (const sel of [".groups-scroll", ".ungrouped-zone"]) {
    it(`${sel} 有 padding / margin（1 格 = 4px）`, () => {
      const r = ruleOf(sel);
      expect(r, `切不出 ${sel} 规则`).not.toBe("");
      expect(r).toMatch(/padding:\s*calc\(var\(--spacing\) \* 1\)/);
      expect(r).toMatch(/margin:\s*calc\(var\(--spacing\) \* -1\)/);
    });
  }
});

// ────────────────── ⑦ 其余 8 个界面：滚动容器留 gutter（#1812） ──────────────────
//
// #1810 只补了 todo 左树那 3 个容器；#1812（hemo 扫出 53 处 / 9 个界面）其余 8 个界面
// 的裁剪在 2026-12-27 补齐。模式一样：环画在盒子外 → overflow 容器得留 1 格（4px）
// 内边距，并用负外边距抵掉，画面位置不变（左边/上边实测 0 位移）。
// 这一层只锁「类名在不在」；真渲染的 clipped=0 对照写在 PR（hemo 的探针 + 巡场脚本）。

describe("⑦ 其余 8 个界面的滚动容器留 gutter（#1812）", () => {
  const spots: Array<[string, string]> = [
    ["../board/BoardTodoPane.svelte", '<div class="-mt-1 min-h-0 flex-1 overflow-y-auto px-2 pt-1 pb-2">'],
    ["../board/CharterDialog.svelte", '<Field.FieldGroup class="-mx-1 min-h-0 gap-5 overflow-y-auto px-1 py-2">'],
    ["../board/NewSectionDialog.svelte", '<Field.FieldGroup class="-mx-1 min-h-0 gap-5 overflow-y-auto px-1 py-2">'],
    ["../board/PostDialog.svelte", '<Field.FieldGroup class="-mx-1 min-h-0 gap-5 overflow-y-auto px-1 py-2">'],
    ["../board/SectionEditDialog.svelte", '<Field.FieldGroup class="-mx-1 min-h-0 gap-5 overflow-y-auto px-1 py-2">'],
    ["../signature/WorkSignatureDialog.svelte", '<div class="-m-1 flex max-h-72 flex-col gap-1 overflow-y-auto p-1">'],
    [
      "../components/settings/PartnersSection.svelte",
      '<div class="-mt-1 flex min-h-0 flex-1 flex-col gap-px overflow-y-auto px-2 pt-1 pb-2.5">',
    ],
    [
      "../components/settings/ProvidersSection.svelte",
      '<div class="-m-1 flex min-h-0 flex-col gap-1 @2xl:overflow-y-auto p-1">',
    ],
  ];

  for (const [rel, needle] of spots) {
    it(`${rel.split("/").pop()} 的滚动容器有 gutter（4px + 负外边距抵回）`, () => {
      const s = stripCss(read(rel));
      expect(s, `没找到改后的容器行 → 有人改回去了 / 换了写法`).toContain(needle);
    });
  }

  it("InstallDialog 两个 FieldGroup（表单页签 + 题词页签）都给了左 gutter", () => {
    const s = stripCss(read("../mcp/InstallDialog.svelte"));
    const needle = '<Field.FieldGroup class="-mx-1 max-h-[66vh] gap-4 overflow-y-auto px-1 py-1">';
    expect(s.split(needle).length - 1, "两处要都在").toBe(2);
    expect(s, "原写法（左侧 0 padding）没清掉").not.toContain("overflow-y-auto py-1 pr-1");
  });
});
