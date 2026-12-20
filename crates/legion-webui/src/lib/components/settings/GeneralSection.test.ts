/**
 * ⭐ **通用设置页 —— 渲染断言**（#155）。
 *
 * ## 为什么纯函数测了还要这一层
 *
 * `format.test.ts` 证明的是「数怎么变成字」。它证明不了
 * **界面上有没有那六档、自检行在不在**。`b0bbb7f` 那次就是这么漏的：
 * 数据层全绿，界面上一个 tab 都不显示。
 *
 * ⇒ 判据：**测了零件不等于测了接线。**
 *
 * ## ⚠️ 这里测不到的（别假装覆盖了）
 *
 * - **点档位之后真的写进去了**：SSR 没有 DOM 事件。这条靠快通道
 *   （CDP 真点击 → 读 `__USER_IDLE_THRESHOLD__`）和真 Tauri 验。
 * - **自检行的数值跟着 Rust 变**：SSR 只渲染初始 `unknown`。
 */

// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 同 `avatar-mount-deps.test.ts`：
//    运行时存在，只是 tsc 不认识 `node:` 模块。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import GeneralSection from "./GeneralSection.svelte";

/**
 * 剥掉注释（`<!-- -->` / 块 / 行）。
 *
 * ⚠️ 必须剥 —— 本文件上方那段注释里**原样写了**函数名和 `catch`，不剥会命中注释
 *    （同 `chat-dock-toggle.test.ts` / `avatar-mount-deps.test.ts`）。
 */
function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/[^\n]*/g, "");
}

/** 渲染一次，拿到 HTML 字符串（跟浏览器里那坨同源）。 */
function html(): string {
  return render(GeneralSection).body;
}

/**
 * 只取**自检行**那一段的 HTML。
 *
 * ⚠️ 为什么要切出来：第一版断言写的是整个 `body`，结果「离开」在说明书案里
 * 也出现（「就认为你**离开**了」）—— 那条断言是**假红**，不是真 bug。
 * 判据范围要跟意图一样宽：这里要验的是「自检行里说的是什么」。
 */
function selfCheckHtml(): string {
  const m = html().match(
    /<div[^>]*data-testid="presence-self-check"[^>]*>([\s\S]*?)<\/div>/,
  );
  return m?.[1] ?? "";
}

describe("通用节渲染", () => {
  it("有在场感知那一块（标题 + 说明）", () => {
    const h = html();
    // ⚠️ 断言**语义锚点**（data-testid / 档位值），不断言中文字面量：
    //    文案会随语言变，字面量断言会在切语言时假红。
    expect(h).toContain('data-testid="presence-threshold-row"');
    expect(h).toContain('data-testid="presence-threshold-cards"');
  });

  it("六档阈值都在，且带 `data-threshold-secs`（验收要靠它点）", () => {
    const h = html();
    for (const secs of [10, 30, 60, 300, 600, 1800]) {
      expect(h, `少了 ${secs} 秒这一档`).toContain(`data-threshold-secs="${secs}"`);
    }
  });

  it("⭐ 第一档是 10 秒 —— 没有它，验收要干等 10 分钟", () => {
    const h = html();
    expect(h).toContain('data-threshold-secs="10"');
  });

  it("⭐⭐ 自检行在 —— 「沉默即正常」的 UI 唯一能看出它还活着的地方", () => {
    // 没有这一行，功能坏了（badge 永远不亮）跟「你一直在」长得一模一样。
    expect(html()).toContain('data-testid="presence-self-check"');
  });

  it("初始状态是「还不知道」而不是「在场」或「离开」", () => {
    // ⚠️ 这条钉的是判据不是文案：拉过之前不能假装知道。
    //    ⚠️ 只取自检行那一段 —— 说明书案里也有「离开」两个字。
    const self = selfCheckHtml();
    expect(self).toContain("还不知道");
    expect(self).not.toContain("离开");
  });

  /**
   * #1678 C2 的**接线**断言（李维斯 25922 建议 1）。
   *
   * ⚠️ 没有它，把那一整块从 Svelte 里删掉 3955 条测试照样全绿 ——
   *    `format.test.ts` 只证明「数怎么变字」，证明不了界面上有没有那个卡片。
   */
  it("⭐ 消息附件清理那一块在，且四档都带 `data-keep-days`", () => {
    const h = html();
    expect(h).toContain('data-testid="mail-keep-days-row"');
    expect(h).toContain('data-testid="mail-keep-days-cards"');
    for (const d of ["7", "30", "90", "never"]) {
      expect(h, `少了 ${d} 这一档`).toContain(`data-keep-days="${d}"`);
    }
  });

  /**
   * ⭐ **源码针**：`pickMailKeepDays` 的 `catch` 不许被删（李维斯 25925 的已知边界）。
   *
   * ⚠️ 这是针，**不是**渲染断言：SSR 里 `mailKeepErr` 恒 `null` ⇒
   *    `mail-keep-days-err` 那一行渲染不出来，上面那条 SSR 断言盖不到它。
   *    谁重构时顺手把 `catch` 删了，3956 条照样全绿 —— 所以针在源码上。
   *    它防**回退**，不证明点击后真的报错（那一步要靠真 Tauri 验）。
   */
  it("⭐ pickMailKeepDays 的 catch 与那行错误渲染都在（SSR 触发不了，只能针源码）", () => {
    const src = stripComments(
      readFileSync(
        fileURLToPath(new URL("./GeneralSection.svelte", import.meta.url)),
        "utf8",
      ),
    );
    // ⚠️ 剥了注释再匹配 —— 不剥的话上面那段注释自己就命中了
    expect(src).toMatch(/async function pickMailKeepDays[\s\S]{0,400}?catch\s*\(\s*e\s*\)/);
    expect(src).toContain('data-testid="mail-keep-days-err"');
  });
});
