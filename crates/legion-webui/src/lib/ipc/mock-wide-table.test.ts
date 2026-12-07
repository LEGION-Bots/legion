/**
 * ══════════════════════════════════════════════════════════════
 * 快通道那条「宽表」标本，必须真的是宽的
 * ══════════════════════════════════════════════════════════════
 *
 * ## 为什么要有这个文件
 *
 * 2026-12-07 修「表格滚不动」的时候发现的：`mock-adapter.ts` 里 `er#3`
 * 那条消息的注释写着「宽表（消息区装不下就该自己滚）」，但**它其实只有
 * 436px**，在 438px 的容器里装得下 —— 于是那个 bug 在这条标本上
 * **永远看不出来**。
 *
 * 这就是判据的盲区，而且是最难自己发现的那种：**标本比病例温和**。
 * 快通道看着一切正常，人不会怀疑「是不是我的样本不够极端」，
 * 只会怀疑「是不是已经好了」。
 *
 * ## ⚠️ 这个文件测不到什么（别把绿灯当布局已验证）
 *
 * vitest 环境是 `node`，**没有 jsdom / happy-dom** —— 量不到
 * `scrollWidth` / `getBoundingClientRect`。所以这里锁的是
 * **「标本的内容够不够宽」这个代理指标**（列数 + 单元格长度），
 * 不是像素。
 *
 * 真值是 CDP 在真浏览器里量的（2026-12-07）：
 *
 * ```
 * 容器 clientWidth 438px ｜ table 1241px ｜ 溢出 803px ｜ 能滚 ✅
 * ```
 *
 * ⇒ 代理指标窄了，真值一定不会宽；但代理指标够了，也**要再量一次像素**。
 */

import { describe, expect, it } from "vitest";
import { renderBubbleMarkdown } from "../markdown/render-bubble";
import { mockTurns } from "./mock-adapter";

/**
 * 取 `er` 那组 turn 里 **#1326 活样本**那条消息的正文。
 *
 * ⚠️ 按 id 取，不按下标取 —— 下标会随着别人往前面插会话而悄悄漂，
 * 漂完还是绿的（取到了另一条消息，它恰好也有表格），这种假绿最难查。
 */
function mdSamplesTurnText(): string {
  const turns = mockTurns["er"] ?? [];
  const turn = turns.find((t) => t.id === "er#3");
  if (!turn) throw new Error("mock 里找不到 er#3 —— 这条活样本被删了或改名了");
  const first = turn.messages[0];
  if (!first) throw new Error("er#3 没有消息");
  const content = first.content;
  if (typeof content !== "string") {
    throw new TypeError("er#3 的正文不再是字符串了，取标本的方式要跟着改");
  }
  return content;
}

/** 渲染后的 HTML 里，把每个表格的 (列数, 最长单元格文本长度) 抠出来 */
function tablesOf(html: string): { cols: number; longestCell: number }[] {
  const out: { cols: number; longestCell: number }[] = [];
  for (const m of html.matchAll(/<div class="md-table"><table>([\s\S]*?)<\/table><\/div>/g)) {
    const inner = m[1];
    const cols = (inner.match(/<th[\s>]/g) ?? []).length;
    const cells = [...inner.matchAll(/<t[dh][^>]*>([\s\S]*?)<\/t[dh]>/g)].map((c) =>
      // 去掉标签再算长度（`<code>` 之类不该算进「宽度」）
      c[1].replace(/<[^>]*>/g, "").trim(),
    );
    const longestCell = cells.reduce((n, s) => Math.max(n, s.length), 0);
    out.push({ cols, longestCell });
  }
  return out;
}

describe("快通道的宽表标本（2026-12-07）", () => {
  const html = renderBubbleMarkdown(mdSamplesTurnText());
  const tables = tablesOf(html);

  /**
   * 前提：真的抠到了两个表。
   *
   * 没有这条的话，下面 `find(...)` 找不到时返回 `undefined`，
   * 对 `undefined` 取属性会抛错 —— 报错信息会指向「宽度不够」，
   * 而真相是「一个表都没抠到」（渲染器改了结构 / 正则失手）。
   * 尺子坏了和东西坏了必须分得开。
   */
  it("前提：活样本里有宽表 + 窄表各一个", () => {
    expect(tables.length, "er#3 里应该有且只有两个表格").toBe(2);
  });

  /**
   * ⭐ 核心：宽表必须**列数够多**。
   *
   * 5 列短内容是 436px —— 那个数字是当着 438px 的容器量出来的，
   * 装得下，标本就白摆了。7 列是能撑过这个容器宽度的下界
   * （真值 1241px，见文件头）。
   */
  it("⭐ 宽表至少 7 列（5 列撑不出容器，标本会白摆）", () => {
    const wide = tables.find((t) => t.cols >= 5);
    expect(wide, "找不到宽表 —— 标本可能被改窄了").toBeDefined();
    expect(wide!.cols, "宽表列数不够，撑不出 438px 的容器").toBeGreaterThanOrEqual(7);
  });

  /**
   * ⭐ 光有列数还不够：**单元格内容也得长**。
   *
   * 7 个空列加起来照样窄。「列数」和「内容长度」两个指标都要咬住，
   * 少一个就能用另一种方式把标本悄悄改废。
   */
  it("⭐ 宽表里最长的单元格至少 20 字（否则列再多也没宽度）", () => {
    const wide = tables.reduce((a, b) => (b.cols > a.cols ? b : a));
    expect(wide.longestCell, "宽表单元格都太短了 —— 宽度会撑不出来").toBeGreaterThanOrEqual(20);
  });

  /**
   * 另一半：**窄表必须还是窄的**。
   *
   * 活样本的用途是「宽窄对比」—— 两条都宽了就分不出
   * `min-width: 100%` 那句是不是把窄表也摊开了。
   */
  it("窄表保持窄的（列数 ≤ 3）—— 否则宽窄对比失效", () => {
    const narrow = tables.reduce((a, b) => (b.cols < a.cols ? b : a));
    expect(narrow.cols).toBeLessThanOrEqual(3);
  });
});
