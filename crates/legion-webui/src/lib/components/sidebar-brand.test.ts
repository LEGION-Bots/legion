/**
 * ⭐ **侧栏头部是产品标识位，别再改回去**（issue #1158，2026-11-27）
 *
 * ══════════════════════════════════════════════════════════════
 * 先读这段：这个文件测的是什么，以及它**测不到什么**
 * ══════════════════════════════════════════════════════════════
 *
 * #1158 把 `App.svelte` 侧栏头部那一格从「工作区头像占位」改成产品标识位：
 *
 * | | 改前 | 改后 |
 * |---|---|---|
 * | 图形 | lucide `GalleryVerticalEnd`（占位） | `LEGION_MARK`（蜂巢 · 蜂后） |
 * | 主标题 | `legion`（小写硬编码） | `LEGION`（大写 + 字距） |
 * | 副标题 | `Local` | `Local`（**保留**，煊 2026-11-29 拍板）|
 * | 版本号 | 无 | `ipc.call("getVersion")`，mock 态不渲染 |
 *
 * 这格是**翻转过的**：2026-11-21 曾按「这是工作区头像位」把品牌标记撤回
 * （commit 953c52b）。所以将来一定会有人看到 `LEGION` 以为是笔误、顺手改回
 * 小写 —— 本文件就是拦这一手的。
 *
 * ## 它测不到什么（别拿它当验收）
 *
 * · **测不到「看起来对不对」** —— 字距、对比度、32px chip 里偏不偏空，
 *   只有真机眼睛能定。
 * · **测不到版本号真的到了** —— 这里只断言「代码走了 getVersion 那条路」；
 *   真值（Rust `env!("CARGO_PKG_VERSION")`）要靠 Tauri 起来看。
 * · **测不到 mock 态真的不显示** —— 这里断言 `__IPC_MODE__ === "mock"` 的早退
 *   在；运行时行为靠浏览器里看（`npm run dev` 不应该出现 `0.0.0-mock`）。
 *
 * ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）——
 *    同样的取舍和写法见 `avatar-mount-deps.test.ts` / `pin-residue.test.ts`。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const read = (rel: string) =>
  readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/**
 * 剥掉注释，只留真代码。
 *
 * ⚠️ **必须剥**：这次改动的注释里会复述被删的名字（`GalleryVerticalEnd`、
 *    `工作区头像位`），不剥的话「不含 X」的断言会命中注释 ⇒ 自己骗自己。
 *    这个坑在 `chat-dock-toggle.test.ts` / `pin-residue.test.ts` 都踩过。
 */
function stripComments(s: string): string {
  return s
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const APP = stripComments(read("../../App.svelte"));

describe("#1158 · 侧栏头部 = 产品标识位", () => {
  it("主标题是 `LEGION`（大写），不再是 `legion`", () => {
    expect(APP).toContain("LEGION</span>");
    // ⚠️ 只查原字面量，别写成 not.toContain("legion") ——
    //    `LEGION` 里也含小写拼写，会恒红。
    expect(APP).not.toContain(">legion<");
  });

  it("大写字距跟着补上（`tracking-wide`）", () => {
    expect(APP).toContain("tracking-wide");
  });

  it("图形用 `LEGION_MARK`，不再用 lucide 占位 `GalleryVerticalEnd`", () => {
    expect(APP).toContain("{@html LEGION_MARK}");
    expect(APP).not.toContain("GalleryVerticalEnd");
  });

  it("`{@html}` 只喂静态常量，不拼任何动态内容（XSS 闸门）", () => {
    expect(APP).toContain("{@html LEGION_MARK}");
    // 除了 LEGION_MARK，不该出现第二种 {@html …} 形态
    const htmlDirectives = APP.match(/\{@html[^}]*\}/g) ?? [];
    expect(htmlDirectives).toEqual(["{@html LEGION_MARK}"]);
  });

  it("副标题 `Local` 保留（煊 2026-11-29 拍板：local 留着不改）", () => {
    expect(APP).toContain(">Local</span>");
  });

  it("版本号走唯一那条真路：`ipc.call(\"getVersion\")`", () => {
    expect(APP).toContain('ipc.call("getVersion"');
    // 老路 vite 注入从 #285 起恒 undefined，不许回来
    expect(APP).not.toContain("__APP_VERSION__");
  });

  it("mock 态不渲染假版本号（`0.0.0-mock` 不许摆进产品名）", () => {
    expect(APP).toContain('__IPC_MODE__ === "mock"');
    expect(APP).not.toContain("0.0.0-mock");
  });

  it("版本号是条件渲染，拿不到就不显示", () => {
    expect(APP).toContain("{#if appVersion}");
  });

  /**
   * ⚠️ 这条是**事后补的**（2026-11-29，我第一版漏了）。
   *
   * issue #1158 的原文例子写的是 `LEGION v0.5.5` —— 带 `v` 前缀。
   * 我第一版只写 `{appVersion}`，渲染出来是 `LEGION 0.5.6`；
   * 上面 8 条断言全绿，因为**没有一条锁格式**（只锁了「走 getVersion」）。
   * 教训：判据不能只锁「走了哪条路」，还要锁「露出来的形状」。
   */
  it("版本号带 `v` 前缀（`LEGION v0.5.6`，不是 `LEGION 0.5.6`）", () => {
    expect(APP).toContain("v{appVersion}");
  });
});
