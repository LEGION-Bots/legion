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
 * ## ⚠️ 2026-11-27（#1116）：一条「把 bug 钉成契约」的测试在这里
 *
 * 这里原来有一条 `「别的 agent 展的 ⇒ 一点都不碰（不串台）」`，
 * 断言 `calls` 为空 —— 它绿了一整年，守的却是**产物凭空消失**。
 *
 * | 想守的 | 这条测试实际守的 |
 * |---|---|
 * | 别改用户正在看的布局 | **连文档一起扔掉** |
 *
 * 「不抢焦点」和「不丢东西」是两件事。以前的实现把它们合成了一件，
 * 测试也只测了「有没有动界面」这一半 —— 于是「丢了」这个副作用完全合法。
 *
 * ⇒ 现在那条改成 `「别的 agent 展的 ⇒ 入队，一个 tab 都不碰」`：
 * **两条断言都要**（`calls` 空 **且** `queued` 有一条）。
 * 只断言前者的话，实现退化成「丢弃」也照样绿 —— 那就是这条测试第二次犯同一个错。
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
import type { PendingDoc } from "./pending";
import { WORKBENCHES } from "$lib/workbench/fixtures";

/** 造一份依赖：记录被调了什么，不碰真 store。 */
function deps(
  currentAgentId = "t1",
  now = 1_000,
): DocShowDeps & {
  calls: Array<{ path: string; editing: string | null }>;
  queued: PendingDoc[];
} {
  const calls: Array<{ path: string; editing: string | null }> = [];
  const queued: PendingDoc[] = [];
  return {
    currentAgentId: () => currentAgentId,
    openDoc: (path, editing) => {
      calls.push({ path, editing });
    },
    enqueue: (doc) => {
      queued.push(doc);
    },
    now: () => now,
    calls,
    queued,
  };
}

describe("applyDocShow", () => {
  it("自己这个 agent 展的 ⇒ 交下去", () => {
    const d = deps("t1");
    const out = applyDocShow({ agentId: "t1", path: "/tmp/报告.html", editing: null }, d);
    expect(out).toBe("opened");
    expect(d.calls).toEqual([{ path: "/tmp/报告.html", editing: null }]);
    expect(d.queued).toEqual([]);
  });

  /**
   * ⭐⭐ **这条是 #1116 的正中间**（2026-11-27 改写）。
   *
   * 以前它断言的是「什么都不做」—— 于是「用户不在那个会话时，产物消失」
   * 在测试里是**合法行为**。现在两条断言都要：
   *
   * 1. `calls` 为空 = **没抢焦点**（原来那半，仍然要守）
   * 2. `queued` 有一条 = **东西没丢**（新加的那半）
   *
   * ⚠️ 只留第 1 条的话，实现退化成「丢弃」照样绿 —— 那这条测试就等于没写。
   */
  it("别的 agent 展的 ⇒ 入队，并且一个 tab 都不碰（不串台 / 也不丢）", () => {
    const d = deps("t2");
    const out = applyDocShow({ agentId: "t1", path: "/tmp/报告.html", editing: null }, d);
    expect(out).toBe("queued");
    expect(d.calls).toEqual([]);
    expect(d.queued).toEqual([
      { agentId: "t1", path: "/tmp/报告.html", editing: null, at: 1_000 },
    ]);
  });

  /**
   * ⚠️ 入队那条要**带上 `editing`**（PDF 的副本路径）。
   *
   * 丢在队列里的话，用户回来点开那份 PDF 时右栏拿原件当可写件 ⇒
   * 划一笔就改了自己的文件（#943 那条 P0，只是晚了几小时发作）。
   */
  it("入队时副本路径一起带着（别让用户回来点开时拿原件当可写件）", () => {
    const d = deps("t2");
    applyDocShow(
      { agentId: "t1", path: "/tmp/原件.pdf", editing: "/tmp/legion-docs/副本.pdf" },
      d,
    );
    expect(d.queued.map((q) => q.editing)).toEqual(["/tmp/legion-docs/副本.pdf"]);
  });

  it("空路径 ⇒ 不打开也不入队（别去读一个空文件然后把界面搞成错误态）", () => {
    for (const path of ["", "   "]) {
      const d = deps("t1");
      const out = applyDocShow({ agentId: "t1", path, editing: null }, d);
      expect(out).toBe("ignored-empty-path");
      expect(d.calls).toEqual([]);
      expect(d.queued).toEqual([]);
    }
  });

  /**
   * ⚠️ 缺 `agentId` = **契约破了**（后端漏带），当「不接」处理。
   *
   * 2026-11-27 拆出来的：以前它和「别的 agent 展的」共用一个字符串
   * `ignored-other-agent`，而那条现在是 `queued`（正常路径）。
   * 不拆的话，「契约破了」会在日志里长得跟「正常排队」一模一样。
   */
  it("缺 agentId ⇒ 不接也不入队（契约破了，不能拿它改用户的布局）", () => {
    const d = deps("t1");
    // 契约破了才会缺；运行时不崩，但要能说出来
    const out = applyDocShow({ agentId: "", path: "/tmp/x.html", editing: null }, d);
    expect(out).toBe("ignored-no-owner");
    expect(d.calls).toEqual([]);
    expect(d.queued).toEqual([]);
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

  /**
   * ⚠️ `at` 必须来自注入的时钟，不是 `Date.now()`。
   *
   * 否则队列的去重 / 排序测试就得跟真实时间赛跑（或者只能断言「差不多」，
   * 那等于没断言）。
   */
  it("入队时刻来自注入的时钟（可测）", () => {
    const d = deps("t2", 42_000);
    applyDocShow({ agentId: "t1", path: "/tmp/x.html", editing: null }, d);
    expect(d.queued.map((q) => q.at)).toEqual([42_000]);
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
