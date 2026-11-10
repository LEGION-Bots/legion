import { describe, expect, it } from "vitest";
import type { AssistantTurn, Iter } from "$lib/ipc/contract";
import {
  buildMarkdownFile,
  downloadFileName,
  extractReportText,
  isAbnormalFinish,
  shouldShowContinue,
} from "./turn-footer";

/**
 * 消息 footer 的判据测试（#292 / #276）。
 *
 * 这些用例挡的是**会悄悄出错的**那几类：
 * - 历史消息没按钮（v1 的真实缺陷）
 * - 历史消息上冒出「继续」（会插错位置）
 * - 复制把 thinking / tool 混进正文
 * - 没有正文时复制一个空串（静默空复制）
 */

// ---------- 夹具 ----------

function iter(index: number, parts: Iter["parts"] = [], endReason?: Iter["endReason"]): Iter {
  return endReason ? { index, parts, endReason } : { index, parts };
}

function turn(over: Partial<AssistantTurn> = {}): AssistantTurn {
  return {
    kind: "assistant",
    id: "t1",
    iters: [iter(1, [{ kind: "text", text: "答完了", status: "done" }])],
    status: "done",
    ...over,
  };
}

const textPart = (text: string): Iter["parts"][number] => ({
  kind: "text",
  text,
  status: "done",
});

// ---------- isAbnormalFinish ----------

describe("isAbnormalFinish", () => {
  it("正常完成不算异常", () => {
    expect(isAbnormalFinish(turn())).toBe(false);
  });

  it("status=error 算异常", () => {
    expect(isAbnormalFinish(turn({ status: "error", error: "502" }))).toBe(true);
  });

  it("lastFinish=length（被截断）算异常 —— 这时 status 仍是 done", () => {
    const t = turn({ lastFinish: "length" });
    expect(t.status).toBe("done"); // ⚠️ 这就是只看 status 会漏的那种
    expect(isAbnormalFinish(t)).toBe(true);
  });

  it("lastFinish=content_filter 算异常", () => {
    expect(isAbnormalFinish(turn({ lastFinish: "content_filter" }))).toBe(true);
  });

  it("迭代 endReason=aborted（用户按了 STOP）算异常", () => {
    const t = turn({ iters: [iter(1, [textPart("半截")], "aborted")] });
    expect(isAbnormalFinish(t)).toBe(true);
  });

  it("迭代 endReason=max_iterations 算异常", () => {
    const t = turn({ iters: [iter(1, [textPart("还在想")], "max_iterations")] });
    expect(isAbnormalFinish(t)).toBe(true);
  });

  it("迭代 endReason=failed 算异常", () => {
    expect(isAbnormalFinish(turn({ iters: [iter(1, [], "failed")] }))).toBe(true);
  });

  it("多个迭代里只有后面那个异常，也要算", () => {
    const t = turn({
      iters: [iter(1, [textPart("第一步")]), iter(2, [textPart("第二步")], "aborted")],
    });
    expect(isAbnormalFinish(t)).toBe(true);
  });
});

// ---------- shouldShowContinue ----------

describe("shouldShowContinue（两条件门控）", () => {
  it("最新 + 异常 ⇒ 出", () => {
    expect(shouldShowContinue(turn({ status: "error", error: "x" }), true)).toBe(true);
  });

  it("⭐ 历史 + 异常 ⇒ 不出（在历史消息上点继续会插错位置）", () => {
    expect(shouldShowContinue(turn({ status: "error", error: "x" }), false)).toBe(false);
  });

  it("最新 + 正常完成 ⇒ 不出（它已经答完了）", () => {
    expect(shouldShowContinue(turn(), true)).toBe(false);
  });

  it("最新 + 还在流式 ⇒ 不出（它没停，没什么可继续）", () => {
    expect(shouldShowContinue(turn({ status: "streaming" }), true)).toBe(false);
  });

  it("用户消息永远不出（继续是对 assistant 轮次说的）", () => {
    const user = { kind: "user" as const, id: "u1", text: "你好" };
    expect(shouldShowContinue(user, true)).toBe(false);
  });

  it("被截断的最新消息 ⇒ 出", () => {
    expect(shouldShowContinue(turn({ lastFinish: "length" }), true)).toBe(true);
  });
});

// ---------- extractReportText ----------

