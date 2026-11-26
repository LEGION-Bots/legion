import { describe, it, expect } from "vitest";
import {
  RESULT_FOLD_THRESHOLD_BYTES,
  RESULT_HEAD_BYTES,
  RESULT_TAIL_BYTES,
  utf8Bytes,
  isWriteTruncated,
  truncatedFilePath,
  presentResult,
} from "./result-view";

/**
 * 判据来源：issue #387 A1–A7。
 *
 * ⚠️ 这一组测的是**判据本身**，不是渲染。所有断言都能被一次注入撞红
 * （见 PR 里的负向注入记录）。
 */

describe("utf8Bytes —— 字节数不是字符数", () => {
  it("ASCII：1 字节 1 个", () => {
    expect(utf8Bytes("abc")).toBe(3);
  });

  it("⭐ 中文 3 字节，但 length 只有 1 —— 用 length 比字节会多算一倍以上", () => {
    expect("中".length).toBe(1);
    expect(utf8Bytes("中")).toBe(3);
    expect(utf8Bytes("中文")).toBe(6);
  });

  it("⭐ emoji：length 是 2（代理对），字节是 4", () => {
    expect("😼".length).toBe(2);
    expect(utf8Bytes("😼")).toBe(4);
  });
});

describe("isWriteTruncated / truncatedFilePath —— 写入时被截的标记", () => {
  // 两个真形状**同时存在**：2026-11-26 之前落库的是「只有尾巴」，
  // 之后（ides-core #90 / rev 7bee569）产出的带上了头部。
  // 升 rev 不会重写历史 ⇒ 判据必须两种都认。
  const legacyTailOnly = [
    "[tool output too large — 42.4 KiB, 1 lines; full content saved to file]",
    "path: /var/folders/vb/xxx/T/ides-tool-output-BNbDLo/out_call_00_67qj.txt",
    "Only the last 200 lines are shown below.",
    "",
    "--- last 200 lines ---",
    "尾巴内容",
  ].join("\n");

  // 形状照 ides-core 的真实输出写（不是编的）：header 是 `Up to …`，
  // 中间那行省略标记是 `… (N lines omitted; full content is in the file above) …`。
  const headAndTail = [
    "[tool output too large — 486.1 KiB, 10780 lines; full content saved to file]",
    "path: /var/folders/vb/xxx/T/ides-tool-output-M0Vfyr/out_call_real.txt",
    "Up to 40 lines from the start and up to 200 from the end are shown below. " +
      "To inspect the rest, grep or read that file with an offset instead of reading it whole.",
    "--- first 40 lines ---",
    "url: https://www.rfc-editor.org/rfc/rfc9110.txt",
    "status: 200",
    "… (10540 lines omitted; full content is in the file above) …",
    "--- last 200 lines ---",
    "尾巴内容",
  ].join("\n");

  it("认得出真库里的形状（旧：只有尾巴）", () => {
    expect(isWriteTruncated(legacyTailOnly)).toBe(true);
  });

  it("认得出真库里的形状（新：头 + 尾）—— header 文案变了判据不能跟着死", () => {
    expect(isWriteTruncated(headAndTail)).toBe(true);
  });

  it("普通结果不误判", () => {
    expect(isWriteTruncated("ok")).toBe(false);
    expect(isWriteTruncated("")).toBe(false);
    // 只是正文里提到这个词，但不在开头 —— 不是标记
    expect(isWriteTruncated("日志：[tool output too large 出现过]")).toBe(false);
  });

  it("取回 path（两种形状都要）", () => {
    expect(truncatedFilePath(legacyTailOnly)).toBe(
      "/var/folders/vb/xxx/T/ides-tool-output-BNbDLo/out_call_00_67qj.txt",
    );
    expect(truncatedFilePath(headAndTail)).toBe(
      "/var/folders/vb/xxx/T/ides-tool-output-M0Vfyr/out_call_real.txt",
    );
  });

  it("没有 path 行就 undefined", () => {
    expect(truncatedFilePath("[tool output too large — 1 KiB]")).toBeUndefined();
  });
});

