/**
 * `clampText` —— 纯文本「放得下 / 说出来」的判据（`<pre>` 用）。
 *
 * ## 为什么这条值得单独测
 *
 * 两种失败都是静默的：
 * - **不截断** ⇒ 10 MB 日志塞进一个文本节点，右栏排版卡死。没有报错。
 * - **静默截断** ⇒ 用户以为文件就这么点长，还以为自己看全了。
 *
 * 所以判据有两半：**该裁的裁**、**裁了要说**（`truncated` 是给界面那句提示的）。
 * 这里钉前一半和边界；提示文案在组件里（`viewer-components.test.ts`）。
 */
import { describe, expect, it } from "vitest";
import { clampText, TEXT_RENDER_LIMIT } from "./text-view";

describe("clampText —— 上限与边界", () => {
  it("短文本原样返回，且**不**标记截断", () => {
    const r = clampText("# 日志\n一行\n");
    expect(r.shown).toBe("# 日志\n一行\n");
    expect(r.truncated).toBe(false);
  });

  it("空串也是「没截断」（别把空文件报成『文件太大』）", () => {
    expect(clampText("")).toEqual({ shown: "", truncated: false });
  });

  it("⭐ 正好等于上限 ⇒ 不截断（边界是 `>` 不是 `>=`）", () => {
    const exact = "x".repeat(TEXT_RENDER_LIMIT);
    const r = clampText(exact);
    expect(r.truncated).toBe(false);
    expect(r.shown.length).toBe(TEXT_RENDER_LIMIT);
  });

  it("⭐ 超一个字符 ⇒ 截断，且结果长度正好是上限", () => {
    const over = "x".repeat(TEXT_RENDER_LIMIT + 1);
    const r = clampText(over);
    expect(r.truncated).toBe(true);
    expect(r.shown.length).toBe(TEXT_RENDER_LIMIT);
  });

  it("截的是**尾巴**，不是头（日志要看开头）", () => {
    const text = "HEAD" + "x".repeat(TEXT_RENDER_LIMIT) + "TAIL";
    const r = clampText(text);
    expect(r.truncated).toBe(true);
    expect(r.shown.startsWith("HEAD")).toBe(true);
    expect(r.shown.endsWith("TAIL")).toBe(false);
  });
});