describe("extractReportText（内容边界 = 所见即所得）", () => {
  it("取最后一个 iter 的正文（界面上显示的就是它）", () => {
    const t = turn({ iters: [iter(1, [textPart("正文一段")])] });
    expect(extractReportText(t)).toBe("正文一段");
  });

  it("⭐ 排除 thinking —— 那是过程不是结论", () => {
    const t = turn({
      iters: [
        iter(1, [
          { kind: "thinking", text: "我在想……", status: "done" },
          textPart("真正要说的话"),
        ]),
      ],
    });
    const got = extractReportText(t);
    expect(got).toBe("真正要说的话");
    expect(got).not.toContain("我在想");
  });

  it("⭐ 排除 tool 调用和结果", () => {
    const t = turn({
      iters: [
        iter(1, [
          {
            kind: "tool",
            callId: "c1",
            name: "read_file",
            args: '{"path":"a.rs"}',
            result: "文件内容……",
            status: "done",
          },
        ]),
      ],
    });
    // ⚠️ 最后一段有 tool ⇒ trace 判它是「还在干活」，没有汇报正文
    expect(extractReportText(t)).toBeNull();
  });

  it("⭐⭐ 不把过渡语带进正文（我第一版在这里错过）", () => {
    // iter1 是过渡语 + 工具（收在折叠条里），iter2 才是真正的汇报
    const t = turn({
      iters: [
        iter(1, [
          textPart("我先看一下 host.rs"),
          { kind: "tool", callId: "c1", name: "read_file", args: "{}", status: "done" },
        ]),
        iter(2, [textPart("结论是：submit 只收 &str")]),
      ],
    });
    const got = extractReportText(t);
    expect(got).toBe("结论是：submit 只收 &str");
    expect(got).not.toContain("我先看一下");
  });

  it("同一 iter 里多个 text part 会合并（trace 的 join 规则）", () => {
    const t = turn({ iters: [iter(1, [textPart("第一段"), textPart("第二段")])] });
    expect(extractReportText(t)).toBe("第一段第二段");
  });

  it("⭐ 纯工具轮 ⇒ null（不是空串）", () => {
    const t = turn({
      iters: [
        iter(1, [
          { kind: "tool", callId: "c1", name: "x", args: "{}", status: "done" },
        ]),
      ],
    });
    // null 让按钮 disabled；空串会让「复制成功但内容是空的」
    expect(extractReportText(t)).toBeNull();
  });

  it("只有空白正文 ⇒ null", () => {
    const t = turn({ iters: [iter(1, [textPart("   \n  ")])] });
    expect(extractReportText(t)).toBeNull();
  });

  it("流式中没有汇报正文（trace 的终态判据）", () => {
    const t = turn({
      status: "streaming",
      iters: [iter(1, [{ kind: "text", text: "说到一半", status: "streaming" }])],
    });
    expect(extractReportText(t)).toBeNull();
  });

  it("用户消息没有可复制的正文", () => {
    expect(extractReportText({ kind: "user", id: "u1", text: "你好" })).toBeNull();
  });
});

// ---------- 下载 ----------

describe("downloadFileName", () => {
  it("冒号被换掉（Windows 文件名非法）", () => {
    const name = downloadFileName("2026-11-10T12:34:56.789Z");
    expect(name).toBe("legion-turn-2026-11-10T12-34-56.md");
    expect(name).not.toContain(":");
  });

  it("没有时间就走当前时间，且仍然合法", () => {
    const name = downloadFileName();
    expect(name).toMatch(/^legion-turn-\d{4}-\d{2}-\d{2}T\d{2}-\d{2}-\d{2}\.md$/);
    expect(name).not.toContain(":");
  });
});

describe("buildMarkdownFile", () => {
  it("带 front-matter，正文在下面", () => {
    const got = buildMarkdownFile("正文", {
      agentId: "cet",
      at: "2026-11-10T12:34:56Z",
      finish: "length",
    });
    expect(got).toContain("agent: cet");
    expect(got).toContain("finish: length");
    expect(got).toContain("正文");
    // front-matter 必须是文件开头
    expect(got.startsWith("---\n")).toBe(true);
  });

  it("缺字段就不写那一行（不编值）", () => {
    const got = buildMarkdownFile("正文", {});
    expect(got).not.toContain("agent:");
    expect(got).not.toContain("finish:");
    expect(got).toContain("正文");
  });
});
