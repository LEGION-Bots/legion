/**
 * ⭐ **单条 todo 删除入口的接线闸门** —— 不许让 `deleteItem` 再变成
 * 「能力完整、入口缺失、不报错」。
 *
 * # 这个病是什么
 *
 * core 有 `delete_item`（软删成 cancelled）、IPC 有 `delete_todo_item`、
 * store 有 `deleteItem(id)` —— 三层全通。但历史上前端**零调用点**：
 * 用户在界面上找不到任何按钮能删掉一条待办，看着像「删不掉」。
 * CI 十道闸门没一格在问「这个函数到底有没有被调用」。
 *
 * 2026-12-05 煊说「我们只需要给这个 cancelled 接个线就完事了」——
 * 于是接线本身要变成一条判据：谁把这行删了，闸门就得红。
 *
 * # 为什么扫源码而不是渲染
 *
 * 同 `me-label.test.ts`：全仓 0 个 `.svelte.test.ts`、没有 testing-library，
 * 真验「按钮在不在屏幕上」只能真机截图（PR 里另写）。
 * 这一层只保证「接线不会被静默删掉」。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 me-label.test.ts）
import { readFileSync } from "node:fs";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** 剔注释：注释里写着 `deleteItem` 说明「为什么必须接线」，不剔会自己给自己造绿。 */
const stripComments = (src: string) =>
  src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

const DRAWER = "TodoDrawer.svelte";

