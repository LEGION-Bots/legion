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
 *
 * ## 2026-11-25：从「两个回调」改成「一个回调」
 *
 * 多开之前这里是 `open` + `showApp` 两跳（先换内容再摆出来），那条「顺序」测试
 * 也因此有意义。现在合成 `openDoc` 一跳 —— 顺序（先建 tab 再激活）搬进了
 * `workbench/store.svelte.ts` 的 `openDoc`，由 `store.test.ts` 钉。
 * 这里再留一条「顺序」测试就是**测一个已经不存在的接缝**。
 */

import { describe, expect, it } from "vitest";
import { applyDocShow, DOC_APP_ID, DOC_SHOW_EVT, type DocShowDeps } from "./wire";
import { WORKBENCHES } from "$lib/workbench/fixtures";

/** 造一份依赖：记录被调了什么，不碰真 store。 */
function deps(currentAgentId = "t1"): DocShowDeps & {
  calls: Array<{ path: string; editing: string | null }>;
} {
  const calls: Array<{ path: string; editing: string | null }> = [];
  return {
    currentAgentId: () => currentAgentId,
    openDoc: (path, editing) => {
      calls.push({ path, editing });
    },
    calls,
  };
}

describe("applyDocShow", () => {
  it("自己这个 agent 展的 ⇒ 交下去", () => {
    const d = deps("t1");
    const out = applyDocShow({ agentId: "t1", path: "/tmp/报告.html", editing: null }, d);
    expect(out).toBe("opened");
    expect(d.calls).toEqual([{ path: "/tmp/报告.html", editing: null }]);
  });

  it("别的 agent 展的 ⇒ 一点都不碰（不串台）", () => {
    const d = deps("t2");
    const out = applyDocShow({ agentId: "t1", path: "/tmp/报告.html", editing: null }, d);
    expect(out).toBe("ignored-other-agent");
    expect(d.calls).toEqual([]);
  });

  it("空路径 ⇒ 不打开（别去读一个空文件然后把界面搞成错误态）", () => {
    for (const path of ["", "   "]) {
      const d = deps("t1");
      const out = applyDocShow({ agentId: "t1", path, editing: null }, d);
      expect(out).toBe("ignored-empty-path");
      expect(d.calls).toEqual([]);
    }
  });

  it("缺 agentId ⇒ 当「不是给我看的」（宁可不开，也不改错人的布局）", () => {
    const d = deps("t1");
    // 契约破了才会缺；运行时不崩，但要能说出来
    const out = applyDocShow({ agentId: "", path: "/tmp/x.html", editing: null }, d);
    expect(out).toBe("ignored-other-agent");
    expect(d.calls).toEqual([]);
  });

  it("路径两边的空白被修掉（agent 拼路径时常见的多余空格）", () => {
    const d = deps("t1");
    applyDocShow({ agentId: "t1", path: "  /tmp/x.html  ", editing: null }, d);
    expect(d.calls.map((c) => c.path)).toEqual(["/tmp/x.html"]);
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
    expect(d.calls).toEqual([{ path: "/tmp/原件.pdf", editing: "/tmp/legion-docs/副本.pdf" }]);
  });

  it("没有副本时给 null，**不许**回填成 path", () => {
    const d = deps("t1");
    applyDocShow({ agentId: "t1", path: "/tmp/报告.html", editing: null }, d);
    expect(d.calls.map((c) => c.editing)).toEqual([null]);
  });

  /**
   * ⚠️ 后端**漏了 `editing` 这个键**（契约漂了）⇒ 也当 `null`，不是 `undefined`。
   *
   * 为什么这条值得写：`undefined` 会一路穿到 tab 的 `editing` 上，
   * 而它是 `string | null` —— 看上去「没有」；但只要哪天有人给它一个
   * 默认值 `= path`（“方便调用”），这里就会默默把原件当副本。当 null 钉死。
   */
  it("后端漏了这个键 ⇒ 也当 null（不许退化成 path）", () => {
    const d = deps("t1");
    // @ts-expect-error 故意造一个缺 editing 的事件（模拟契约没跟上）
    applyDocShow({ agentId: "t1", path: "/tmp/a.pdf" }, d);
    expect(d.calls.map((c) => c.editing)).toEqual([null]);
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