describe("presentResult —— 三态不许塌缩（A5 / §2.4）", () => {
  it("⭐ 轮次没收尾 + 没正文 ⇒ unfinished（**不是** lost，也不是「没落库」）", () => {
    // 实测：真库 233 条「无正文」里 232 条是这个
    expect(presentResult({ result: undefined, turnEnded: false })).toEqual({ kind: "unfinished" });
  });

  it("⭐ 轮次已收尾 + 没正文 ⇒ lost，并带上「有过，多大」", () => {
    expect(presentResult({ result: undefined, turnEnded: true, declaredBytes: 86 })).toEqual({
      kind: "lost",
      declaredBytes: 86,
    });
  });

  it("lost 时不知道多大也能说清是 lost", () => {
    expect(presentResult({ result: undefined, turnEnded: true })).toEqual({ kind: "lost" });
  });

  it("有正文就是有正文 —— 轮次收没收尾都一样", () => {
    const a = presentResult({ result: "ok", turnEnded: false });
    const b = presentResult({ result: "ok", turnEnded: true });
    expect(a.kind).toBe("whole");
    expect(b.kind).toBe("whole");
  });
});

describe("presentResult —— A1/A2/A3 折叠", () => {
  it("A1：小结果**原样全给**，一个字不截", () => {
    const v = presentResult({ result: "hello", turnEnded: true });
    expect(v).toMatchObject({ kind: "whole", text: "hello", bytes: 5, writeTruncated: false });
  });

  it("阈值边界：正好 4096 字节不折叠，4097 折叠", () => {
    const atLimit = "a".repeat(RESULT_FOLD_THRESHOLD_BYTES);
    expect(presentResult({ result: atLimit, turnEnded: true }).kind).toBe("whole");

    const overLimit = "a".repeat(RESULT_FOLD_THRESHOLD_BYTES + 1);
    expect(presentResult({ result: overLimit, turnEnded: true }).kind).toBe("folded");
  });

  it("A2：折叠后头是开头、尾是结尾（人要看的是「发生了什么」和「结论」）", () => {
    // 三段可区分：H… 开头、M… 中是数据、T… 是结论
    const s = "H".repeat(100) + "M".repeat(5000) + "T".repeat(100);
    const v = presentResult({ result: s, turnEnded: true });
    if (v.kind !== "folded") throw new Error("应该是 folded");
    // ⭐ 最直接的判据：头就是**原串的前缀**，尾就是**原串的后缀**
    expect(s.startsWith(v.head)).toBe(true);
    expect(s.endsWith(v.tail)).toBe(true);
    // 而且两头接起来不等于全文（否则等于没折叠）
    expect(v.head + v.tail).not.toBe(s);
    // 中间那段必须**真被掐掉**了
    expect(v.head).toContain("M");
    expect(v.tail).toContain("M");
    expect(v.tail.endsWith("TTT")).toBe(true);
  });

  it("⭐ A3 守恒：头字节 + 尾字节 + 掐掉的字节 === 原文总字节", () => {
    // 这条是「说清丢了多少」的真判据：三个数加回去必须一分不差，
    // 否则界面上那句「省略了 N 字节」就是假的。
    for (const s of [
      "a".repeat(9000),
      "中".repeat(3000),
      "😼".repeat(2500),
      "混".repeat(2000) + "abc".repeat(1000),
    ]) {
      const v = presentResult({ result: s, turnEnded: true });
      if (v.kind !== "folded") throw new Error("应该 folded");
      expect(v.keptBytes + v.omittedBytes).toBe(v.bytes);
      expect(v.bytes).toBe(utf8Bytes(s));
      expect(v.omittedBytes).toBeGreaterThan(0);
    }
  });

  it("⭐ UTF-8 边界：中文 / emoji 折叠后不产生半个字符（没有孤立代理）", () => {
    // ⚠️ 构造很讲究：光用 "中😼".repeat(2000) **撞不红**这个 bug。
    //    它的 code unit 序列是 3 的倍数，1024 刚好落在完整字符边界上
    //    ⇒ 改成按 code unit 硬切也不会切坏，测试变成空壳（我自己注入时发现过一次）。
    //
    //    所以要**两个方向各撞一次**（实测：只会一个方向的测试会漏掉另一半）：
    //    · 前缀 'a' ⇒ 1024 落在**头部** emoji 的两个 unit 中间
    //    · 后缀 'a' ⇒ 从**尾部**数 1024 也落在 emoji 中间
    const cases = ["a" + "😼".repeat(2000), "😼".repeat(2000) + "a"];
    for (const s of cases) {
      const v = presentResult({ result: s, turnEnded: true });
      if (v.kind !== "folded") throw new Error("应该 folded");
      for (const piece of [v.head, v.tail]) {
        // 孤立高代理 / 孤立低代理 —— 屏幕上会显示成 �
        expect(piece).not.toMatch(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])/);
        expect(piece).not.toMatch(/(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/);
      }
      // 头尾都还是原串的真前缀 / 真后缀（没被切出莫名字符）
      expect(s.startsWith(v.head)).toBe(true);
      expect(s.endsWith(v.tail)).toBe(true);
    }
  });

  it("保留量按字节算：head 不超过 1024 字节，但接近", () => {
    const s = "a".repeat(9000);
    const v = presentResult({ result: s, turnEnded: true });
    if (v.kind !== "folded") throw new Error("应该 folded");
    expect(utf8Bytes(v.head)).toBeLessThanOrEqual(RESULT_HEAD_BYTES);
    expect(utf8Bytes(v.tail)).toBeLessThanOrEqual(RESULT_TAIL_BYTES);
    // 不接近就说明切太少（不是「少给」而是「白丢」）
    expect(utf8Bytes(v.head)).toBeGreaterThan(RESULT_HEAD_BYTES - 4);
    expect(utf8Bytes(v.tail)).toBeGreaterThan(RESULT_TAIL_BYTES - 4);
  });
});

