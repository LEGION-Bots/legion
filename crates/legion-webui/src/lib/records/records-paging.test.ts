/**
 * ⭐ **聊天记录「加载更多」真的接上了翻页游标**（2026-12-19）
 *
 * ══════════════════════════════════════════════════════════════
 * 之前的 bug（煊在真机点的）
 * ══════════════════════════════════════════════════════════════
 *
 * 记录查询 → 聊天记录 → 底部「加载更多」点了零反应。
 *
 * 根因：`loadChat` **从来没给 `chatCursor` 赋过值**（一直是 `undefined`），
 * `loadMoreChat` 第一行 `if (chatCursor === undefined) return;` 永远直接返回。
 * 工具记录那条（`toolCursor = page.nextCursor`）是对的 ⇒ 只有聊天记录这半边漏了。
 *
 * ══════════════════════════════════════════════════════════════
 * 这个文件能证明什么 / 不能证明什么
 * ══════════════════════════════════════════════════════════════
 *
 * vitest 环境是 **node**（没有 jsdom / happy-dom，仓库刻意取舍）⇒ 点不了按钮。
 *
 * | 块 | 性质 | 能证明 |
 * |---|---|---|
 * | A：`nextChatCursor` / `hasMoreChatPage` | **真跑逻辑**（纯函数） | 游标方向对不对、翻页不重不漏 |
 * | B：`RecordsDialog.svelte` 源码契约 | **防回退**（形状断言） | 只拦「loadChat 又忘了赋值」这类形状，不证明点下去生效 |
 *
 * 运行时「点一下真长出一百条」是快通道 CDP 实测的（见 PR）。
 */

// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 同
//    `src/lib/components/chat-dock-toggle.test.ts` 的文件头。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import type { TurnBrief } from "$lib/ipc/contract";
import { CHAT_PAGE_SIZE, hasMoreChatPage, nextChatCursor } from "./paging";

const read = (rel: string) =>
  readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/* ══════════════════════════════════════════════════════════════
   A. 纯函数：游标取哪一条 + 这一页满没满
   ══════════════════════════════════════════════════════════════ */

/** 造一页「新的在前」的 TurnBrief（只关心 cursor）。 */
const rowsOf = (...cursors: number[]) =>
  cursors.map((cursor) => ({ cursor }) as Pick<TurnBrief, "cursor">);

describe("nextChatCursor —— 下一页的 beforeSeq 取本页**最后一条**", () => {
  it("⭐ 新的在前（cursor 倒序）⇒ 取最后一条（最老的那条），不是第一条", () => {
    const rows = rowsOf(300, 299, 298);
    expect(nextChatCursor(rows)).toBe(298);
    // 反面：拿第一条 = 老是拿最新那条当 beforeSeq ⇒ `seq < beforeSeq` 还是同一批
    expect(nextChatCursor(rows)).not.toBe(rows[0].cursor);
  });

  it("单条 → 就是它自己", () => {
    expect(nextChatCursor(rowsOf(42))).toBe(42);
  });

  it("空页 → undefined（没得翻了）", () => {
    expect(nextChatCursor([])).toBeUndefined();
  });

  it("cursor 不必连续 —— 取的是最后一条的值本身", () => {
    expect(nextChatCursor(rowsOf(200, 17, 5))).toBe(5);
  });
});

describe("hasMoreChatPage —— 满页才可能还有下一页", () => {
  it("99 条 → false（不满页 = 最后一页）", () => {
    expect(hasMoreChatPage(new Array(CHAT_PAGE_SIZE - 1))).toBe(false);
  });

  it("100 条（= CHAT_PAGE_SIZE）→ true", () => {
    expect(hasMoreChatPage(new Array(CHAT_PAGE_SIZE))).toBe(true);
  });

  it("空 → false", () => {
    expect(hasMoreChatPage([])).toBe(false);
  });
});

/**
 * 端到端翻页模拟 —— 跟后端 `list_turns` / mock `agentGetMessages` 同一套语义：
 * 新的在前（cursor 倒序）、`beforeSeq` 过滤 `cursor < beforeSeq`、取 `limit`。
 * 用 `nextChatCursor` 一步步翻，看能不能把 250 条全拿到。
 */
