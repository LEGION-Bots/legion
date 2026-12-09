/**
 * 写操作接线判据 —— 4 条反馈里「点击开关 / 删除 / 隐藏耗尽」有没有真接上。
 *
 * ## 为什么要这个文件
 *
 * 写操作第一次进闹钟面板（之前 `写操作 UI = 0 处`）。三件事最容易「看着有、点了没反应」：
 *
 * 1. 色标画成了 `<span>`，没 onclick —— 点了没反应。
 * 2. 删除直接调 `remove()` 不弹确认 —— 物理删不可撤销，误触代价大。
 * 3. 快通道面板读 `quickBoard()`（非响应式），写后不重算 —— 数据改了界面不动。
 *
 * 跟 `wire.test.ts` 一样是**源码文本回归守卫**：本仓没有组件渲染基建，
 * 钉的是「这几处接线还在」，不是「真机行为已验证」（那由 CDP 真鼠标验）。
 */

// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，仓库没装 @types/node）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const track = () => readFileSync(new URL("./ScheduleTrack.svelte", import.meta.url), "utf8");
const panel = () => readFileSync(new URL("./SchedulePanel.svelte", import.meta.url), "utf8");
const store = () => readFileSync(new URL("./store.svelte.ts", import.meta.url), "utf8");

function stripComments(src: string): string {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/(^|[^:])\/\/.*$/gm, "$1");
}

describe("开关：色标兼做开关，点击走 store.setEnabled", () => {
  it("色标是带 onclick 的控件（不是死 span），且关态有 off 标记", () => {
    const src = stripComments(track());
    const anchor = 'class="swatch k-{kind}';
    const sw = src.slice(src.indexOf(anchor), src.indexOf(anchor) + 600);
    expect(sw).toMatch(/onclick=\{onToggle\}/);
    expect(sw).toContain('data-action="toggle"');
    // 关态仍有 off 标记（形状随类型变，但开关语义不变）
    expect(sw).toMatch(/\!alarm\.enabled \? 'off' : ''/);
  });

  it("面板的 onToggle 真的调 setEnabled（不是空函数）", () => {
    const src = stripComments(panel());
    expect(src).toMatch(/async function toggleEnabled[\s\S]*?scheduleStore\.setEnabled\(a\.id, !a\.enabled\)/);
    // 写操作不能塞进那个 refresh effect（成环白名单）—— 它必须是独立函数
    expect(src).toMatch(/onToggle=\{\(\) => toggleEnabled\(a\)\}/);
  });

  it("store.setEnabled 成功时 ++boardRev 并 refresh（快通道靠它重算）", () => {
    const src = stripComments(store());
    const fn = src.slice(src.indexOf("async function setEnabled"), src.indexOf("async function setEnabled") + 400);
    expect(fn).toContain("boardRev += 1");
    expect(fn).toContain("await refresh()");
  });
});

describe("删除：物理删 + 二次确认，不是点一下就删", () => {
  it("色标旁有独立删除按钮，onclick 只「请求删除」不直接删", () => {
    const src = stripComments(track());
    const del = src.slice(src.indexOf('data-action="remove"') - 300, src.indexOf('data-action="remove"') + 40);
    expect(del).toMatch(/onclick=\{onRemove\}/);
    const p = stripComments(panel());
    expect(p).toMatch(/function requestRemove\(a: Alarm\)[\s\S]*?scheduleStore\.requestRemove\(a\)/);
  });

  it("面板挂了 RemoveDialog；确认框的确认按钮调 confirmRemove", () => {
    const p = stripComments(panel());
    expect(p).toContain("<RemoveDialog />");
    const rm = stripComments(readFileSync(new URL("./RemoveDialog.svelte", import.meta.url), "utf8"));
    expect(rm).toMatch(/onclick=\{confirm\}/);
    expect(rm).toMatch(/scheduleStore\.confirmRemove\(\)/);
    // 文案说清不可逆（物理删、没回收站）
    expect(rm).toMatch(/removeWhat/);
  });

  it("store.remove 成功时 ++boardRev（快通道删后重算）", () => {
    const src = stripComments(store());
    const fn = src.slice(src.indexOf("async function remove("), src.indexOf("async function remove(") + 400);
    expect(fn).toContain("boardRev += 1");
  });
});

