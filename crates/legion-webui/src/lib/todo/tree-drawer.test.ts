/**
 * ⭐ **待办左树的窄屏抽屉（#1568）** —— 源码接线判据。
 *
 * # 是什么
 *
 * 2026-12-15 煊：「待办 的确 没做 小 屏幕 响应式 适配 .左边 侧栏 没有 变抽屉」
 * → 拍板 **A：汉堡 + 覆盖式抽屉**，汉堡放在**标题左边**（`PlatformPanel.leading`）。
 *
 * # 要护住的几件事
 *
 * | 判据 | 静默丢掉的后果 |
 * |---|---|
 * | 判档复用 `lib/layout/columns.ts` 的 `nextTierOfWindow`（不自己写 1008） | 两套阈值：外壳把左栏收成 56px 了，待办的树还硬占 244 |
 * | `treeAsDrawer` 用**窗口**口径（activeTier），不拿 `bodyW`/`narrow` | 树收起来 → 内容变宽 → 又显示树 ⇒ 反馈环（一收一放） |
 * | 汉堡在 `<h2>` 之前（leading），且只在 treeAsDrawer 时渲染 | 大档下多一个点了没东西的按钮 |
 * | 4 个导航入口都走 `pick`（选完关抽屉） | 小屏下选完列表遮罩还盖着，看起来像没点中 |
 * | Esc / 遮罩 都能关 | 只能靠再点一次汉堡 |
 * | 回大档 `treeOpen = false` | 下次缩回小屏，抽屉自己弹出来 |
 * | `.tree.as-drawer` 绝对定位 + `--pane` 底 + z-index 压在 TodoDrawer(20) 之上 | 透明底透出下面的文字 / 被详情抽屉压着点不到 |
 *
 * # 为什么扫源码而不是渲染
 *
 * 同 `panel-shadcn.test.ts`：全仓 0 个 `.svelte.test.ts`、没有 testing-library；
 * 真验「点下去的观感」走快通道 + 截图（PR 里另附）。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 me-label.test.ts）
import { readFileSync } from "node:fs";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** 剔注释（同 `panel-shadcn.test.ts`）—— 注释里大量复述旧写法，不剔会喂饱判据 */
const stripComments = (src: string) =>
  src
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

const PANEL = "TodoPanel.svelte";
const panel = stripComments(read(PANEL));
const shell = stripComments(read("../components/PlatformPanel.svelte"));
const zh = stripComments(read("../i18n/messages/zh.ts"));
const en = stripComments(read("../i18n/messages/en.ts"));

/** 切一个 CSS 块（从选择器到它的 `}`）—— 只看这一块，别被别的规则串味 */
const cssBlock = (sel: string) => {
  const i = panel.indexOf(sel);
  if (i < 0) return "";
  const end = panel.indexOf("}", i);
  return panel.slice(i, end + 1);
};

describe("判档：复用列宽档位的唯一入口，不另造阈值", () => {
  it("从 $lib/layout/columns 导入 nextTierOfWindow / tierOfWindow", () => {
    expect(panel).toMatch(
      /import\s*\{[^}]*\bnextTierOfWindow\b[^}]*\btierOfWindow\b[^}]*\}\s*from\s*"\$lib\/layout\/columns"/,
    );
  });

  it("不出现硬编码的 1008（阈值只在 columns.ts 里）", () => {
    expect(panel).not.toMatch(/\b1008\b/);
  });

  it("没有宽度 @media 断点 —— 唯一的 @media 是 prefers-reduced-motion", () => {
    const medias = panel.match(/@media[^{]*/g) ?? [];
    expect(medias.length).toBeGreaterThan(0);
    for (const m of medias) expect(m).toContain("prefers-reduced-motion");
  });

  it("activeTier 是窗口口径（tier ?? tierOfWindow(winW)），且听 resize", () => {
    expect(panel).toMatch(
      /const activeTier = \$derived<Tier>\(tier \?\? \(winW > 0 \? tierOfWindow\(winW\) : "large"\)\)/,
    );
    expect(panel).toMatch(/window\.addEventListener\("resize"/);
  });

  it("treeAsDrawer 只认 activeTier —— 不拿 narrow / bodyW（内容宽）当判据（会成环）", () => {
    const line = panel.match(/const treeAsDrawer =[^\n]*/)?.[0] ?? "";
    expect(line).toContain('activeTier !== "large"');
    expect(line).not.toContain("narrow");
    expect(line).not.toContain("bodyW");
  });
});

