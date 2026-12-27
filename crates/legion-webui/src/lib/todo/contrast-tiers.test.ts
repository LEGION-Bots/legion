/**
 * #1793 第一单 —— 「对比度三件」在白板之外的那一半（2026-12-27）。
 *
 * 部门白板（`lib/board/**`）归 cet 在改，这一单不动它；这里的判据只锁
 * **白板之外**的落点 —— 待办面板 / 抽屉，以及 `--muted-foreground` 这个全站 token。
 *
 * ## 锁了什么（每条都对应一次实扫 / 实算的 fail）
 *
 * | 项 | 原来的值 | 实测对比 | 现在 | 实测对比 |
 * |---|---|---|---|---|
 * | `--muted-foreground` 浅色 | `oklch(0.556 0 0)` #737373 | on `--sunken` 4.16 · on `--sidebar` 4.34 | `oklch(0.51 0 0)` #666 | 5.05 / 5.31 |
 * | 已完成标题 `.rt.done` | `--text-4` | 浅 3.25 / 深 3.48 | `--text-3` | 浅 5.01 / 深 5.73 |
 * | 已取消标题 `.rt.cancelled` | `--text-5` | 浅 2.24 / 深 2.20 | `--text-3` | 同上 |
 * | 勾选圈圆环 `.ck::after` | `--border-hi` | 浅 1.73 / 深 1.69 | `--text-3` | 5.01 / 5.73 |
 * | 勾选圈命中区 `.ck` | 17×17 | < 24（WCAG 2.5.8） | 24×24，圆环仍 17（`::after` 画） | — |
 *
 * ## ⚠️ 为什么是「读 CSS 文本 + 算数」而不是渲染断言
 *
 * 同 `composer-frame.test.ts`：vitest 没有 DOM 环境，CSS 文件又被 stub 成空串。
 * 这一层保证「档位不会静默退回去」；**真渲染的对照在 PR 里另附截图与实测数值**。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 composer-frame.test.ts）
import { readFileSync } from "node:fs";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

const stripComments = (src: string) =>
  src
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "");

const tailwind = stripComments(read("../../tailwind.css"));
const appCss = stripComments(read("../../app.css"));
const panel = stripComments(read("./TodoPanel.svelte"));
const drawer = stripComments(read("./TodoDrawer.svelte"));

/** 取 `src` 的 `<style>` 段（没有则空串）。 */
const styleOf = (src: string) => {
  const i = src.indexOf("<style>");
  return i === -1 ? "" : src.slice(i);
};
const panelCss = styleOf(panel);

/** 取一条规则的整块（从 `sel` 起到配对的 `}`）。切不出来 = 空串。 */
function ruleBody(src: string, sel: string): string {
  const i = src.indexOf(sel);
  if (i === -1) return "";
  let depth = 0;
  let started = false;
  for (let k = i; k < src.length; k++) {
    if (src[k] === "{") {
      depth++;
      started = true;
    } else if (src[k] === "}") {
      depth--;
      if (started && depth === 0) return src.slice(i, k + 1);
    }
  }
  return "";
}

// ─────────────────────────────── 颜色算术 ───────────────────────────────

const srgbToLin = (c: number) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);

/** `#rrggbb` → 线性 RGB（0..1 三元组） */
function hexLin(hex: string): [number, number, number] {
  const h = hex.replace("#", "");
  const [r, g, b] = [0, 2, 4].map((i) => srgbToLin(parseInt(h.slice(i, i + 2), 16) / 255));
  return [r, g, b];
}

/**
 * `oklch(L 0 0)`（无彩灰阶）→ 线性 RGB。
 * C=0 时 l=m=s=L³，三条矩阵行加起来都等于 1 ⇒ R=G=B=L³。只够算灰阶 token，够用。
 */
function oklchGrayLin(L: number): [number, number, number] {
  const v = L ** 3;
  return [v, v, v];
}

