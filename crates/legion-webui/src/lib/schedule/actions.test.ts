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
  it("左侧整块是可点控件（点名字/副标题/色标都切启停），关态有 off 标记", () => {
    const src = stripComments(track());
    // 可点的是外层 .toggle-zone Button，不是那颗 6px 色标（太小难点）
    const anchor = 'class="toggle-zone"';
    const zone = src.slice(src.indexOf(anchor), src.indexOf(anchor) + 900);
    expect(zone).toMatch(/onclick=\{onToggle\}/);
    expect(zone).toContain('data-action="toggle"');
    // 色标 + 名字 + 副标题都在这一块里 —— 整块可点
    expect(zone).toContain('class="swatch k-{kind}');
    expect(zone).toContain('class="col"');
    expect(zone).toContain('class="nm"');
    // 关态仍有 off 标记（形状随类型变，但开关语义不变）
    expect(zone).toMatch(/\!alarm\.enabled \? 'off' : ''/);
    // 删除按钮独立在外，不能嵌进 toggle-zone（否则点删除会冒泡触发开关）
    const zoneClose = src.indexOf('</Button>', src.indexOf(anchor));
    const delPos = src.indexOf('data-action="remove"');
    expect(delPos, "删除按钮必须在 toggle-zone 闭合之后").toBeGreaterThan(zoneClose);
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

  it("删除按钮默认隐藏、hover 整行才出现（必须 :global，否则 scoped 命不中 shadcn 子组件）", () => {
    const src = stripComments(track());
    // del 的 class 传给 shadcn Button 子组件 ⇒ scoped .del 命不中 ⇒ 常显（实测 bug）。
    // 守 .row :global(.del) 这个写法 + opacity:0 + hover 时 :1
    expect(src).toMatch(/\.row :global\(\.del\)/);
    const base = src.slice(src.indexOf(".row :global(.del)"), src.indexOf(".row :global(.del)") + 400);
    expect(base).toMatch(/opacity:\s*0/);
    expect(src).toMatch(/\.row:hover :global\(\.del\)[\s\S]{0,60}opacity:\s*1/);
    // 不许退回裸 scoped .del{opacity:0}（那条静默失效）
    expect(src).not.toMatch(/(^|\n)\s*\.del\s*\{[\s\S]{0,300}opacity:\s*0/);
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

  it("⭐ store.create 成功时也要 ++boardRev —— 建完不重算，快通道用户以为没建成", () => {
    const src = stripComments(store());
    const start = src.indexOf("async function create(");
    const fn = src.slice(start, src.indexOf("async function update("));
    expect(fn, "create 里没有 boardRev += 1 ⇒ 快通道建完界面不更新").toContain("boardRev += 1");
  });
});

describe("耗尽隐藏：默认过滤 + Switch 可找回", () => {
  it("分组前按 isExhausted 过滤，开关读 store.showExhausted", () => {
    const src = stripComments(panel());
    expect(src).toMatch(/scheduleStore\.showExhausted[\s\S]*?isExhausted\(a, nowSecs\)/);
    // 分组前先过滤耗尽；分组本身改成 groupsWithEmpty union 空组（煊 12-10 拍板空组也出组头）。
    expect(src).toMatch(/groupsWithEmpty\(visibleAlarms, rosterIds\)/);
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
  it("四种形状定义在 SHAPE 表里，尺寸逐字钉死（点太大→缩到 ~10px，菱形旋转后外接框对齐圆点=7px）", () => {
    const src = stripComments(track());
    const tbl = src.slice(src.indexOf("const SHAPE"), src.indexOf("function shapeStyle"));
    expect(tbl).toMatch(/once:\s*\{ w: "7px", h: "7px"/);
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