describe("汉堡：标题左边，只在窄屏（树变抽屉）时出现", () => {
  it("PlatformPanel 的 leading 渲染在 <h2> 之前", () => {
    const lead = shell.indexOf("{@render leading()}");
    const h2 = shell.indexOf("<h2>{title}</h2>");
    expect(lead).toBeGreaterThan(-1);
    expect(h2).toBeGreaterThan(-1);
    expect(lead).toBeLessThan(h2);
  });

  it("TodoPanel 传 leading snippet，且用 treeAsDrawer 包着", () => {
    expect(panel).toMatch(/\{#snippet leading\(\)\}\s*\{#if treeAsDrawer\}/);
  });

  it("汉堡是带 aria 的开关：aria-label / aria-expanded / toggle onclick", () => {
    expect(panel).toMatch(/aria-label=\{t\(\)\.todo\.tree\.toggle\}/);
    expect(panel).toMatch(/aria-expanded=\{treeOpen\}/);
    expect(panel).toMatch(/onclick=\{\(\) => \(treeOpen = !treeOpen\)\}/);
  });

  it("i18n：zh 和 en 都有 todo.tree.toggle", () => {
    expect(zh).toMatch(/tree:\s*\{\s*toggle:\s*"[^"]+"/);
    expect(en).toMatch(/tree:\s*\{\s*toggle:\s*"[^"]+"/);
  });
});

describe("树抽屉的渲染开关", () => {
  it("nav 上两个 class 开关：as-drawer / open", () => {
    expect(panel).toMatch(/class:as-drawer=\{treeAsDrawer\}/);
    expect(panel).toMatch(/class:open=\{treeAsDrawer && treeOpen\}/);
  });

  it("遮罩只在 treeAsDrawer && treeOpen 时渲染，点它走 closeTreeDrawer", () => {
    expect(panel).toMatch(/\{#if treeAsDrawer && treeOpen\}[\s\S]{0,200}class="tree-scrim"/);
    expect(panel).toMatch(/closeTreeDrawer\(\)/);
  });

  it("Tbody 是定位锚点（position: relative）", () => {
    expect(cssBlock(".tbody {")).toContain("position: relative;");
  });

  it("抽屉样式：绝对定位、默认 display:none、.open 才 flex、有 --pane 底", () => {
    const block = cssBlock(".tree.as-drawer {");
    expect(block).toContain("position: absolute;");
    expect(block).toContain("display: none;");
    expect(block).toContain("background: var(--pane);");
    expect(block).toContain("z-index: 31;");

    const openBlock = cssBlock(".tree.as-drawer.open {");
    expect(openBlock).toContain("display: flex;");
  });

  it("遮罩 z-30 / 抽屉 z-31 —— 都压在详情抽屉（TodoDrawer scrim z-20）之上", () => {
    expect(cssBlock(".tree-scrim {")).toContain("z-index: 30;");
    expect(cssBlock(".tree.as-drawer {")).toContain("z-index: 31;");
    // 详情抽屉那边是 20 —— 这里顺手把「谁大」这一条钉死
    const drawer = stripComments(read("TodoDrawer.svelte"));
    expect(drawer).toMatch(/\.scrim \{[\s\S]*?z-index: 20;/);
  });
});

describe("关闭路径：选完 / Esc / 回大档", () => {
  it("4 个导航入口都走 pick；todoStore.select 只在 pick 里出现 1 次", () => {
    expect((panel.match(/onclick=\{\(\) => pick\(/g) ?? []).length).toBe(4);
    expect((panel.match(/todoStore\.select\(/g) ?? []).length).toBe(1);
    expect(panel).toMatch(
      /function pick\(next: TodoSelection\) \{\s*treeOpen = false;\s*void todoStore\.select\(next\);\s*\}/,
    );
  });

  it("Esc 关抽屉：window keydown → onWindowKeydown，只看 treeAsDrawer && treeOpen", () => {
    expect(panel).toMatch(/onkeydown=\{onWindowKeydown\}/);
    const fn = panel.match(/function onWindowKeydown\(e: KeyboardEvent\) \{[\s\S]*?\n  \}/)?.[0] ?? "";
    expect(fn).toContain('e.key === "Escape"');
    expect(fn).toContain("treeAsDrawer && treeOpen");
    expect(fn).toContain("treeOpen = false");
  });

  it("回大档复位 treeOpen（不然缩回小屏时抽屉会自己弹出来）", () => {
    expect(panel).toMatch(/\$effect\(\(\) => \{\s*if \(!treeAsDrawer\) treeOpen = false;\s*\}\);/);
  });
});
