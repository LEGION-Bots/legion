/**
 * ⭐ **DocApp 的状态页接线**（2026-12-29）—— 错误页 / 加载页 / 动作失败浮条。
 *
 * ## 为什么钉源码结构
 *
 * 判据（该画哪一屏）在 `doc-app-phase.ts`（纯函数，`doc-app-phase.test.ts` 咬住）；
 * 状态页长什么样在 `ResidentState`（`ResidentState.test.ts` 咬住）。
 * 这条夹在中间的「接线」没有地方单测能咬 —— 状态全在 `$effect` 里推，
 * SSR 渲染 `DocApp` 永远只看到空态（`$effect` 不在 SSR 跑）。
 *
 * 所以照 `cast-error-page.test.ts` 的手法，钉住几件**改坏了会静默**的事：
 *   - 用的是 `ResidentState`（不是又在 DocApp 里手搓第三套状态页）
 *   - 错误页把 **原话** 交给 `message`（不是又拼一遍「打开失败：」）
 *   - 「重试」是接上的（`retryDoc` → 重读这一份），并且有 `canRetry` 闸门
 *   - 旧的一行红字（`.msg.err`）不会回来
 *   - 工具栏动作失败（`actionError`）是浮条，不是把正文顶掉的那个分支
 *
 * 真浏览器里这三档都跑过（快通道 CDP + `__MOCK_CONFIG__.docFail` / `.latency`）。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 cast-error-page.test.ts）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

function stripComments(src: string): string {
  return src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/<!--[\s\S]*?-->/g, "").replace(/\/\/[^\n]*/g, "");
}

const raw = readFileSync(new URL("./DocApp.svelte", import.meta.url), "utf8");
const src = stripComments(raw);

describe("DocApp 状态页接线（2026-12-29）", () => {
  it("前提：源码真的读到了（否则下面全是假绿）", () => {
    expect(raw.length).toBeGreaterThan(5_000);
    expect(src).toContain("dock-doc-app");
  });

  it("⭐ 状态页用 ResidentState（不是又在 DocApp 里手搓一套）", () => {
    expect(src).toContain('import ResidentState from "./ResidentState.svelte"');
    expect(src).toContain("<ResidentState");
    // 加载页至少两处（!kind 与 busy/!ViewerComp 都汇进同一个 phase === "loading" 分支）
    expect(src).toContain('phase === "loading"');
    expect(src).toContain('<ResidentState phase="loading" name={stateName} />');
  });

  it("⭐ 分派走 docAppPhase（判据只有纯函数那一份，模板不另算一遍）", () => {
    expect(src).toContain('import { docAppPhase } from "./doc-app-phase"');
    expect(src).toContain("docAppPhase({");
    expect(src).toContain('{#if phase === "error" && error}');
    expect(src).toContain('{:else if phase === "empty"}');
    expect(src).toContain('{:else if phase === "drift"}');
    expect(src).toContain('{:else if phase === "viewer" && ViewerComp}');
  });

  it("⭐ 错误页：标题是「<name> 没能打开」+ 原话（不吞细节、不再拼前缀）", () => {
    expect(src).toContain("name={error.name}");
    expect(src).toContain("message={error.message}");
    expect(src).toContain("function fail(name: string, e: unknown)");
    expect(src).toContain("error = { name, message: errText(e) };");
    // 旧的「打开失败：<msg>」拼法不许回来（i18n 那条 key 也删了）
    expect(src).not.toContain("docApp.openFailed");
  });

  it("⭐ 「重试」接的是重读这一份，且有 canRetry 闸门（没得重读就不画按钮）", () => {
    expect(src).toContain("const canRetry = $derived(Boolean(loadedPath && doc));");
    expect(src).toContain("void load(loadedPath, doc.editing)");
    expect(src).toContain("onRetry={canRetry ? retryDoc : undefined}");
    // 两处错误页（打不开 / nodata）都带重试
    expect(src.split("onRetry={canRetry ? retryDoc : undefined}").length - 1).toBe(2);
    expect(src.split("retryHint={t().dock.docApp.retryHint}").length - 1).toBe(2);
  });

  it("⚠️ 旧的一行红字 / 一行灰字没了（那正是这次要换掉的东西）", () => {
    expect(src).not.toContain('class="msg err"');
    expect(src).not.toContain('class="msg hint"');
    expect(src).not.toContain("docApp.reading");
    // `.msg` 样式只剩契约漂移那句实话在用
    const css = src.slice(src.indexOf("<style"));
    expect(css).not.toContain(".msg.err");
  });

  it("⭐ 工具栏动作失败是浮条：不顶掉正文、可关、role=alert", () => {
    // 先于 stage 里的状态机分支（它是独立的一块，不在 {#if phase === …} 里面）
    expect(src.indexOf('data-testid="doc-app-action-error"')).toBeLessThan(
      src.indexOf('{#if phase === "error"'),
    );
    expect(src).toContain('class="action-error" role="alert"');
    expect(src).toContain('data-testid="doc-app-action-error-close"');
    expect(src).toContain("onclick={() => (actionError = null)}");
    expect(src).toContain("t().common.close");
  });
});
