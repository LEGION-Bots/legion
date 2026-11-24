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
  copies: Array<string | null>;
  focusCount: () => number;
} {
  const opened: string[] = [];
  const copies: Array<string | null> = [];
  let focus = 0;
  return {
    currentAgentId: () => currentAgentId,
    open: (p, editing) => {
      opened.push(p);
      copies.push(editing);
    },
    showApp: () => {
      focus += 1;
    },
    opened,
    copies,
    focusCount: () => focus,
  };
}

describe("applyDocShow", () => {
  it("自己这个 agent 展的 ⇒ 换内容 + 摆出来", () => {
    const d = deps("t1");
    const out = applyDocShow({ agentId: "t1", path: "/tmp/报告.html", editing: null }, d);
    expect(out).toBe("opened");
    expect(d.opened).toEqual(["/tmp/报告.html"]);
    expect(d.focusCount()).toBe(1);
  });

  it("别的 agent 展的 ⇒ 一点都不碰（不串台）", () => {
    const d = deps("t2");
    const out = applyDocShow({ agentId: "t1", path: "/tmp/报告.html", editing: null }, d);
    expect(out).toBe("ignored-other-agent");
    expect(d.opened).toEqual([]);
    expect(d.focusCount()).toBe(0);
  });

  it("空路径 ⇒ 不打开（别去读一个空文件然后把界面搞成错误态）", () => {
    for (const path of ["", "   "]) {
      const d = deps("t1");
      const out = applyDocShow({ agentId: "t1", path, editing: null }, d);
      expect(out).toBe("ignored-empty-path");
      expect(d.opened).toEqual([]);
    }
  });

  it("缺 agentId ⇒ 当「不是给我看的」（宁可不开，也不改错人的布局）", () => {
    const d = deps("t1");
    // 契约破了才会缺；运行时不崩，但要能说出来
    const out = applyDocShow({ agentId: "", path: "/tmp/x.html", editing: null }, d);
    expect(out).toBe("ignored-other-agent");
    expect(d.opened).toEqual([]);
  });

  it("路径两边的空白被修掉（agent 拼路径时常见的多余空格）", () => {
    const d = deps("t1");
    applyDocShow({ agentId: "t1", path: "  /tmp/x.html  ", editing: null }, d);
    expect(d.opened).toEqual(["/tmp/x.html"]);
  });

  /**
   * ⭐⭐ **副本路径原样交下去**（#943 的另一半）。
   *
   * 这一跳链子一共两处“能静默弄丢它”：Rust 的 `DocShowPayload` 不带、
   * 这里的 `applyDocShow` 不传。任何一处断了，右栏就只能拿原件当可写件 ⇒
   * 用户划一笔就改了自己的 PDF —— 而界面上看不出区别。
   */
  it("PDF 的副本路径原样交给右栏（不是原件）", () => {
    const d = deps("t1");
    applyDocShow(
      { agentId: "t1", path: "/tmp/原件.pdf", editing: "/tmp/legion-docs/副本.pdf" },
      d,
    );
    expect(d.opened).toEqual(["/tmp/原件.pdf"]);
    expect(d.copies).toEqual(["/tmp/legion-docs/副本.pdf"]);
  });

  it("没有副本时给 null，**不许**回填成 path", () => {
    const d = deps("t1");
    applyDocShow({ agentId: "t1", path: "/tmp/报告.html", editing: null }, d);
    expect(d.copies).toEqual([null]);
  });

  /**
   * ⚠️ 后端**漏了 `editing` 这个键**（契约漂了）⇒ 也当 `null`，不是 `undefined`。
   *
   * 为什么这条值得写：`undefined` 会一路穿到 `docApp.open(p, undefined)`，
   * 而 `open` 的默认值是 `null` —— 看上去一样；但只要哪天默认值被人改成
   * `= p`（“方便调用”），这里就会默默把原件当副本。当 null 钉死。
   */
  it("后端漏了这个键 ⇒ 也当 null（不许退化成 path）", () => {
    const d = deps("t1");
    // @ts-expect-error 故意造一个缺 editing 的事件（模拟契约没跟上）
    applyDocShow({ agentId: "t1", path: "/tmp/a.pdf" }, d);
    expect(d.copies).toEqual([null]);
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
      { agentId: "t1", path: "/tmp/x.html", editing: null },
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
