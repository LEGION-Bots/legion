/**
 * 伙伴详情「移除」按钮**必须钉在可滚动区之外** —— 2026-12-23 煊反馈「界面上找不到移除按钮」。
 *
 * ## 坏在哪（根因）
 *
 * 详情正文原来没有自己的滚动区：整列 `overflow: visible`，外面 Card 是
 * `overflow-hidden`。卡片一旦比内容矮（有「已移除」区、或窗口矮），
 * 底部的「移除」按钮**被裁出卡片**、又没有滚动条可达 ⇒ 界面上看不见。
 *
 * ## 这份测什么
 *
 * 渲染断言（SSR）够不到详情态（`selected` 默认空）⇒ 走接线断言：
 * - 详情正文有唯一滚动区（`min-h-0 flex-1 overflow-y-auto`）
 * - 「移除」按钮在滚动区**之后**的钉住底栏里（`shrink-0`），不在滚动区里面
 * - 按钮还绑着 `openDelete`（没在挪位置时被弄丢）
 *
 * ⚠️ 这里测不到「真渲染出来按钮在位」——那条靠快通道 / 真壳 CDP 量 rect（已在快通道验过）。
 */
// ⚠️ 本仓库**没装 `@types/node`**（同 partners-random-name.test.ts）。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/** 剥掉注释（注释里也出现 `partner-del-` / `overflow-y-auto` 这些词，不剥会假绿） */
function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const src = stripComments(
  readFileSync(fileURLToPath(new URL("./PartnersSection.svelte", import.meta.url)), "utf8"),
);

describe("伙伴详情 · 移除按钮可达", () => {
  it("详情正文是唯一滚动区（min-h-0 flex-1 overflow-y-auto）", () => {
    const bodyAt = src.indexOf('data-testid="partner-detail-body"');
    expect(bodyAt).toBeGreaterThan(-1);
    const openTag = src.slice(src.lastIndexOf("<div", bodyAt), bodyAt);
    expect(openTag).toContain("overflow-y-auto");
    expect(openTag).toContain("min-h-0");
    expect(openTag).toContain("flex-1");
  });

  it("「移除」按钮在滚动区之后，不在里面被裁", () => {
    const bodyAt = src.indexOf('data-testid="partner-detail-body"');
    const delAt = src.indexOf('data-testid="partner-del-{detail.id}"');
    expect(bodyAt).toBeGreaterThan(-1);
    expect(delAt).toBeGreaterThan(bodyAt);
    // 滚动区先关掉（`</div>`），底栏（`shrink-0`）才出现
    const between = src.slice(bodyAt, delAt);
    expect(between).toContain("</div>");
    expect(between).toContain("shrink-0");
  });

  it("底栏钉住（shrink-0），按钮仍绑 openDelete + destructive", () => {
    const delAt = src.indexOf('data-testid="partner-del-{detail.id}"');
    const footerOpen = src.lastIndexOf("<div", delAt);
    const footer = src.slice(footerOpen, src.indexOf("</Button>", delAt) + 9);
    expect(footer).toContain("shrink-0");
    expect(footer).not.toContain("mt-auto");
    expect(footer).toContain('data-testid="partner-del-{detail.id}"');
    expect(footer).toContain("openDelete({ id: detail.id, name })");
    expect(footer).toContain('variant="destructive"');
  });
});