describe("⭐ 翻页模拟：250 条 / 每页 100 —— 三页不重不漏", () => {
  const all = Array.from({ length: 250 }, (_, i) => i + 1); // cursor 1..250
  const fetchPage = (beforeSeq: number | undefined, limit = CHAT_PAGE_SIZE) =>
    all
      .filter((c) => beforeSeq === undefined || c < beforeSeq)
      .sort((a, b) => b - a)
      .slice(0, limit)
      .map((cursor) => ({ cursor }) as Pick<TurnBrief, "cursor">);

  it("从第一页翻到底：拿到全部 250 条、无重复、且 `chatHasMore` 最终归 false", () => {
    const first = fetchPage(undefined);
    expect(first.length).toBe(100);
    expect(hasMoreChatPage(first)).toBe(true);

    const seen = first.map((r) => r.cursor);
    let cursor = nextChatCursor(first);
    let more = hasMoreChatPage(first);
    let pages = 1;
    while (more) {
      // 模拟「点一下加载更多」
      const next = fetchPage(cursor);
      pages += 1;
      seen.push(...next.map((r) => r.cursor));
      cursor = nextChatCursor(next);
      more = hasMoreChatPage(next);
      if (pages > 10) throw new Error("翻页停不住 —— 游标没推进");
    }

    expect(pages).toBe(3); // 100 + 100 + 50
    expect(seen.length).toBe(250);
    expect(new Set(seen).size).toBe(250); // 无重复
    expect(Math.min(...seen)).toBe(1);
    expect(Math.max(...seen)).toBe(250); // 无遗漏
  });

  it("反面：误用第一条 cursor 当 beforeSeq ⇒ 每页各自错位一条，页间出现重复", () => {
    const first = fetchPage(undefined); // 250..151
    const wrongNext = fetchPage(first[0].cursor); // beforeSeq=250 ⇒ 249..150
    expect(wrongNext.map((r) => r.cursor)).not.toEqual(first.map((r) => r.cursor));
    // 但 249..151 这一共 99 条重复了 —— 逐页错位、总量对不上
    const overlap = wrongNext.filter((r) => first.some((f) => f.cursor === r.cursor));
    expect(overlap.length).toBe(CHAT_PAGE_SIZE - 1);
  });
});

/* ══════════════════════════════════════════════════════════════
   B. 源码契约：RecordsDialog.svelte 的接线
   ══════════════════════════════════════════════════════════════ */

const DIALOG = read("./RecordsDialog.svelte");

/** 剥掉注释 —— 这个文件里注释大段复述了代码（⚠️ 不剥会自己骗自己）。 */
function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/[^\n]*/g, "");
}

/** 取 `async function <name>(` 到下一个顶层 `async function` 之间的源码。 */
function fnBody(src: string, name: string): string {
  const start = src.indexOf(`async function ${name}(`);
  expect(start, `找不到 async function ${name}`).toBeGreaterThan(-1);
  const next = src.indexOf("\n  async function ", start + 1);
  return src.slice(start, next === -1 ? undefined : next);
}

describe("RecordsDialog.svelte —— 聊天翻页接线（防回退）", () => {
  it("从 ./paging 导入翻页帮手（不自己内联再写一份）", () => {
    const m = DIALOG.match(/import\s*\{([^}]*)\}\s*from\s*"\.\/paging"/);
    expect(m, "找不到 from \"./paging\" 的 import").not.toBeNull();
    for (const name of ["CHAT_PAGE_SIZE", "hasMoreChatPage", "nextChatCursor"]) {
      expect(m![1]).toContain(name);
    }
  });

  it("⭐⭐ loadChat 拿到第一页后**给 chatCursor 赋值** —— 就是这次修的漏接", () => {
    const body = fnBody(stripComments(DIALOG), "loadChat");
    expect(body).toMatch(/chatItems\s*=\s*rows;/);
    expect(body).toMatch(/chatCursor\s*=\s*nextChatCursor\(rows\)/);
    expect(body).toMatch(/chatHasMore\s*=\s*hasMoreChatPage\(rows\)/);
    // 顺序：拿到 rows 之后才算游标
    expect(body.indexOf("chatCursor = nextChatCursor(rows)")).toBeGreaterThan(
      body.indexOf("chatItems = rows;"),
    );
  });

  it("⭐ loadMoreChat 把 chatCursor 传给 beforeSeq、append 后推进游标", () => {
    const body = fnBody(stripComments(DIALOG), "loadMoreChat");
    expect(body).toMatch(/beforeSeq:\s*chatCursor/);
    expect(body).toMatch(/chatItems\s*=\s*\[\.\.\.chatItems,\s*\.\.\.rows\]/);
    expect(body).toMatch(/chatCursor\s*=\s*nextChatCursor\(rows\)/);
    expect(body).toMatch(/chatHasMore\s*=\s*hasMoreChatPage\(rows\)/);
  });

  it("loadMoreChat 有连点防线：chatLoading 守门 + finally 复位", () => {
    const body = fnBody(stripComments(DIALOG), "loadMoreChat");
    expect(body).toMatch(/if\s*\(chatCursor\s*===\s*undefined\s*\|\|\s*chatLoading\)\s*return;/);
    expect(body).toMatch(/chatLoading\s*=\s*true/);
    expect(body).toMatch(/finally\s*\{[\s\S]*chatLoading\s*=\s*false/);
  });

  it("聊天两处 limit 都走 CHAT_PAGE_SIZE（不许再有手写 100）", () => {
    expect(DIALOG).not.toMatch(/limit:\s*100\b/);
    const loadChat = fnBody(stripComments(DIALOG), "loadChat");
    const loadMore = fnBody(stripComments(DIALOG), "loadMoreChat");
    expect(loadChat).toMatch(/limit:\s*CHAT_PAGE_SIZE/);
    expect(loadMore).toMatch(/limit:\s*CHAT_PAGE_SIZE/);
  });

  it("按钮还在，且只在 chatHasMore 时出现、点的是 loadMoreChat", () => {
    expect(DIALOG).toMatch(/\{#if chatHasMore\}\s*<button[^>]*onclick=\{loadMoreChat\}/);
  });
});