const relLum = ([r, g, b]: [number, number, number]) => 0.2126 * r + 0.7152 * g + 0.0722 * b;
const contrast = (a: [number, number, number], b: [number, number, number]) => {
  const [hi, lo] = [relLum(a), relLum(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
};

/** 从 app.css 的 `tok: light-dark(#浅, #深)` 取一支（0=浅 1=深）。认不出 → null（断言会直接红）。 */
function lightDark(tok: string, branch: 0 | 1): string | null {
  const m = new RegExp(`${tok}:\\s*light-dark\\(([^,]+),\\s*([^)]+)\\)`).exec(appCss);
  if (!m) return null;
  const pick = m[branch + 1].trim();
  return pick.startsWith("#") ? pick : null;
}

// ─────────────────────────────── ① token ───────────────────────────────

describe("① `--muted-foreground` 浅色档（原 0.556 在 --sunken / --sidebar 上 4.16 / 4.34 不过 AA）", () => {
  const darkIdx = tailwind.indexOf(':root[data-theme="dark"]');
  const rootBlock = darkIdx === -1 ? "" : tailwind.slice(0, darkIdx);
  const lightBlock = ruleBody(tailwind, ':root[data-theme="light"]');

  it(":root 的 light-dark 浅支 = oklch(0.51 0 0)", () => {
    expect(rootBlock, "切不出 :root 段（后面是假绿）").not.toBe("");
    const m = /--muted-foreground:\s*light-dark\(oklch\(([\d.]+)\s+0\s+0\)/.exec(rootBlock);
    expect(m, "浅支不是 oklch(L 0 0) —— 改法换了就说清楚，别让这条静默失配").not.toBeNull();
    expect(Number(m![1])).toBeCloseTo(0.51, 3);
  });

  it('`[data-theme="light"]` 段跟 :root 浅支同值（不许单边改）', () => {
    const m = /--muted-foreground:\s*oklch\(([\d.]+)\s+0\s+0\)/.exec(lightBlock);
    expect(m, "切不出 light 段的 --muted-foreground").not.toBeNull();
    expect(Number(m![1])).toBeCloseTo(0.51, 3);
  });

  it("⭐ 算数：浅色 --muted-foreground 打在 --sunken 与 --sidebar 上都 ≥ 4.5", () => {
    const m = /--muted-foreground:\s*light-dark\(oklch\(([\d.]+)\s+0\s+0\)/.exec(rootBlock);
    const fg = oklchGrayLin(Number(m![1]));
    const sunken = hexLin(lightDark("--sunken", 0)!);
    const sidebar = oklchGrayLin(0.985); // --sidebar 浅 = oklch(0.985 0 0) ≈ #f5f5f5
    expect(contrast(fg, sunken), "浅色 muted-foreground 打在 --sunken 底上又掉线了").toBeGreaterThanOrEqual(4.5);
    expect(contrast(fg, sidebar), "浅色 muted-foreground 打在 --sidebar 底上又掉线了").toBeGreaterThanOrEqual(4.5);
  });

  it("深色支没动（0.708，7.10:1 本来就过）", () => {
    expect(rootBlock).toMatch(
      /--muted-foreground:\s*light-dark\(oklch\(0\.51 0 0\),\s*oklch\(0\.708 0 0\)\)/,
    );
  });
});

// ─────────────────────── ② 已结案语境的档位（白板外）───────────────────────

describe("② 已完成 / 已取消标题的淡色档 = `--text-3`（原 text-4 3.25 / text-5 2.24）", () => {
  it("TodoPanel：`.rt.done` 用 --text-3，且不自带划线", () => {
    const body = ruleBody(panelCss, ".rt.done {");
    expect(body, "切不出 .rt.done 规则（后面是假绿）").not.toBe("");
    expect(body).toMatch(/color:\s*var\(--text-3\)/);
    expect(body, "划线只挂 .rt.done.approved").not.toMatch(/line-through/);
  });

  it("TodoPanel：`.rt.cancelled` 用 --text-3（原 text-5），划线保留", () => {
    const body = ruleBody(panelCss, ".rt.cancelled {");
    expect(body, "切不出 .rt.cancelled 规则").not.toBe("");
    expect(body).toMatch(/color:\s*var\(--text-3\)/);
    expect(body).toMatch(/line-through/);
  });

  it("TodoDrawer：titleBtnDone / titleBtnCancelled 都是 text-3 + 划线", () => {
    const done = /const titleBtnDone = "([^"]*)"/.exec(drawer)?.[1] ?? "";
    const cancelled = /const titleBtnCancelled = "([^"]*)"/.exec(drawer)?.[1] ?? "";
    expect(done, "切不出 titleBtnDone").not.toBe("");
    expect(cancelled, "切不出 titleBtnCancelled").not.toBe("");
    for (const s of [done, cancelled]) {
      expect(s).toContain("--text-3");
      expect(s).not.toContain("--text-4");
      expect(s).not.toContain("--text-5");
      expect(s).toContain("line-through");
    }
  });

  it("⭐ 算数：`--text-3` 在两套主题的 --pane / --sunken 上都 ≥ 4.5", () => {
    for (const branch of [0, 1] as const) {
      const fg = hexLin(lightDark("--text-3", branch)!);
      for (const bgTok of ["--pane", "--sunken"] as const) {
        const bg = hexLin(lightDark(bgTok, branch)!);
        expect(
          contrast(fg, bg),
          `${branch === 0 ? "浅" : "深"}色 --text-3 on ${bgTok}`,
        ).toBeGreaterThanOrEqual(4.5);
      }
    }
  });
});