describe("取消入口接线（对用户是「取消」，不是删除）", () => {
  it(`${DRAWER}：取消按钮真的调 store.deleteItem`, () => {
    const src = stripComments(read(DRAWER));
    expect(
      src,
      "取消按钮必须调 todoStore.deleteItem —— 不能只挂个样式又变成零调用点",
    ).toMatch(/await todoStore\.deleteItem\(cur\.id\)/);
  });

  it(`${DRAWER}：取消入口只出现一处（pending/doing 的按钮行）`, () => {
    const src = stripComments(read(DRAWER));
    // cancelled 条目已经取消了，再取消一次没意义。
    // 2026-12-07 煊定：done 也不给 —— 字段区那一整行已拿掉，取消只剩按钮行一处。
    // 锁「刚好一处」而不是「非 cancelled」：后者太宽，字段区那份长回来照样绿。
    const calls = (src.match(/void deleteOne\(\)/g) ?? []).length;
    expect(calls, `取消入口应该正好 1 处（只 pending/doing 的按钮行），实际 ${calls}`).toBe(1);
    expect(src, "字段区的 `d-field d-del` 取消行已拿掉，不许长回来").not.toMatch(/d-field d-del/);

    const start = src.indexOf("{#snippet noteTools");
    const end = src.indexOf("{/snippet}", start);
    expect(start, "`noteTools` snippet 不见了：取消入口就没了").toBeGreaterThan(-1);
    expect(src.slice(start, end), "取消必须住在 noteTools 里").toMatch(/void deleteOne\(\)/);
  });

  it(`${DRAWER}：cancelled 条目不渲染那个输入框（所以不会出现死按钮）`, () => {
    // 取消入口住在按钮行，而按钮行只在 composer 里 —— composer 对 cancelled 是不渲染的。
    // 这两件事必须一起锁：哪天有人让 composer 对 cancelled 也渲染（比如想允许补笔记），
    // 取消按钮就会凭空出现在已经取消的条目上，点下去 deleteOne() 直接 return，静默不动。
    const src = stripComments(read(DRAWER));
    expect(
      src,
      "cancelled 必须走「不能再加笔记」那条分支，不能落到带 toolbar 的 composer 上",
    ).toMatch(/\{#if item\.status === "cancelled"\}[\s\S]{0,400}?cancelledNoNote/);
    expect(src, "`cancelledNoNote` 文案丢了，cancelled 会掉进 composer 分支").toMatch(
      /cancelledNoNote/,
    );
  });
});

/**
 * ⭐ **文案语义闸门：这个动作对用户是「取消」不是「删除」**（煊 2026-12-07）。
 *
 * 后端 `delete_item` 只把 status 翻成 `cancelled`，一个字节都不掉 ——
 * 文案写「删除」，人会以为找不回来了。而「删除」这个词该只留给真拿掉数据的动作，
 * 否则以后真做硬删除时，两种语义在界面上长得一样。
 *
 * ⚠️ 也不能只写「取消」两个字：它就贴在笔记输入框的提交按钮旁边，
 * 单写「取消」会被读成「放弃这次编辑」。
 */
describe("文案：取消 ≠ 删除", () => {
  it("i18n 里旧的两个 delete 键不许回来", () => {
    for (const [name, rel] of [
      ["zh", "../i18n/messages/zh.ts"],
      ["en", "../i18n/messages/en.ts"],
    ] as const) {
      const src = read(rel);
      // 键名也是话：留着 deleteItem，下一个人做界面时就会照它写「删除」
      expect(src, `${name}: deleteItem / deleteHint 已改名为 cancel*，不许两头都留`).not.toMatch(
        /\bdelete(Item|Hint)\s*:/,
      );
    }
  });

  it("中文文案不许出现「删除」，且必须说清是对哪条", () => {
    const m = read("../i18n/messages/zh.ts").match(/\bcancelItem:\s*"([^"]*)"/);
    expect(m, "zh 里找不到 cancelItem 文案").not.toBeNull();
    const copy = m![1];
    expect(copy, `zh 文案里还有「删除」：${copy}`).not.toContain("删除");
    // 光写「取消」会被读成「放弃这次编辑」—— 必须带上是「这条」
    expect(copy, `zh 文案没说清是对条目：${copy}`).toContain("取消");
    expect(copy, `zh 文案丢了「这条」：${copy}`).toContain("这条");
  });

  it("英文文案不许写 Delete，且不许是裸的 Cancel", () => {
    const m = read("../i18n/messages/en.ts").match(/\bcancelItem:\s*"([^"]*)"/);
    expect(m, "en 里找不到 cancelItem 文案").not.toBeNull();
    const copy = m![1];
    expect(/delete/i.test(copy), `en 文案里还有 Delete：${copy}`).toBe(false);
    expect(/^\s*cancel\s*$/i.test(copy), `en 文案是裸的 Cancel（会被读成放弃编辑）：${copy}`).toBe(false);
  });

  it(`${DRAWER}：取消入口用的是 cancel* 文案`, () => {
    const tpl = stripComments(read(DRAWER)).split("<style>")[0] ?? "";
    const item = (tpl.match(/t\(\)\.todo\.drawer\.cancelItem/g) ?? []).length;
    const hint = (tpl.match(/t\(\)\.todo\.drawer\.cancelHint/g) ?? []).length;
    // 2026-12-07 起只剩按钮行一处：按钮字 1 + 按钮 title 1。
    expect(item, `cancelItem 应该 1 处（按钮行），实际 ${item}`).toBe(1);
    expect(hint, `cancelHint 应该 1 处（按钮行 title，不再显式摆成一行说明），实际 ${hint}`).toBe(1);
  });

  // ⚠️ 图标单独一个 it：跟文案拆开，红了才知道是「图标错了」还是「标签错了」。
  //
  // ⚠️ 2026-12-16（v7）：原来这里是**整份模板** `not.toMatch(/<Trash2\s*\/>/)`。
  //    条目也能进废纸篓之后，抽屉头对 done 条目多了一颗 `<Trash2 />`（「移入废纸篓」，
  //    可恢复）—— 那条尺子把**另一个动作**也管了，过宽。
  //    所以收窄到它真正要锁的东西：**取消入口所在的 `noteTools` 里不许有垃圾桶**。
  //    （整份模板那颗 Trash2 由下面最后一个 it 钉住：只能属于「移入废纸篓」。）
  it(`${DRAWER}：取消入口不许再挂垃圾桶（Trash2 = 硬删语义）`, () => {
    const tpl = stripComments(read(DRAWER)).split("<style>")[0] ?? "";
    const start = tpl.indexOf("{#snippet noteTools");
    const end = tpl.indexOf("{/snippet}", start);
    expect(start, "`noteTools` snippet 不见了").toBeGreaterThan(-1);
    expect(
      tpl.slice(start, end),
      "文案说「取消」、图标写「删」，两句话自己打架",
    ).not.toMatch(/<Trash2\s*\/>/);
  });

  it(`${DRAWER}：取消入口用的是 <Ban />`, () => {
    const tpl = stripComments(read(DRAWER)).split("<style>")[0] ?? "";
    const ban = (tpl.match(/<Ban\s*\/>/g) ?? []).length;
    expect(ban, `取消入口只剩一处，该用 <Ban />，实际 ${ban} 处`).toBe(1);
  });

  /**
   * ⭐ v7：抽屉头那颗 `<Trash2 />` 只能是「移入废纸篓」（done 条目，`trashOne`）。
   *
   * 锁两件事：① 全模板只有 1 颗粒子（长成第二颗就说明有第二个动作也在用垃圾桶）；
   * ② 它跟着的 onclick 是 `trashOne()` —— 不能是 `deleteOne()`（那才是「取消」）。
   */
  it(`${DRAWER}：<Trash2 /> 只属于「移入废纸篓」（done），不属于取消`, () => {
    const tpl = stripComments(read(DRAWER)).split("<style>")[0] ?? "";
    const n = (tpl.match(/<Trash2\s*\/>/g) ?? []).length;
    expect(n, `<Trash2 /> 应该只有 1 颗（移入废纸篓），实际 ${n}`).toBe(1);
    const i = tpl.indexOf("<Trash2 />");
    const around = tpl.slice(Math.max(0, i - 400), i);
    expect(around, "<Trash2 /> 必须挂在 trashOne() 上").toMatch(/void trashOne\(\)/);
    expect(around, "<Trash2 /> 不许挂在 deleteOne() 上").not.toMatch(/deleteOne\(\)/);
    // 而且只给 done 条目（pending / doing 有自己的「取消」）
    expect(tpl.slice(Math.max(0, i - 600), i), "<Trash2 /> 必须包在 done 的条件里").toMatch(
      /\{#if item\.status === "done"\}[\s\S]*$/,
    );
  });
});
