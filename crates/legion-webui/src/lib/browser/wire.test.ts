/**
 * `browser:open` 那一跳的判据（`wire.ts`，A 方案）。
 *
 * 失败模式全是静默的：后端 emit 了、前端没收 / 收了但开错会话 / 堆了一堆 tab ——
 * 都不报错。这里钉「哪种事件该动界面、哪种不该」，不碰渲染细节。
 */

import { describe, expect, it } from "vitest";
import { applyBrowserOpen, BROWSER_OPEN_EVT, type BrowserOpenDeps } from "./wire";
import { WORKBENCHES } from "$lib/workbench/fixtures";
import { BROWSER_CAST_APP_ID } from "$lib/workbench/model";

/** 造一份依赖：记录被调了什么，不碰真 store。 */
function deps(currentAgentId = "t1"): BrowserOpenDeps & { calls: string[] } {
  const calls: string[] = [];
  return {
    currentAgentId: () => currentAgentId,
    openCast: (appId) => {
      calls.push(appId);
    },
    calls,
  };
}

describe("applyBrowserOpen —— 按归属决定是否亮投屏", () => {
  it("当前会话开的 ⇒ 打开投屏 app", () => {
    const d = deps("t1");
    const outcome = applyBrowserOpen({ agentId: "t1" }, d);
    expect(outcome).toBe("opened");
    expect(d.calls).toEqual([BROWSER_CAST_APP_ID]);
  });

  it("别的会话开的 ⇒ 不碰界面（不抢焦点）", () => {
    const d = deps("t1");
    const outcome = applyBrowserOpen({ agentId: "t2" }, d);
    expect(outcome).toBe("ignored-other-agent");
    expect(d.calls).toEqual([]);
  });

  it("缺 agentId（契约破了）⇒ 不碰界面，也不当成当前会话", () => {
    const d = deps("t1");
    const outcome = applyBrowserOpen({ agentId: "" }, d);
    expect(outcome).toBe("ignored-no-owner");
    expect(d.calls).toEqual([]);
  });

  it("agentId 带空白会被 trim", () => {
    const d = deps("t1");
    expect(applyBrowserOpen({ agentId: "  t1  " }, d)).toBe("opened");
    expect(d.calls).toEqual([BROWSER_CAST_APP_ID]);
  });
});

describe("投屏 app id 的事实源", () => {
  it("在工作台目录里存在，且是内建 browser-cast", () => {
    const app = WORKBENCHES.find((w) => w.id === BROWSER_CAST_APP_ID);
    expect(app, `目录里没有 id=${BROWSER_CAST_APP_ID} 的 app`).toBeTruthy();
    expect(app?.mount).toEqual({ kind: "builtin", app: "browser-cast" });
  });
});

describe("跨语言契约的字面量", () => {
  /** 跟 `src-tauri/src/browser_notifier.rs::event_name_is_stable` 是一对。 */
  it("事件名是 browser:open", () => {
    expect(BROWSER_OPEN_EVT).toBe("browser:open");
  });
});