describe("耗尽隐藏：默认过滤 + Switch 可找回", () => {
  it("分组前按 isExhausted 过滤，开关读 store.showExhausted", () => {
    const src = stripComments(panel());
    expect(src).toMatch(/scheduleStore\.showExhausted[\s\S]*?isExhausted\(a, nowSecs\)/);
    expect(src).toMatch(/groupByAgent\(visibleAlarms\)/);
  });

  it("顶部有 Switch，onCheckedChange 写回 store", () => {
    const src = stripComments(panel());
    expect(src).toContain("<Switch");
    expect(src).toMatch(/onCheckedChange=\{\(v\) => scheduleStore\.setShowExhausted\(v\)\}/);
  });

  it("board 表达式仍保留 wire.test.ts 钉死的所有字面量（逗号前导加 boardRev 依赖）", () => {
    const src = stripComments(panel());
    const m = src.match(/const\s+board\s*=\s*\$derived\(([\s\S]*?)\);/);
    expect(m, "board 表达式被改写了").toBeTruthy();
    const expr = m![1]!;
    expect(expr).toContain("scheduleStore.boardRev");
    expect(expr).toContain("boardProp");
    expect(expr).toContain("isTauri");
    expect(expr).toContain("scheduleStore.board");
    expect(expr).toContain("quickBoard(range)");
  });
});

describe("形状：轨道点与左边符号共用 SHAPE 表", () => {
  it("四种形状定义在 SHAPE 表里，尺寸逐字钉死（点太大→缩到 ~10px，菱形保持 6px）", () => {
    const src = stripComments(track());
    const tbl = src.slice(src.indexOf("const SHAPE"), src.indexOf("function shapeStyle"));
    expect(tbl).toMatch(/once:\s*\{ w: "6px", h: "6px"/);
    expect(tbl).toMatch(/daily:\s*\{ w: "10px", h: "10px"/);
    expect(tbl).toMatch(/weekly:\s*\{ w: "10px", h: "10px"/);
    expect(tbl).toMatch(/every:\s*\{ w: "16px", h: "6px"/);
  });

  it("轨道点和左边符号都走 shapeStyle(kind)，不允许各自写死尺寸", () => {
    const src = stripComments(track());
    // 两处调用：轨道点 style 一处、符号 style 一处 —— 正好 2 次
    const calls = src.match(/shapeStyle\(kind\)/g) ?? [];
    expect(calls.length, "轨道点和符号必须共用 shapeStyle —— 各写各的会漂移").toBe(2);
    // CSS 里不许再留 .pt.k-* 的死尺寸（否则表里改了、CSS 不改，判据又咬空）
    expect(src).not.toMatch(/\.pt\.k-daily\s*\{[^}]*width:/);
  });

  it("左边符号的菱形旋转走内联（scoped .swatch.k-once 命不中 shadcn 子组件）", () => {
    const src = stripComments(track());
    // 符号 style 上必须有 once → rotate 的内联分支
    expect(src).toMatch(/kind === 'once' \? 'transform: rotate\(45deg\);'/);
    // 不许退回无效的 scoped 规则（那条只留 unused selector 警告，computed 是 none）
    expect(src).not.toMatch(/\.swatch\.k-once\s*\{[^}]*transform/);
  });

  it("左边有竖条带：.name::before，整行高、agent 色", () => {
    const src = stripComments(track());
    const bar = src.slice(src.indexOf(".name::before"), src.indexOf(".name::before") + 200);
    expect(bar).toMatch(/left:\s*0/);
    expect(bar).toMatch(/top:\s*0/);
    expect(bar).toMatch(/bottom:\s*0/);
    expect(bar).toMatch(/background:\s*var\(--ag\)/);
  });
});
