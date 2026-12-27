/**
 * ⭐ **#1793 壳层三项 · 那三条被 ui-kit 实扫打回 FAIL 的壳层信号**
 *
 * ══════════════════════════════════════════════════════════════
 * 先读这段：这个文件测的是什么，以及它**测不到什么**
 * ══════════════════════════════════════════════════════════════
 *
 * 来源：#1793（UX 全局问题总单）→ leevirs 12-27 分单，壳层三件归 rush。
 * 原始数据：hemo 的 ux-ui-agent-skills@3.1.1 实扫（`kit-scan.md` §2）：
 *
 *   | gate | 实测（改前） |
 *   |---|---|
 *   | verify_target_size @1280 | FAIL 2：`新建伙伴` 20×20、`收起 / 展开侧栏` 16×900 |
 *   | verify_reduced_motion | FAIL：reduce 下 39 个元素仍在动（live 复测 40，侧栏占 18） |
 *   | slop_tells（elevation） | MED：整页一种 shadow 档 —— 启发式，**不改**（见 §3） |
 *
 * ## 修法（壳层：App.svelte + app.css；不碰 ui/** / board/**）
 *
 * 1. 两个 `Sidebar.GroupAction`（新建部门 / 新建伙伴）加 `size-6` → 20→24
 * 2. `Sidebar.Rail` 加 `w-6 ltr:translate-x-0 rtl:translate-x-0 after:start-2` → 16×900 → 24×900
 *    （⚠️ translate 那两颗不能少：组件自带 `-translate-x-1/2`，只加 `w-6` 会把 rail
 *     往左推 12px —— 实测盖住「新建伙伴」按钮中心，按钮点不动）
 * 3. app.css 一条**全站** reduce 块：
 *    `@media (prefers-reduced-motion: reduce) { *, *::before, *::after { transition-duration: 0s !important } }`
 *    —— 起初只写了 `[data-slot="sidebar"] *`（盖住侧栏 18 个）；paxc 实测 todo 页还有 80 个
 *    （ui/button 的 transition-all、badge、toggle、progress、switch、tabs-trigger、
 *    tooltip-trigger、chevron…）。`transition-all` 在 ui/ 里 7 个文件都有，逐个改 vendored
 *    不值 → 走 paxc 建议的全局一刀。**不动 animation**（.agent-ring-busy / .proc-pill-edge
 *    已有各自的 reduce 块）。
 *
 * ## ⚠️ 它测不到什么（别拿它当验收）
 *
 * · **测不到真的 24×24** —— 这里只是源码文本级断言（类名在不在）；真渲染的
 *   `getBoundingClientRect` 靠 kit gate 或浏览器量（PR 里贴了前后读数）。
 * · **测不到 reduce 下真的没动** —— 文本断言只保证那条块还在；「40→0 / 80→0」是 kit 的
 *   `verify_reduced_motion` 打快照量的（要真跑）。
 * · **测不到 elevation** —— `slop_tells` 那条是静态快照（无浮层）的启发式 MED，
 *   面板里已有多档 shadow token（--shadow-pop/card/side/seg/knob）；不该为了过探针造假层级。
 *
 * ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）——
 *    同样的取舍和写法见 `chief-crown-align.test.ts` / `sidebar-brand.test.ts`。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const read = (rel: string) =>
  readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/** 剥掉注释只留真代码 —— App.svelte 的注释里复述了那些类名（说明 why），不剥会恒绿。 */
function stripComments(s: string): string {
  return s
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const APP = stripComments(read("../../App.svelte"));
const CSS = read("../../app.css");

describe("#1793 壳层 · target-size（WCAG 2.5.8 ≥ 24px）", () => {
  it("「新建伙伴」的 Sidebar.GroupAction 带 size-6（20→24）", () => {
    const m = APP.match(/<Sidebar\.GroupAction[^>]*partners\.newPartner[^>]*>/);
    expect(m, "找不到伙伴分组的 GroupAction").not.toBeNull();
    expect(m![0]).toContain('class="size-6"');
  });

  it("「新建部门」的 Sidebar.GroupAction 也带 size-6（同型按钮同尺寸，别漂成两种）", () => {
    const m = APP.match(/<Sidebar\.GroupAction[^>]*board\.newSection[^>]*>/);
    expect(m, "找不到部门分组的 GroupAction").not.toBeNull();
    expect(m![0]).toContain('class="size-6"');
  });

  it("Sidebar.Rail 带 w-6（16→24）+ 撤掉自带的 translate + after:start-2（线回原位）", () => {
    const m = APP.match(/<Sidebar\.Rail\b[^>]*>/);
    expect(m, "找不到 Sidebar.Rail").not.toBeNull();
    const tag = m![0];
    expect(tag).toContain("w-6");
    expect(tag).toContain("ltr:translate-x-0");
    expect(tag).toContain("rtl:translate-x-0");
    expect(tag).toContain("after:start-2");
    // ⚠️ 别再用 -right-* 去修位置：实测 -right-3 → 231..255 盖住「新建伙伴」按钮中心
    expect(tag).not.toMatch(/-right-/);
  });
});

describe("#1793 · prefers-reduced-motion（app.css 的全局 reduce 块）", () => {
  /** 最后一个 reduce 的 @media 块（我们那条在文件里排最后）—— 截到它的闭合大括号为止。 */
  const at = CSS.lastIndexOf("@media (prefers-reduced-motion: reduce)");
  const tail = at > -1 ? CSS.slice(at) : "";
  const block = tail.slice(0, tail.indexOf("\n}") + 2);

  it("有一条 reduce 块：*, *::before, *::after 的 transition-duration 压到 0", () => {
    expect(at, "找不到 prefers-reduced-motion: reduce 的 @media").toBeGreaterThan(-1);
    expect(block).toMatch(/\*,\s*\*::before,\s*\*::after\s*\{/);
    expect(block).toContain("transition-duration: 0s !important");
  });

  it("不动 animation（.agent-ring-busy / .proc-pill-edge 已有自己的 reduce 块）", () => {
    // 别把 animation-duration / animation 写进这条全局块 —— 会把靠 animation 撑着的静态状态清掉
    const body = block.replace(/\/\*[\s\S]*?\*\//g, "");
    expect(body).not.toMatch(/animation/);
  });
});
