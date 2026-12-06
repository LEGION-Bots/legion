/**
 * ⭐ **输入框外壳的三处一致性闸门** —— 三处共用一份壳，不许漂回三副长相。
 *
 * # 这次改的是什么
 *
 * 2026-12-06（煊）：「输入框我打算用矩形的，也就是跟聊天输入框一样的，
 * 而不是现在这样分隔线切开无边框。抽屉里的也改成这样。」
 *
 * | | 改前 | 改后 |
 * |---|---|---|
 * | 聊天 | `InputGroup.Root` 圆角框（issue 297 拆墙后就是这样） | 不变 |
 * | 待办新建 | `.compose` 一条 `border-top` + 无框 | `InputGroup.Root` 圆角框 |
 * | 笔记抽屉 | `.d-foot` 一条 `border-top` + 无框 | `InputGroup.Root` 圆角框 |
 *
 * # 为什么这个文件扫源码，而不是渲染断言
 *
 * 同 `panel-shadcn.test.ts`：全仓 0 个 `.svelte.test.ts`、没有 testing-library。
 * 真验「长得对不对」只能真机量 computedStyle（PR 里另附数值）。
 * 这一层保证的是**结构不会静默退回旧形态**。
 *
 * # 为什么光有 `panel-shadcn.test.ts` 不够
 *
 * 那两份判据锁的是「面板 / 抽屉各自的皮」，锁不到**跨文件**的事：
 *   · 三处是不是同一个壳（不是「都像框」）
 *   · 焦点环是不是只有一处定义
 *   · 分隔线是不是真的拆干净了
 * 跨文件的事只有跨文件的判据能锁。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 panel-shadcn.test.ts）
import { readFileSync } from "node:fs";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/**
 * 剔注释。
 *
 * ⚠️ 必须剔：这三个宿主的注释**大量复述**被删掉的旧类名和理由
 * （「原 `.d-input` 已去掉」「不再是一条分隔线」「旧注解写 input 无边框，已作废」……）。
 * 不剔的话判据会被自己的说明文字喂饱 —— 把代码全删了只留注释，测试照样绿。
 */
const stripComments = (src: string) =>
  src
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "");

const panel = stripComments(read("../todo/TodoPanel.svelte"));
const drawer = stripComments(read("../todo/TodoDrawer.svelte"));
const chat = stripComments(read("./ChatPane.svelte"));
const appCss = stripComments(read("../../app.css"));

/** 取某个文件的 `<style>` 段（没有则返回空串）。 */
const styleOf = (src: string) => {
  const i = src.indexOf("<style>");
  return i === -1 ? "" : src.slice(i);
};

/**
 * 取第一条匹配的规则体（从 `sel` 起到配对的 `}`）。
 *
 * ⚠️ 只取**规则体**而不是「从 sel 到文件尾」：后者会把后面别处的 `border-top`
 * 也算进这条规则里 —— 那种判据是宽匹配，改坏一处照样绿（本仓库踩过）。
 */
function ruleBody(src: string, sel: string): string {
  const i = src.indexOf(sel);
  if (i === -1) return "";
  let depth = 0;
  let started = false;
  for (let k = i; k < src.length; k++) {
    const ch = src[k];
    if (ch === "{") {
      depth++;
      started = true;
    } else if (ch === "}") {
      depth--;
      if (started && depth === 0) return src.slice(i, k + 1);
    }
  }
  return src.slice(i);
}

/** 文件里所有含 `composer-shell` 的 class 字面量（去引号）。 */
const shellClassLiterals = (src: string) =>
  [...src.matchAll(/class="([^"]*composer-shell[^"]*)"/g)].map((m) => m[1]);

/**
 * 取 `composer-shell` 所在的**整个 class 表达式**。
 *
 * ⚠️ 不能只取第一个字符串字面量 —— 聊天那处是
 * `cn("… composer-shell", agent && "has-disabled:opacity-100")`，
 * 第二个 class 在**另一个参数**里。第一版判据只取字面量 ⇒ 自己红了一次，
 * 而它红得是对的（我取错了）。
 */
function shellExpr(src: string): string {
  const i = src.indexOf("composer-shell");
  if (i === -1) return "";
  // 往前找最近的 `cn(` / `class={
  const open = Math.max(src.lastIndexOf("cn(", i), src.lastIndexOf("{cn(", i));
  const start = open === -1 ? i : open;
  let depth = 0;
  for (let k = start; k < src.length; k++) {
    const ch = src[k];
    if (ch === "(") depth++;
    else if (ch === ")") {
      depth--;
      if (depth === 0) return src.slice(start, k + 1);
    }
  }
  return src.slice(start, i + 200);
}

