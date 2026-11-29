/**
 * ⭐ **总协调行的皇冠贴最右，伙伴行的皇冠让开置顶钉**（煊 2026-11-29）
 *
 * ══════════════════════════════════════════════════════════════
 * 先读这段：为什么有这条，以及它**测不到什么**
 * ══════════════════════════════════════════════════════════════
 *
 * 煊的原话：「总协调的这个皇冠可不可以对齐到最右边…… 现在空一个位置」。
 *
 * ## 现场（改前）
 *
 * 两行都用 `right-7`。那个 `right-7` 的来历是**被逼的**：伙伴行右侧常驻一颗
 * `right-1` 的置顶钉（#527），皇冠两个都 `right-1` 会完全重叠 ⇒ 皇冠让开。
 *
 * 但总协调行**没有置顶钉** —— 它那个 `right-7` 是 24px 纯留白，看着就是「空一格」。
 *
 * ## 判据（不是「两边像素一样」）
 *
 * 每行的标记对齐的是**同一行里真正挨着它的东西**：
 *   · 伙伴行有钉 ⇒ 皇冠 `right-7` 让钉（否则两颗图标重叠）
 *   · 总协调行没钉 ⇒ 皇冠用 `right-1` 贴最右（跟伙伴行的钉同一条竖线）
 *
 * 实测（CDP 量 `getBoundingClientRect`，不是读类名）：
 *   改前 皇冠右边缘距行右 28px，伙伴行钉 4px
 *   改后 皇冠 4px，钉 4px
 *
 * ## ⚠️ 它测不到什么（别拿它当验收）
 *
 * · **测不到「看起来对不对」** —— 是不是真的齐、贴得多近，只有真机眼睛能定
 *   （PR 里贴了改前/改后截图）。
 * · **测不到 hover 态** —— 伙伴行 hover 出来的那颗皇冠仍在 `right-7`
 *   （它得让开**自己那行**的钉），跟总协调的 `right-1` 不同列。
 *   这是**故意的**：日常静态看到的那条线（皇冠 ↔ 钉）才要求对齐。
 *
 * ⚠️ 本仓库**没装 `@types/node`**，同样的取舍和写法见 `sidebar-brand.test.ts`。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const read = (rel: string) =>
  readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/**
 * 剥掉注释，只留真代码。
 *
 * ⚠️ **必须剥**：`App.svelte` 这次的注释里大段复述了 `right-7` / `right-1`
 * （解释为什么不这么写），不剥的话「不含 right-N」的断言会命中注释 ⇒ 恒绿。
 * 同一个坑见 `sidebar-brand.test.ts` / `chat-dock-toggle.test.ts`。
 */
function stripComments(s: string): string {
  return s
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const APP = stripComments(read("../../App.svelte"));
const MENU_ACTION = stripComments(read("./ui/sidebar/sidebar-menu-action.svelte"));

/** 切出 `{#snippet chiefBadge(…)} … {/snippet}` 这一段（总协调那颗标记的本体）。 */
function chiefBadgeBlock(src: string): string {
  const start = src.indexOf("{#snippet chiefBadge(");
  expect(start).toBeGreaterThan(-1);
  const end = src.indexOf("{/snippet}", start);
  expect(end).toBeGreaterThan(start);
  return src.slice(start, end);
}

describe("总协调行皇冠 · 贴最右（煊 2026-11-29 纠对齐）", () => {
  it("总协调那颗皇冠**不覆盖** `right`（用 MenuAction 自带的 right-1）", () => {
    const block = chiefBadgeBlock(APP);
    // class 那一行不许出现任何 right-* 覆盖
    const classLine = block.split("\n").find((l) => l.includes("cn(props.class")) ?? "";
    expect(classLine).not.toBe("");
    expect(classLine).not.toMatch(/\bright-\d/);
  });

  it("`MenuAction` 基类里确实是 `right-1` —— 上面那条「贴最右」全靠它", () => {
    // 这条防的是：有人把基类改成 right-2 / right-3，总协调的皇冠跟着漂走，
    // 而上面那条「不覆盖」的断言仍然绿。
    expect(MENU_ACTION).toContain("right-1");
  });

  it("伙伴行的皇冠仍是 `right-7` —— 它必须让开自己那行的置顶钉", () => {
    // ⚠️ 这条拦「顺手统一对齐」：两行都改成 right-1 会让皇冠和钉完全重叠
    //    （MenuAction 是 absolute 定位，后渲染的直接盖住前者）。
    expect(APP).toContain('"right-7",');
  });
});