describe("presentResult —— A7 写入时就被截的（105 条）", () => {
  it("whole 也要把 writeTruncated 带出来 —— 剩下的是尾巴，不是全文", () => {
    const s = "[tool output too large — 1 KiB; full content saved to file]\npath: /tmp/x";
    const v = presentResult({ result: s, turnEnded: true });
    expect(v.kind).toBe("whole");
    if (v.kind !== "whole") throw new Error("应该是 whole");
    expect(v.writeTruncated).toBe(true);
    expect(v.filePath).toBe("/tmp/x");
  });

  it("folded 同样带（真库 105 条大多是这种：尾巴 8 KB > 4 KB 阈值）", () => {
    const s =
      "[tool output too large — 42.4 KiB, 1 lines; full content saved to file]\n" +
      "path: /var/folders/x/T/ides-tool-output-a/out.txt\n\n" +
      "--- last 200 lines ---\n" +
      "t".repeat(8000);
    const v = presentResult({ result: s, turnEnded: true });
    expect(v.kind).toBe("folded");
    if (v.kind !== "folded") throw new Error("应该 folded");
    expect(v.writeTruncated).toBe(true);
    expect(v.filePath).toBe("/var/folders/x/T/ides-tool-output-a/out.txt");
  });

  it("普通结果 writeTruncated 必须是 false（不能对所有结果都说「被截过」）", () => {
    const v = presentResult({ result: "普通输出", turnEnded: true });
    if (v.kind !== "whole") throw new Error("应该 whole");
    expect(v.writeTruncated).toBe(false);
    expect(v.filePath).toBeUndefined();
  });
});
