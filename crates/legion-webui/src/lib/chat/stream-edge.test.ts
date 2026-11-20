/**
 * 「流式边沿按会话算」的判据测试 —— #717。
 *
 * 这条测试守的是一个**具体的真机 bug**，不是泛泛的覆盖率：
 *
 * > A 在流式时切到 B ⇒ B 的视口被拽到中间，滚不到底。
 *
 * ## 为什么这些用例长这样
 *
 * #717 的对照组只有**一个变量**：源 agent 切走时是不是 streaming。
 * ⇒ 用例 2 和用例 3 的 B 数据、操作**完全相同**，只有 A 的状态不同，
 *   结果必须相同（都无边沿）。这两条合起来是一条硬判据。
 */

import { describe, expect, it } from "vitest";
import { noteStreaming, type StreamBaseline } from "./stream-edge";

describe("noteStreaming", () => {
  const fresh = (): StreamBaseline => new Map();

  it("同一会话里 true → false ⇒ 是边沿（「本轮跑完了」该做的事要做）", () => {
    const b = fresh();
    expect(noteStreaming(b, "A", true)).toBe(false); // 刚开始流，还不是边沿
    expect(noteStreaming(b, "A", false)).toBe(true); // 这一下才是
  });

  it("首次见到的会话不造边沿（不能拿别人的状态当它的历史）", () => {
    const b = fresh();
    expect(noteStreaming(b, "B", false)).toBe(false);
  });

  it("⭐ A 流式中 → 切到 B（B 不流）⇒ **没有**边沿（#717 本体）", () => {
    const b = fresh();
    noteStreaming(b, "A", true); // 用户在 A，A 在流

    // 切到 B。B 不流。
    expect(noteStreaming(b, "B", false)).toBe(false);
  });

  it("⭐ 对照组：A 空闲 → 切到 B（同样不流）⇒ 也没有边沿", () => {
    const b = fresh();
    noteStreaming(b, "A", false);

    expect(noteStreaming(b, "B", false)).toBe(false);
  });

  it("切回仍在流的 A ⇒ 没有边沿（它没结束，别抢用户位置）", () => {
    const b = fresh();
    noteStreaming(b, "A", true);
    noteStreaming(b, "B", false);

    expect(noteStreaming(b, "A", true)).toBe(false);
  });

  it("切回「在别处跑完了」的 A ⇒ 有边沿（那段内容用户还没看过）", () => {
    const b = fresh();
    noteStreaming(b, "A", true); // 流式中离开
    noteStreaming(b, "B", false); // 在 B 待着

    expect(noteStreaming(b, "A", false)).toBe(true);
  });

  it("两个会话的基线互不覆盖（一个在流不影响另一个的判定）", () => {
    const b = fresh();
    noteStreaming(b, "A", true);

    // B 自己跑完一轮：仍然要能正常触发
    noteStreaming(b, "B", true);
    expect(noteStreaming(b, "B", false)).toBe(true);

    // 而 A 的基线还在「在流」
    expect(b.get("A")).toBe(true);
  });

  it("反复 false 不累积出边沿（重算 / 窗口缩放不该触发）", () => {
    const b = fresh();
    expect(noteStreaming(b, "A", false)).toBe(false);
    expect(noteStreaming(b, "A", false)).toBe(false);
    expect(noteStreaming(b, "A", false)).toBe(false);
  });

  it("空 key 也按会话算（ChatView 的 resetKey 缺省是空串）", () => {
    const b = fresh();
    expect(noteStreaming(b, "", true)).toBe(false);
    expect(noteStreaming(b, "", false)).toBe(true);
  });
});
