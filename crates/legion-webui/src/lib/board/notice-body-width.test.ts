/**
 * #1818 白板公告正文行宽 —— 源码形状判据。
 *
 * 煊 2026-12-27 报：「公告这么多空间结果这一点宽度就给换行了」。
 * 根因：#1784 ③ 给四处 Markdown 正文都加了 `max-w-[65ch]`（14px 下 = 506px），
 * 白板块却有 1286px 正文区 ⇒ 公告只用掉 39% 的宽，4 行能排成 2 行。
 *
 * 钉住两件事：
 * 1. 公告正文的 `<MarkdownBody source={n.body}>` **不再**带 `max-w-*`（去掉上限，吃满块宽）
 * 2. 章程那块**这次没动**（仍是 65ch）—— 要改它请先跟煊 / 领队对齐再改这条
 */
// ⚠️ 同 records-paging.test.ts：本仓库没装 `@types/node`，运行时存在。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const src = readFileSync(fileURLToPath(new URL("./BoardPanel.svelte", import.meta.url)), "utf8");
/** 剥掉模板注释（`<!-- … -->`）—— 判据只看真渲染的标签，别被注释里的字样骗了 */
const noComments = src.replace(/<!--[\s\S]*?-->/g, "");

describe("#1818 白板公告正文行宽", () => {
  it("公告正文的 MarkdownBody 不带 max-w（65ch 会把 1286px 的块压到 506px）", () => {
    const m = noComments.match(/<MarkdownBody\s+source=\{n\.body\}[^>]*\/>/);
    expect(m, "找不到公告正文那一行（<MarkdownBody source={n.body} />）").toBeTruthy();
    expect(m![0]).not.toMatch(/max-w-/);
  });

  it("章程块仍留着 65ch（这次只动公告）", () => {
    const m = noComments.match(
      /<MarkdownBody\s+source=\{stripCharterMarker\(b\.charters\[0\]\.body\)\}[^>]*\/>/,
    );
    expect(m, "找不到章程正文那一行").toBeTruthy();
    expect(m![0]).toContain("max-w-[65ch]");
  });
});
