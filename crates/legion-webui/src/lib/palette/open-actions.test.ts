/**
 * 技能 palette 行尾「打开技能 / 打开目录」按钮的**接线闸门**。
 *
 * 2026-12-12 煊：给技能 item 右下角加两个图标按钮，用 opener，hover / 选中时显示。
 *
 * # 为什么扫源码而不是渲染
 *
 * 同 `panel-shadcn.test.ts`：全仓没有 `.svelte.test.ts`、没有 testing-library，
 * 真验「点了对不对 / 显隐时机对不对」只能真机 CDP（PR 另附截图）。
 * 这一层锁的是**接线不会被顺手删掉**——尤其是「点了按钮却连带插卡」这种
 * 编译全过、肉眼要走一遍才发现的事故。
 *
 * # 三条判据（任何一条断了都不该绿）
 *
 * 1. **两个按钮存在、绑对回调** —— `onopenfile` / `onopenfolder` 从 TriggerPalette
 *    一路接到宿主的 `openWithDefault` / `revealInFolder`。少了任一段，按钮点了没反应。
 * 2. **mousedown 防插卡** —— CommandItem 用 mousedown 触发 onselect（插技能卡）。
 *    按钮 mousedown 必须 `stopPropagation`，否则点「打开技能」会连带把卡插进输入框。
 * 3. **按钮只在 skill 行画** —— 兜底模板 / 命令没有 SKILL.md，画了是骗人。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 panel-shadcn.test.ts）
import { readFileSync } from "node:fs";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** 剔注释——本文件注释大量复述类名，不剔会被注释自己喂饱（同 panel-shadcn.test.ts）。 */
const stripComments = (src: string) =>
  src
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "");

const palette = stripComments(read("../components/palette/TriggerPalette.svelte"));
const input = stripComments(read("../components/MarkdownInput.svelte"));

describe("palette 行尾打开按钮", () => {
  it("两个按钮绑对回调（open-skill / open-folder 各接一个 prop）", () => {
    expect(palette).toMatch(/data-slot="palette-open-skill"[\s\S]{0,300}onclick=\{\(\) => onopenfile\?\.\(row\.entry\)\}/);
    expect(palette).toMatch(/data-slot="palette-open-folder"[\s\S]{0,300}onclick=\{\(\) => onopenfolder\?\.\(row\.entry\)\}/);
  });

  it("mousedown 同时 preventDefault + stopPropagation（防插卡 + 保焦点）", () => {
    // 两个 Button 各有一段 onmousedown，且段内两件事都在
    const blocks = palette.match(/onmousedown=\{\(e\) => \{[\s\S]*?\}\}/g) ?? [];
    expect(blocks.length).toBeGreaterThanOrEqual(2);
    for (const b of blocks.slice(0, 2)) {
      expect(b).toMatch(/e\.preventDefault\(\)/);
      expect(b).toMatch(/e\.stopPropagation\(\)/);
    }
  });

  it("onopenfile/onopenfolder 从 Props 解构出来（不然回调是 undefined）", () => {
    expect(palette).toMatch(/onopenfile,[\s\S]{0,80}onopenfolder,/);
  });

  it("只在 skill 行画按钮（兜底模板 / 命令没有 SKILL.md）", () => {
    // 取 open-actions 之前最近的一个 {#if} —— 必须是 skill 判断。
    // 不用固定窗口（class 数组有十几行，窗口会误伤）；锁定「最近的 if」。
    const i = palette.indexOf('data-slot="palette-open-actions"');
    expect(i).toBeGreaterThan(0);
    const before = palette.slice(0, i);
    const lastIf = before.lastIndexOf("{#if");
    expect(before.slice(lastIf)).toMatch(/^\{#if row\.entry\.kind === "skill"\}/);
  });

  it("宿主用 opener：openWithDefault 打开技能文件、revealInFolder 定位目录", () => {
    expect(input).toMatch(/ipc\.call\(cmd, \{ path \}\)/);
    expect(input).toMatch(/"openWithDefault", entry\.path, t\(\)\.editor\.openFailed/);
    expect(input).toMatch(/"revealInFolder", entry\.path, t\(\)\.lightbox\.actionFailed/);
  });

  it("组件本身不 import ipc（遵守 A5：组件只上报意图，宿主执行）", () => {
    const imports = palette.match(/^import .*from .*;?$/gm) ?? [];
    for (const line of imports) expect(line).not.toMatch(/\$lib\/ipc/);
  });

  it("中文基准有两条新文案，en 同形状（TS 强制，这里只确认没被注释掉）", () => {
    const zh = stripComments(read("../i18n/messages/zh.ts"));
    const en = stripComments(read("../i18n/messages/en.ts"));
    expect(zh).toMatch(/openSkill: \(name: string\) => /);
    expect(zh).toMatch(/openFolder: \(name: string\) => /);
    expect(en).toMatch(/openSkill: \(name: string\) => /);
    expect(en).toMatch(/openFolder: \(name: string\) => /);
  });
});
