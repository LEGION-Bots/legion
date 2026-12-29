/**
 * ⭐ **DocApp 的屏状态机**（`doc-app-phase.ts`，2026-12-29）。
 *
 * 为什么要它：`DocApp` 的状态几乎全在 `$effect` 里推出来，而 `$effect` 不在 SSR 跑
 * ⇒ vitest 渲染 `DocApp` 永远只看到空态，加载页 / 错误页 / 卡住那几档一档也咬不到。
 * 判据抽成纯函数之后，这张状态表才能被真断言（不是读源码猜）。
 */

import { describe, expect, it } from "vitest";
import { docAppPhase } from "./doc-app-phase";

/** 一份「已经正常打开、viewer 也到位」的基线 —— 每条用例只改它关心的那格。 */
const OK = {
  hasError: false,
  loadedPath: "C:\\docs\\a.md",
  kind: "markdown" as string | null,
  hasEntry: true,
  viewerReady: true,
  hasViewerComp: true,
  busy: false,
};

describe("docAppPhase —— 右栏文档 app 现在该画哪一屏", () => {
  it("基线（有文件、有档、组件在、数据到位）⇒ viewer", () => {
    expect(docAppPhase(OK)).toBe("viewer");
  });

  it("⭐ 打不开（hasError）最高优先 —— 哪怕别的格都像「加载中」", () => {
    expect(docAppPhase({ ...OK, hasError: true })).toBe("error");
    expect(docAppPhase({ ...OK, hasError: true, busy: true, kind: null })).toBe("error");
    expect(docAppPhase({ ...OK, hasError: true, loadedPath: null })).toBe("error");
  });

  it("没选文件（loadedPath = null）⇒ 空态（不是加载中）", () => {
    expect(docAppPhase({ ...OK, loadedPath: null, kind: null, hasViewerComp: false })).toBe(
      "empty",
    );
  });

  it("⭐ 还在问 docInfo（kind 还没回来）⇒ loading", () => {
    expect(docAppPhase({ ...OK, kind: null, hasEntry: false, busy: true })).toBe("loading");
  });

  it("⭐ 还在读文件（busy）⇒ loading —— 哪怕组件已经到了", () => {
    expect(docAppPhase({ ...OK, busy: true, viewerReady: false })).toBe("loading");
  });

  it("⭐ 组件还在按需 import（ViewerComp 还没到）⇒ loading", () => {
    expect(docAppPhase({ ...OK, hasViewerComp: false, viewerReady: false })).toBe("loading");
  });

  it("表里没有这一档（契约漂了）⇒ drift（不归错误页，是告示牌）", () => {
    expect(docAppPhase({ ...OK, hasEntry: false, hasViewerComp: false, viewerReady: false })).toBe(
      "drift",
    );
  });

  it("⭐⭐ 组件在、busy 已假、ready() 还是假 ⇒ nodata（错误页 + 重试）—— 不是 loading", () => {
    // 这一条就是这张表存在的理由：以前它跟 loading 同屏（「读取中…」），
    // 于是 store 被别处清掉之后界面永远停在「读取中…」。
    expect(docAppPhase({ ...OK, viewerReady: false, busy: false })).toBe("nodata");
  });

  it("viewer 只在「组件在 + 数据到位」两件都成立时才算（缺一件不算）", () => {
    expect(docAppPhase({ ...OK, hasViewerComp: false })).toBe("loading");
    expect(docAppPhase({ ...OK, viewerReady: false })).toBe("nodata");
  });
});