describe("输入框外壳：三处共用一份", () => {
  it("待办新建把 MarkdownInput 套在 InputGroup.Root（= .composer-shell）里", () => {
    const cls = shellClassLiterals(panel);
    expect(cls.length, "TodoPanel 里该有且只有一个 .composer-shell").toBe(1);
    expect(cls[0]).toContain("composer-shell");

    // 结构：壳的开标签必须在 MarkdownInput 之前，闭合在它之后
    const open = panel.indexOf("<InputGroup.Root");
    const md = panel.indexOf("<MarkdownInput", open);
    const close = panel.indexOf("</InputGroup.Root>", md);
    expect(open, "找不到套壳的 InputGroup.Root").toBeGreaterThan(-1);
    expect(md, "MarkdownInput 不在壳的开标签之后").toBeGreaterThan(open);
    expect(close, "壳没有在 MarkdownInput 之后闭合 —— 等于没套上").toBeGreaterThan(md);
  });

  it("笔记抽屉同样套壳", () => {
    const cls = shellClassLiterals(drawer);
    expect(cls.length, "TodoDrawer 里该有且只有一个 .composer-shell").toBe(1);

    const open = drawer.indexOf("<InputGroup.Root");
    const md = drawer.indexOf("<MarkdownInput", open);
    const close = drawer.indexOf("</InputGroup.Root>", md);
    expect(md, "MarkdownInput 不在壳的开标签之后").toBeGreaterThan(open);
    expect(close, "壳没有在 MarkdownInput 之后闭合").toBeGreaterThan(md);
  });

  it("聊天用的也是同一个壳（class 串里有 composer-shell）", () => {
    // 聊天那处是 `cn("… composer-shell", agent && …)` —— 表达式不是字面量 class
    expect(chat).toContain("composer-shell");
    expect(chat).toMatch(/InputGroup\.Root[\s\S]{0,400}composer-shell/);
  });

  it("三处都传 focusRing=\"host\"（环画在壳上，不画在编辑器里）", () => {
    for (const [name, src] of [
      ["TodoPanel", panel],
      ["TodoDrawer", drawer],
      ["ChatPane", chat],
    ] as const) {
      expect(src, `${name} 漏了 focusRing="host" —— 环会缩进壳里变成「框里套框」`).toContain(
        'focusRing="host"',
      );
    }
  });
});

describe("焦点环：只有一份定义", () => {
  it("app.css 里有一条画在壳上的环", () => {
    const body = ruleBody(appCss, ".composer-shell:has(.lg-md-content:focus-within)");
    expect(body, "app.css 里找不到壳上的焦点环规则").not.toBe("");
    expect(body).toContain("outline: 2px solid var(--primary)");
    expect(body).toContain("outline-offset: -2px");
  });

  it("环只认编辑区，不认整个壳（点附件按钮不该点亮整圈）", () => {
    const body = ruleBody(appCss, ".composer-shell:has(.lg-md-content:focus-within)");
    expect(body).toContain(":has(.lg-md-content:focus-within)");
    expect(body, "别用裸 :focus-within —— 附件按钮聚焦时也会点亮").not.toMatch(
      /:has\(\.lg-md\)\s*:focus-within|\.composer-shell:focus-within/,
    );
  });

  it("三个宿主里都不许再写这份环（写三份必漂）", () => {
    for (const [name, src] of [
      ["TodoPanel", panel],
      ["TodoDrawer", drawer],
      ["ChatPane", chat],
    ] as const) {
      expect(
        styleOf(src),
        `${name} 的 scoped style 里又写了一份壳上的焦点环 —— 只有 app.css 那处该有`,
      ).not.toMatch(/composer-shell[^{]*:has\([^{]*lg-md-content/);
    }
  });
});

describe("分隔线拆干净了（旧形态不许回来）", () => {
  it(".compose 不再有 border-top", () => {
    const body = ruleBody(styleOf(panel), ".compose {");
    expect(body, "TodoPanel 里找不到 .compose 规则").not.toBe("");
    expect(body, "留分隔线 + 加框 = 两道横线夹一个框，比无框更乱").not.toContain("border-top");
  });

  it(".d-foot 不再有 border-top", () => {
    const body = ruleBody(styleOf(drawer), ".d-foot {");
    expect(body, "TodoDrawer 里找不到 .d-foot 规则").not.toBe("");
    expect(body, "同上：分隔线和框不该同时存在").not.toContain("border-top");
  });

  it("抽屉的手柄锚点跟着壳走（data-resize-edge 在壳上，不在 .d-foot 上）", () => {
    // ⚠️ 手柄贴的是「用户看见的那条框」。壳有 border，.d-foot 现在没有 ——
    //    锚点留在 .d-foot 上 = 手柄飘在没有边框的地方。
    const dFootOpen = drawer.match(/<div class="d-foot"[^>]*>/);
    expect(dFootOpen, "找不到 .d-foot 的开标签").not.toBeNull();
    expect(dFootOpen![0], ".d-foot 上不该再有 data-resize-edge").not.toContain("data-resize-edge");

    const shell = drawer.match(/<InputGroup\.Root[\s\S]{0,300}?>/);
    expect(shell, "找不到抽屉的壳").not.toBeNull();
    expect(shell![0], "壳要带 data-resize-edge，否则拖拽手柄退化成 inline").toContain(
      "data-resize-edge",
    );
  });
});

describe("壳的两条必需 class（漏了会静默塌 / 静默半透明）", () => {
  it("h-auto —— 否则 InputGroup.Root 自带的 h-8 把编辑器压死", () => {
    // shadcn 的 `has-[>textarea]:h-auto` 对 `<div>` 不生效，必须显式给。
    for (const [name, cls] of [
      ["TodoPanel", shellClassLiterals(panel)[0]],
      ["TodoDrawer", shellClassLiterals(drawer)[0]],
      ["ChatPane", shellExpr(chat)],
    ] as const) {
      expect(cls, `${name} 的壳没有 h-auto`).toContain("h-auto");
    }
  });

  it("has-disabled:opacity-100 —— 否则空内容时整组 50% 透明", () => {
    // shadcn 的 InputGroup.Root 自带 `has-disabled:opacity-50`：组里任何后代
    // `:disabled` ⇒ 整组半透明。发送按钮空内容时 disabled ⇒ 连弹出的菜单都透。
    // 判据：**别让一个「顺手的状态样式」替我们决定「什么算不可用」**（#619）。
    for (const [name, cls] of [
      ["TodoPanel", shellClassLiterals(panel)[0]],
      ["TodoDrawer", shellClassLiterals(drawer)[0]],
      ["ChatPane", shellExpr(chat)],
    ] as const) {
      expect(cls, `${name} 的壳没有压住 has-disabled:opacity-50`).toContain(
        "has-disabled:opacity-100",
      );
    }
  });
});
