/**
 * ⭐ **记录查询弹窗：筛选行和列表分隔线之间必须留 `pb-2`**（#1807 换壳回归，#1814 修）
 *
 * ══════════════════════════════════════════════════════════════
 * 现象（煊 2026-12-27 贴图）
 * ══════════════════════════════════════════════════════════════
 *
 * 工具记录 tab：「全部 / 成功 / 失败 / 没结果 + 按工具名」那一行**底边直接压在**
 * 列表容器（`.overflow-y-auto`）的 `border-t` 上 —— 零间距。
 *
 * 实测（真 dev + Playwright，1280×900 light，改前）：
 *   tool 行底 248 / 分隔线 248 ⇒ gap = 0
 *   chat 提示行（「按时间倒序」）底 236 / 分隔线 236 ⇒ gap = 0
 * 改后两处都 gap = 8。
 *
 * 根因：#1807 换壳前 `.rd-filters` 是 `padding: var(--sp-3) var(--sp-4) var(--sp-2)`，
 * 底部有 8px；换成 Tailwind 那层 `<div class="px-4 pt-2">` 时把 `pb-2` 弄丢了。
 *
 * ══════════════════════════════════════════════════════════════
 * 这个文件能证明什么 / 不能证明什么
 * ══════════════════════════════════════════════════════════════
 *
 * vitest 是 node 环境（没 jsdom），算不出真实几何 ⇒ 这里只做**形状防回退**：
 * 上下两行都带 `pb-2`、搜索框那层的旧 `pb-2` 不回来（纵向节奏钉死 12 / 8 / 8）。
 * 真实 8px 间距是真 dev + Playwright 量出来的（见 PR #1815 正文）。
 */

// ⚠️ 同 records-paging.test.ts：本仓库没装 `@types/node`，运行时存在。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const read = (rel: string) =>
  readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/** 剥掉注释 —— 这个文件的注释里也写着 `pb-2`，不剥会自己骗自己。 */
function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const DIALOG = stripComments(read("./RecordsDialog.svelte"));

describe("RecordsDialog.svelte —— 筛选行与列表分隔线之间留空（#1814 回归防回退）", () => {
  it("⭐ 工具记录筛选行（ToggleGroup + 工具名）所在容器带 pb-2", () => {
    // 筛选行的容器 div 紧挨着 <ToggleGroup.Root>
    expect(DIALOG).toMatch(/<div class="[^"]*\bpb-2\b[^"]*">\s*<ToggleGroup\.Root\b/);
  });

  it("⭐ 聊天记录提示行（「按时间倒序」）所在容器也带 pb-2", () => {
    expect(DIALOG).toMatch(
      /<div class="[^"]*\bpb-2\b[^"]*">\s*<span class="text-muted-foreground text-xs">\{t\(\)\.records\.chatHint\}/,
    );
  });

  it("搜索框那层的 pb-2 不回来（纵向节奏 12 / 8 / 8：pt-3 → pt-2 → pb-2）", () => {
    expect(DIALOG).toMatch(/<div class="px-4 pt-3">\s*\{#if tab === "chat"\}/);
    expect(DIALOG).not.toMatch(/<div class="px-4 pt-3 pb-2">/);
  });

  it("列表滚动容器仍是 border-t（分隔线还在 —— 不是把线删了了事）", () => {
    expect(DIALOG).toMatch(/<div class="[^"]*\boverflow-y-auto\b[^"]*\bborder-t\b[^"]*">/);
  });
});
