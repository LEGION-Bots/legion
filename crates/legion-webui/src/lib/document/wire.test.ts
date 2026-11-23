/**
 * `doc:show` 那一跳的判据（`wire.ts`）。
 *
 * ## 为什么这几条值得单独测
 *
 * 这条链的失败模式**全是静默的**：后端 emit 了、前端没收 / 收了但没打开 /
 * 打开了但开错地方 —— 三种都**不报错**，用户看到的就是「agent 说已打开，
 * 屏幕上什么都没有」。
 *
 * 所以这里钉的是「**哪种事件该动界面、哪种不该**」，而不是渲染细节。
 */

import { describe, expect, it } from "vitest";
import { applyDocShow, DOC_APP_ID, DOC_SHOW_EVT, type DocShowDeps } from "./wire";
import { WORKBENCHES } from "$lib/workbench/fixtures";

/** 造一份依赖：记录被调了什么，不碰真 store。 */
function deps(currentAgentId = "t1"): DocShowDeps & {
  opened: string[];
  focusCount: () => number;
} {
  const opened: string[] = [];
  let focus = 0;
  return {
    currentAgentId: () => currentAgentId,
    open: (p) => opened.push(p),
    showApp: () => {
      focus += 1;
    },
    opened,
    focusCount: () => focus,
  };
}

describe("applyDocShow", () => {
  it("自己这个 agent 展的 ⇒ 换内容 + 摆出来", () => {
    const d = deps("t1");
    const out = applyDocShow({ agentId: "t1", path: "/tmp/报告.html" }, d);
    expect(out).toBe("opened");
    expect(d.opened).toEqual(["/tmp/报告.html"]);
    expect(d.focusCount()).toBe(1);
  });

  it("别的 agent 展的 ⇒ 一点都不碰（不串台）", () => {
    const d = deps("t2");
    const out = applyDocShow({ agentId: "t1", path: "/tmp/报告.html" }, d);
    expect(out).toBe("ignored-other-agent");
    expect(d.opened).toEqual([]);
    expect(d.focusCount()).toBe(0);
  });

  it("空路径 ⇒ 不打开（别去读一个空文件然后把界面搞成错误态）", () => {
    for (const path of ["", "   "]) {
      const d = deps("t1");
      const out = applyDocShow({ agentId: "t1", path }, d);
      expect(out).toBe("ignored-empty-path");
      expect(d.opened).toEqual([]);
    }
  });

  it("缺 agentId ⇒ 当「不是给我看的」（宁可不开，也不改错人的布局）", () => {
    const d = deps("t1");
    // 契约破了才会缺；运行时不崩，但要能说出来
    const out = applyDocShow({ agentId: "", path: "/tmp/x.html" }, d);
    expect(out).toBe("ignored-other-agent");
    expect(d.opened).toEqual([]);
  });

  it("路径两边的空白被修掉（agent 拼路径时常见的多余空格）", () => {
    const d = deps("t1");
    applyDocShow({ agentId: "t1", path: "  /tmp/x.html  " }, d);
    expect(d.opened).toEqual(["/tmp/x.html"]);
  });

  /**
   * ⭐ **先换内容，再摆出来** —— 顺序反了会闪一下上一份。
   *
   * 这条用调用序列钉住（不是用最终状态：两种顺序的最终状态**一样**，
   * 那正是「测不出来」的典型）。
   */
  it("顺序是先 open 再 showApp", () => {
    const seq: string[] = [];
    applyDocShow(
      { agentId: "t1", path: "/tmp/x.html" },
      {
        currentAgentId: () => "t1",
        open: () => seq.push("open"),
        showApp: () => seq.push("showApp"),
      },
    );
    expect(seq).toEqual(["open", "showApp"]);
  });
});

describe("DOC_APP_ID", () => {
  /**
   * ⚠️ 拼错了不会报错，表现是「内容换了但 tab 没打开」——
   * `openTab` 拿不到目录里那条就按「没这个 app」处理。
   */
  it("跟工作台目录里那条 id 逐字一致", () => {
    const app = WORKBENCHES.find((w) => w.id === DOC_APP_ID);
    expect(app, `目录里没有 id=${DOC_APP_ID} 的 app`).toBeTruthy();
    // 而且必须是**内建**那一条 —— 将来加了一个同名的 MCP app 就该吵起来
    expect(app?.mount).toEqual({ kind: "builtin", app: "doc-viewer" });
  });
});

describe("跨语言契约的字面量", () => {
  /**
   * ⚠️ 跟 `src-tauri/src/doc_presenter.rs::event_name_is_stable` 是**一对**。
   * 两边各钉各的字面量 —— 哪天有人改了一边，至少有一边会红。
   */
  it("事件名是 doc:show", () => {
    expect(DOC_SHOW_EVT).toBe("doc:show");
  });
});
