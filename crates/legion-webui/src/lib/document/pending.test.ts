/**
 * 「待看」队列的纯函数判据（`pending.ts`，issue #1116）。
 *
 * 这一层是 issue 判据 2「用户回来后能直接看到」的地基 ——
 * 队列算错了，界面上显示 3 份、点开只有 1 份，用户就再也不会信这个数字。
 */

import { describe, expect, it } from "vitest";
import { countOf, drop, enqueue, groupByAgent, type PendingDoc } from "./pending";

const doc = (agentId: string, path: string, at = 1_000): PendingDoc => ({
  agentId,
  path,
  editing: null,
  at,
});

describe("enqueue", () => {
  it("空队列 ⇒ 进去一条", () => {
    expect(enqueue([], doc("t1", "/tmp/a.html"))).toEqual([doc("t1", "/tmp/a.html")]);
  });

  it("追加在后面（入队顺序保留）", () => {
    const list = enqueue(enqueue([], doc("t1", "/tmp/a.html")), doc("t1", "/tmp/b.html"));
    expect(list.map((d) => d.path)).toEqual(["/tmp/a.html", "/tmp/b.html"]);
  });

  /**
   * ⭐ **同一份只留一条，后来的顶掉前面的**（换成新的 `at`）。
   *
   * agent 一趟话里经常「写完又改、又 show」同一个路径。每次留一条的话，
   * 用户回来看到 3 条一模一样的待看 —— 还得自己猜哪份是最新的。
   */
  it("同一份（agent + path 都相等）只留一条，而且是新的那条", () => {
    let list = enqueue([], doc("t1", "/tmp/a.html", 1_000));
    list = enqueue(list, doc("t1", "/tmp/a.html", 2_000));
    expect(list).toEqual([doc("t1", "/tmp/a.html", 2_000)]);
  });

  /**
   * ⚠️ 去重判据是 `agentId` + `path`，**不是只要 path**。
   *
   * t1 和 t2 各自展示 `/tmp/report.html` 是两件不同的事：
   * 谁展的决定用户切到哪个会话去看。
   */
  it("不同 agent 展同一个路径 ⇒ 两条（谁展的决定切到哪去看）", () => {
    const list = enqueue(enqueue([], doc("t1", "/tmp/r.html")), doc("t2", "/tmp/r.html"));
    expect(list.map((d) => d.agentId)).toEqual(["t1", "t2"]);
  });

  it("不改原数组（纯函数，调用方可能留着旧快照）", () => {
    const before: PendingDoc[] = [];
    enqueue(before, doc("t1", "/tmp/a.html"));
    expect(before).toEqual([]);
  });
});

describe("drop", () => {
  it("删掉指定的那一条", () => {
    const list = [doc("t1", "/tmp/a.html"), doc("t1", "/tmp/b.html")];
    expect(drop(list, "t1", "/tmp/a.html").map((d) => d.path)).toEqual(["/tmp/b.html"]);
  });

  /**
   * ⭐ **幂等**：找不到也不报错。
   *
   * 调用方是「`openDoc` 之后顺手出队」—— 队列里本来没有它是**正常**情况
   * （用户就在这个会话，直接从没排过队）。要求先查一下就是多一次状态判断。
   */
  it("找不到也不报错（幂等 —— 用户本来就在这个会话时它不在队列里）", () => {
    const list = [doc("t1", "/tmp/a.html")];
    expect(drop(list, "t1", "/tmp/never.html")).toEqual(list);
    expect(drop([], "t1", "/tmp/a.html")).toEqual([]);
  });

  it("只删同 agent 的那条（t1 的和 t2 的互不影响）", () => {
    const list = [doc("t1", "/tmp/r.html"), doc("t2", "/tmp/r.html")];
    expect(drop(list, "t1", "/tmp/r.html").map((d) => d.agentId)).toEqual(["t2"]);
  });
});

describe("countOf", () => {
  const list = [doc("t1", "/tmp/a.html"), doc("t1", "/tmp/b.html"), doc("t2", "/tmp/c.html")];

  it("不传 agentId ⇒ 全部（界面「有 N 份待看」用的是这个）", () => {
    expect(countOf(list)).toBe(3);
  });

  it("传 agentId ⇒ 只数那个（切会话时用）", () => {
    expect(countOf(list, "t1")).toBe(2);
    expect(countOf(list, "t2")).toBe(1);
  });

  it("没有那个 agent 的 ⇒ 0，不是 undefined", () => {
    expect(countOf(list, "t9")).toBe(0);
  });
});

describe("groupByAgent", () => {
  /**
   * ⭐ 组内 + 组间都按**新的在前**。
   *
   * 用户回来先想知道「谁刚给我东西了」—— 那是组间那层的排序。
   */
  it("组内按入队时刻倒序（新的在前）", () => {
    const list = [
      doc("t1", "/tmp/old.html", 1_000),
      doc("t1", "/tmp/new.html", 3_000),
      doc("t1", "/tmp/mid.html", 2_000),
    ];
    expect(groupByAgent(list)[0]!.docs.map((d) => d.path)).toEqual([
      "/tmp/new.html",
      "/tmp/mid.html",
      "/tmp/old.html",
    ]);
  });

  it("组间按「最新那条」倒序（谁刚给我东西了）", () => {
    const list = [
      doc("t1", "/tmp/a.html", 5_000),
      doc("t2", "/tmp/b.html", 9_000),
    ];
    expect(groupByAgent(list).map((g) => g.agentId)).toEqual(["t2", "t1"]);
  });

  it("空队列 ⇒ 空数组（界面上不该多出一块空壳）", () => {
    expect(groupByAgent([])).toEqual([]);
  });
});
