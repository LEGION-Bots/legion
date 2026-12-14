import { describe, expect, it } from "vitest";
import { planSpeak } from "./tts-plan";

/**
 * 「这条消息现在要不要念」的判据（#1509）——
 * 三态 × 文本形态 × 边界。每条 `it` 对应 `planSpeak` 里的一条分支。
 */

const SHORT = "修好了，**重点**在这里。";

/** > 300 字的长消息（含一行 **强调** + 多行普通流水账） */
const LONG_WITH_HIGHLIGHT = [
  "**结论：可以合。**",
  ...Array.from(
    { length: 12 },
    (_, i) => `第 ${i + 1} 段流水账：这一段是纯叙述，用来把整条消息撑过三百字，不含强调标记。`,
  ),
].join("\n\n");

/** > 300 字但没有一行 `**强调**` 的长消息 */
const LONG_NO_HIGHLIGHT = Array.from(
  { length: 12 },
  (_, i) => `第 ${i + 1} 段：这一段是纯叙述，没有任何强调标记，智能模式下整条都不该念出来。`,
).join("\n\n");

/** 超计费字符上限（汉字算 2 ⇒ 5001 个汉字 = 10002） */
const TOO_LONG = "汉".repeat(5001);

describe("planSpeak —— 三态 × 文本", () => {
  it("off：不管多短多长，一律不念（默认关闭）", () => {
    expect(planSpeak(SHORT, "off")).toEqual({ kind: "skip", reason: "off" });
    expect(planSpeak(LONG_WITH_HIGHLIGHT, "off")).toEqual({ kind: "skip", reason: "off" });
  });

  it("full：念全文（短消息 = 全文；长消息也是全文，不挑重点）", () => {
    const short = planSpeak(SHORT, "full");
    expect(short.kind).toBe("speak");
    if (short.kind === "speak") {
      expect(short.via).toBe("all");
      expect(short.text).toContain("修好了");
    }

    const long = planSpeak(LONG_WITH_HIGHLIGHT, "full");
    expect(long.kind).toBe("speak");
    if (long.kind === "speak") {
      expect(long.via).toBe("all");
      expect(long.text).toContain("第 1 段流水账");
    }
  });

  it("smart：整条 ≤300 字 ⇒ 念全文（跟 full 同一份文本）", () => {
    const p = planSpeak(SHORT, "smart");
    expect(p.kind).toBe("speak");
    if (p.kind === "speak") {
      expect(p.via).toBe("all");
      expect(p.text).toContain("重点");
    }
  });

  it("smart：＞300 字且含 **强调** ⇒ 只念重点（via=highlights），不是全文", () => {
    const p = planSpeak(LONG_WITH_HIGHLIGHT, "smart");
    expect(p.kind).toBe("speak");
    if (p.kind === "speak") {
      expect(p.via).toBe("highlights");
      expect(p.text).toContain("结论：可以合。");
      expect(p.text).not.toContain("流水账");
    }
  });

  it("smart：＞300 字且零重点 ⇒ 静音（no-highlight，不弹 toast）", () => {
    expect(planSpeak(LONG_NO_HIGHLIGHT, "smart")).toEqual({
      kind: "skip",
      reason: "no-highlight",
    });
  });

  it("空 / null / 抽不出可念的字 ⇒ empty", () => {
    expect(planSpeak(null, "full")).toEqual({ kind: "skip", reason: "empty" });
    expect(planSpeak(undefined, "smart")).toEqual({ kind: "skip", reason: "empty" });
    expect(planSpeak("   ", "full")).toEqual({ kind: "skip", reason: "empty" });
  });

  it("超计费字符上限 ⇒ too-long（不念；UI 由它弹 toast）", () => {
    expect(planSpeak(TOO_LONG, "full")).toEqual({ kind: "skip", reason: "too-long" });
    // smart 下超长同样挡住（阈值只决定「念哪份文本」，不决定挡不挡）
    expect(planSpeak(TOO_LONG, "smart").kind).toBe("skip");
  });

  it("代码块 / 选项不念（走的是抽取器那套判据）", () => {
    const p = planSpeak("先说结论。\n\n```ts\nconst x = 1;\n```\n\n[点我](legion://ask)", "full");
    expect(p.kind).toBe("speak");
    if (p.kind === "speak") {
      expect(p.text).toBe("先说结论。");
    }
  });
});
