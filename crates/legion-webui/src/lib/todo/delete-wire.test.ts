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

describe("删除入口接线", () => {
  it(`${DRAWER}：删除按钮真的调 store.deleteItem`, () => {
    const src = stripComments(read(DRAWER));
    expect(
      src,
      "删除按钮必须调 todoStore.deleteItem —— 不能只挂个样式又变成零调用点",
    ).toMatch(/await todoStore\.deleteItem\(cur\.id\)/);
  });

  it(`${DRAWER}：删除入口只在非 cancelled 条目上出现`, () => {
    const src = stripComments(read(DRAWER));
    // cancelled 再删一次没意义 —— 守卫必须还在
    expect(src).toMatch(/item\.status !== "cancelled"/);
  });
});
