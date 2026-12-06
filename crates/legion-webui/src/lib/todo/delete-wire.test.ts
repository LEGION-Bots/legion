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

  it(`${DRAWER}：取消入口只出现在它能起作用的状态`, () => {
    const src = stripComments(read(DRAWER));
    // cancelled 条目已经取消了，再取消一次没意义 —— 入口只给 done / pending / doing。
    // 2026-12-06 取消搬进按钮行（pending/doing 一份）+ 字段区留 done 一份，
    // 所以不写「非 cancelled」这一个守卫（太宽，删掉某一份它照样绿），
    // 改成锁两份守卫各自的形状。
    const calls = (src.match(/void deleteOne\(\)/g) ?? []).length;
    expect(calls, `取消入口应该正好 2 处（done 字段区 + pending/doing 按钮行），实际 ${calls}`).toBe(2);
    expect(src, "字段区的取消只在 done 下渲染（pending/doing 不能有两个取消按钮）").toMatch(
      /\{#if item\.status === "done"\}\s*<div class="d-field d-del">/,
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

  it(`${DRAWER}：两个入口都换成了 cancel* 文案`, () => {
    const tpl = stripComments(read(DRAWER)).split("<style>")[0] ?? "";
    const item = (tpl.match(/t\(\)\.todo\.drawer\.cancelItem/g) ?? []).length;
    const hint = (tpl.match(/t\(\)\.todo\.drawer\.cancelHint/g) ?? []).length;
    expect(item, `cancelItem 应该 2 处（字段区 1 + 按钮行 1），实际 ${item}`).toBe(2);
    // 字段区：title + 那行说明；按钮行：title。合计 3。
    expect(hint, `cancelHint 应该 3 处（字段区 title + 说明 + 按钮行 title），实际 ${hint}`).toBe(3);
  });

  // ⚠️ 图标单独一个 it：跟文案拆开，红了才知道是「图标错了」还是「标签错了」。
  it(`${DRAWER}：取消入口不许再挂垃圾桶（Trash2 = 硬删语义）`, () => {
    const tpl = stripComments(read(DRAWER)).split("<style>")[0] ?? "";
    expect(tpl, "文案说「取消」、图标写「删」，两句话自己打架").not.toMatch(/<Trash2\s*\/>/);
  });

  it(`${DRAWER}：两个入口都换成了 <Ban />`, () => {
    const tpl = stripComments(read(DRAWER)).split("<style>")[0] ?? "";
    const ban = (tpl.match(/<Ban\s*\/>/g) ?? []).length;
    expect(ban, `两个入口都该用 <Ban />，实际 ${ban} 处`).toBe(2);
  });
});
