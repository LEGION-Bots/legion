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
 * ⚠️ 这是**防御性**的，不是必需：`readFileSync` 读的是 svelte，不是这个测试文件。
 *    svelte 里目前没任何注释含 `pickMailKeepDays` / `catch` ⇒ 不剥也命中
 *    （李维斯 25931 核过）。别把「必须剥」当判据；成例见
 *    `chat-dock-toggle.test.ts`（那份才是**非剥不可**，注释里真写了 token）。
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
  /**
   * ⭐⭐ **开机自启动是第一张卡**（#1719）—— 煊 2026-12-21：「这是很常见的设置」。
   *
   * ⚠️ 不只验「在」，还要验**排在最顶**（在 `presence-threshold-row` 之前）——
   *    两张卡都在而顺序反了，这两条断言不会绿。
   */
  it("⭐ 开机自启动是第一张卡（排在在场感知阈值之前）", () => {
    const h = html();
    expect(h).toContain('data-testid="launch-at-login-row"');
    expect(h).toContain('data-testid="launch-at-login-cards"');
    const iAuto = h.indexOf('data-testid="launch-at-login-row"');
    const iPres = h.indexOf('data-testid="presence-threshold-row"');
    expect(iAuto, "少了开机自启动那张卡").toBeGreaterThanOrEqual(0);
    expect(iPres).toBeGreaterThan(iAuto);
  });

  /**
   * 两档（开 / 关）都要在，而且**初始回显是关**（煊 2026-12-21 定：默认关）。
   * ⚠️ SSR 初始 `autostart = false` ⇒ 选中的是 `off` 那档。
   */
  it("开机自启动两档都在，默认回显是「关」", () => {
    const h = html();
    const start = h.indexOf('data-testid="launch-at-login-cards"');
    // 切到「下一个 data-testid」之前为止 —— 不依赖具体标签嵌套
    const end = h.indexOf('data-testid="launch-at-login-err"', start) >= 0
      ? h.indexOf('data-testid="launch-at-login-err"', start)
      : h.length;
    const cards = h.slice(start, end);
    expect(start, "没找到 launch-at-login-cards").toBeGreaterThanOrEqual(0);
    expect(cards).toContain('value="on"');
    expect(cards).toContain('value="off"');
    // 选中的是 off（bits-ui 的 ToggleGroup Item 选中时带 data-state="on"）
    expect(cards).toMatch(/data-state="on"[^>]*value="off"|value="off"[^>]*data-state="on"/);
  });

  /**
   * ⭐ **源码针**：`setAutostart` 的 `catch` 与错误行都在（SSR 里 `autostartErr` 恒 null
   * ⇒ 渲染断言盖不到它）。同 `pickMailKeepDays` 那条 —— 防回退，不证明点击后真报错。
   */
  it("⭐ pickAutostart 的 catch 与那行错误渲染都在（SSR 触发不了，只能针源码）", () => {
    const src = stripComments(
      readFileSync(
        fileURLToPath(new URL("./GeneralSection.svelte", import.meta.url)),
        "utf8",
      ),
    );
    expect(src).toMatch(
      /async function pickAutostart[\s\S]{0,600}?catch\s*\([^)]*\)[\s\S]{0,200}?autostartErr\s*=/,
    );
    expect(src).toContain('data-testid="launch-at-login-err"');
  });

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
   *    谁重构时顺手把 `catch` 删了，全绿 —— 所以针在源码上。
   *    它防**回退**，不证明点击后真的报错（那一步要靠真 Tauri 验）。
   *
   * 余量：`async function pickMailKeepDays` 到底下 `catch` 占 182 字符
   * （李维斯 25931 实测）→ 窗口给 600（他说 400 只剩 5 行，加两行就假红）。
   * 尾段锚 `mailKeepErr =` 而不锁参数名（叫 `err` 也不假红）—— 这是取舍：
   * 锚的是**状态名**，把它改叫 `mailErr` 会假红（李维斯 25934 实测 match False）；
   * 那名字在模板 `:292` / `:295` 也出现，改名本来就要动两处 ⇒ 可接受。
   */
  it("⭐ pickMailKeepDays 的 catch 与那行错误渲染都在（SSR 触发不了，只能针源码）", () => {
    const src = stripComments(
      readFileSync(
        fileURLToPath(new URL("./GeneralSection.svelte", import.meta.url)),
        "utf8",
      ),
    );
    // `catch` 在 `{0,600}` 窗口里就这一处（svelte 里另一个是 def 之前的 `.catch(() => null)`）
    expect(src).toMatch(
      /async function pickMailKeepDays[\s\S]{0,600}?catch\s*\([^)]*\)[\s\S]{0,200}?mailKeepErr\s*=/,
    );
    expect(src).toContain('data-testid="mail-keep-days-err"');
  });
});