// ───────────────────────── ③ 待办勾选圈 ─────────────────────────

describe("③ 待办勾选圈 `.ck`：圆环 --text-3 + 命中区 24×24（圆环仍 17）", () => {
  const base = ruleBody(panelCss, "  .ck {");
  const ring = ruleBody(panelCss, "  .ck::after {");

  it("命中区 24×24（WCAG 2.5.8），不是 17", () => {
    expect(base, "切不出 .ck 规则（后面是假绿）").not.toBe("");
    expect(base).toMatch(/width:\s*24px/);
    expect(base).toMatch(/height:\s*24px/);
    expect(base, "`.ck` 自己不该再有 17px 宽").not.toMatch(/width:\s*17px/);
  });

  it("圆环画在 ::after 上（inset 3.5px → 17×17），颜色 --text-3 不是 --border-hi", () => {
    expect(ring, "切不出 .ck::after 规则").not.toBe("");
    expect(ring).toMatch(/inset:\s*3\.5px/);
    expect(ring).toMatch(/border:[^;]*var\(--text-3\)/);
    expect(ring, "圆环不许回到 --border-hi（1.73:1）").not.toMatch(/--border-hi/);
  });

  it("四态的填充 / 边框都跟到 ::after（别留在 .ck 自己身上 —— 那是空样式）", () => {
    const doneRing = ruleBody(panelCss, "  .ck.done::after {");
    expect(doneRing).toMatch(/background:\s*var\(--ok\)/);
    expect(doneRing).toMatch(/border-color:\s*var\(--ok\)/);
    expect(ruleBody(panelCss, "  .ck.cancelled::after {")).toMatch(/background:\s*var\(--sunken\)/);
    expect(ruleBody(panelCss, "  .ck.doing::before {")).toMatch(/inset:\s*1\.5px/);
  });

  it("hover 也跟到 ::after 上（不然 hover 时圆环不动 → 「能点」这个信号丢了）", () => {
    expect(panelCss).toMatch(/\.ck:not\(\.done\):not\(\.doing\):not\(\.cancelled\):hover::after\s*\{/);
    expect(panelCss).toMatch(/\.ck\.done:hover::after\s*\{/);
    expect(panelCss, "旧的 .ck.done:hover（无 ::after）不该还在").not.toMatch(/\.ck\.done:hover\s*\{/);
  });

  it("⭐ 圆环退到文字后面（`::after` z-index:-1 + `.ck` isolation）—— 不然实心圆把 ✓ 盖住（快通道真踩）", () => {
    expect(base).toMatch(/isolation:\s*isolate/);
    expect(ring).toMatch(/z-index:\s*-1/);
  });

  it("⭐ 算数：--text-3 打在 --pane / --sunken / --accent 上都 ≥ 3（WCAG 1.4.11 非文本）", () => {
    const accent: Record<0 | 1, string> = { 0: "#eef0f4", 1: "#23232b" }; // app.css --accent 浅 / 深
    for (const branch of [0, 1] as const) {
      const fg = hexLin(lightDark("--text-3", branch)!);
      const bgs = [lightDark("--pane", branch)!, lightDark("--sunken", branch)!, accent[branch]];
      for (const bg of bgs) {
        expect(contrast(fg, hexLin(bg)), `${branch === 0 ? "浅" : "深"}色圆环 on ${bg}`).toBeGreaterThanOrEqual(3);
      }
    }
  });
});
