/**
 * 公告也能点开看回复（煊 2026-12-29 todo t18f59fde5247d9648fd6：「让公告也跟帖子一样可以
 * 点击打开看回复，走相同规则」）—— 源码形状判据 + mock 行为判据。
 *
 * 钉的几件事：
 * 1. 公告行 = 一颗盖满整行的「打开」按钮（`board-notice-open`），跟帖行 / 待办行**同一套配方**，
 *    点它把这条公告塞进 `detail` → 跟帖同一个 `PostDetailDialog`
 * 2. 外层 `<article>` **不挂** `role="button"` / `tabindex`（里面是编辑 / 删除 Button ——
 *    套进 role=button 就是 nested-interactive）
 * 3. 内容层 `pointer-events-none` 透给按钮；「编辑 / 删除」自己 `pointer-events-auto` 收回来
 * 4. 公告正文里的链接 / 按钮 / 图片：`pointer-events` 要还回去（不然公告里的链接点不动）
 * 5. 详情 dialog 对公告：不露拍板入口（`isOpen` 走 `canDecide`）、头部那行写「公告」而不是「待拍板」
 */
// ⚠️ 同 records-paging.test.ts：本仓库没装 `@types/node`，运行时存在。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"
import { fileURLToPath } from "node:url";
import { beforeEach, describe, expect, it } from "vitest";
import { boardMockHandlers, resetBoardMock } from "./mock";

const rawPanel = readFileSync(fileURLToPath(new URL("./BoardPanel.svelte", import.meta.url)), "utf8");
/** 剥掉模板注释（`<!-- … -->`）—— 判据只看真渲染的标签，别被注释里的字样骗了 */
const panel = rawPanel.replace(/<!--[\s\S]*?-->/g, "");
const detail = readFileSync(
  fileURLToPath(new URL("./PostDetailDialog.svelte", import.meta.url)),
  "utf8",
);

/** 公告那一段 `{#each b.notices as n (n.id)}` … `{/each}` */
function noticeBlock(): string {
  const start = panel.indexOf("{#each b.notices as n (n.id)}");
  expect(start, "找不到公告的 each 块").toBeGreaterThan(-1);
  const end = panel.indexOf("{/each}", start);
  expect(end, "公告 each 块没闭合").toBeGreaterThan(start);
  return panel.slice(start, end);
}

describe("公告行整行可点 —— 打开 PostDetailDialog 看回复", () => {
  it("公告行有一颗盖满整行的打开按钮，点了把这条公告塞进 detail", () => {
    const block = noticeBlock();
    expect(block).toContain('data-testid="board-notice-open"');
    expect(block).toMatch(/aria-label=\{n\.title\}/);
    expect(block).toMatch(/onclick=\{\(\) => \(detail = n\)\}/);
    // 盖满整行：absolute inset-0 的 ghost Button（同帖行 board-post-open）
    const btn = block.slice(block.indexOf('data-testid="board-notice-open"') - 400);
    expect(btn).toMatch(/absolute inset-0/);
  });

  it("外层 article 不挂 role=button / tabindex（里面有编辑 / 删除 Button ⇒ nested-interactive）", () => {
    const m = panel.match(/<article\b[^>]*data-testid="board-notice"[^>]*>/);
    expect(m, "找不到公告的 <article data-testid=\"board-notice\">").toBeTruthy();
    expect(m![0]).not.toMatch(/role="button"/);
    expect(m![0]).not.toMatch(/tabindex/);
  });

  it("内容层 pointer-events-none 透给按钮；编辑 / 删除那颗 span 自己 pointer-events-auto 收回来", () => {
    const block = noticeBlock();
    expect(block).toMatch(/<div class="pointer-events-none relative">/);
    expect(block).toMatch(
      /<span class="pointer-events-auto[^"]*opacity-0[^"]*group-hover:opacity-100[^"]*">/,
    );
  });

  it("点开的还是同一个 PostDetailDialog（post={detail}）", () => {
    expect(panel).toMatch(/<PostDetailDialog \{sectionId\} post=\{detail\} onClose=\{\(\) => \(detail = null\)\} \/>/);
  });

  it("公告正文里的链接 / 按钮 / 图片把 pointer-events 要回去（不然公告里的链接点不动）", () => {
    expect(rawPanel).toMatch(/\.notice-body :global\(a\),\s*\.notice-body :global\(button\),\s*\.notice-body :global\(img\)\s*\{\s*pointer-events: auto;/);
    expect(noticeBlock()).toMatch(/<div class="notice-body">\s*<MarkdownBody source=\{n\.body\} \/>\s*<\/div>/);
  });
});

describe("详情 dialog 对公告走「不能拍板」那套规则", () => {
  it("拍板入口仍只认 canDecide（只 propose + open）", () => {
    expect(detail).toMatch(/const isOpen = \$derived\(canDecide\(cur\)\);/);
  });

  it("头部那行：propose 给拍板态，公告给「公告」—— 不把「待拍板」安在公告头上", () => {
    expect(detail).toMatch(/cur\.kind === "propose"\s*\?\s*stateLabel\(cur\.state\)\s*:\s*cur\.kind === "notice"\s*\?\s*f\.postKindNotice\s*:\s*f\.charterHeading/);
    expect(detail).toMatch(/\{authorText\(cur\)\} · \{fmtShortTime\(cur\.createdAt\)\} · \{stateOrKind\}/);
  });
});

describe("mock：公告的回复读得出来（快通道真点的地基）", () => {
  beforeEach(() => resetBoardMock());

  it("回一条公告 → boardReadPost 读回这条公告 + 它的回复", async () => {
    const n = (await boardMockHandlers.boardGetBoard({ sectionId: "sec_rd" })).notices[0]!;
    expect(n.kind).toBe("notice");
    const r = await boardMockHandlers.boardReply({
      sectionId: "sec_rd",
      postId: n.id,
      body: "公告下面回一条",
    });
    const th = await boardMockHandlers.boardReadPost({ sectionId: "sec_rd", postId: n.id });
    expect(th, "读不到公告的 thread").not.toBeNull();
    expect(th!.post.kind).toBe("notice");
    expect(th!.replies.map((x) => x.id)).toContain(r.id);
  });
});
