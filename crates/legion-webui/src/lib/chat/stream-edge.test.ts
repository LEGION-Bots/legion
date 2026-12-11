/**
 * 「流式边沿按会话算」的判据测试 —— #717 + 2026-12-11 的错配帧补丁。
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
 *
 * ## 第二组（错的观测）同理
 *
 * 2026-12-11 那次不是「分会话」能救的：切过去那一帧 `messages` 还是**上一个人**的。
 * ⇒ 用例「错配帧不写基线」与「错配帧之后真数据到了」是两个变量：
 *   `observedKey` 变了，结果必须不同（前者不触发、后者也不触发 —— 因为基线根本没被写脏）。
 *   而「闸门之后真边沿还能触发」那条是反向对照：**别把正常路径一起掐死。**
 */

import { describe, expect, it } from "vitest";
import { noteStreaming, type StreamBaseline } from "./stream-edge";

describe("noteStreaming", () => {
  const fresh = (): StreamBaseline => new Map();

  it("同一会话里 true → false ⇒ 是边沿（「本轮跑完了」该做的事要做）", () => {
    const b = fresh();
    expect(noteStreaming(b, "A", "A", true)).toBe(false); // 刚开始流，还不是边沿
    expect(noteStreaming(b, "A", "A", false)).toBe(true); // 这一下才是
  });

  it("首次见到的会话不造边沿（不能拿别人的状态当它的历史）", () => {
    const b = fresh();
    expect(noteStreaming(b, "B", "B", false)).toBe(false);
  });

  it("⭐ A 流式中 → 切到 B（B 不流）⇒ **没有**边沿（#717 本体）", () => {
    const b = fresh();
    noteStreaming(b, "A", "A", true); // 用户在 A，A 在流

    // 切到 B。B 不流。
    expect(noteStreaming(b, "B", "B", false)).toBe(false);
  });

  it("⭐ 对照组：A 空闲 → 切到 B（同样不流）⇒ 也没有边沿", () => {
    const b = fresh();
    noteStreaming(b, "A", "A", false);

    expect(noteStreaming(b, "B", "B", false)).toBe(false);
  });

  it("切回仍在流的 A ⇒ 没有边沿（它没结束，别抢用户位置）", () => {
    const b = fresh();
    noteStreaming(b, "A", "A", true);
    noteStreaming(b, "B", "B", false);

    expect(noteStreaming(b, "A", "A", true)).toBe(false);
  });

  it("切回「在别处跑完了」的 A ⇒ 有边沿（那段内容用户还没看过）", () => {
    const b = fresh();
    noteStreaming(b, "A", "A", true); // 流式中离开
    noteStreaming(b, "B", "B", false); // 在 B 待着

    expect(noteStreaming(b, "A", "A", false)).toBe(true);
  });

  it("两个会话的基线互不覆盖（一个在流不影响另一个的判定）", () => {
    const b = fresh();
    noteStreaming(b, "A", "A", true);

    // B 自己跑完一轮：仍然要能正常触发
    noteStreaming(b, "B", "B", true);
    expect(noteStreaming(b, "B", "B", false)).toBe(true);

    // 而 A 的基线还在「在流」
    expect(b.get("A")).toBe(true);
  });

  it("反复 false 不累积出边沿（重算 / 窗口缩放不该触发）", () => {
    const b = fresh();
    expect(noteStreaming(b, "A", "A", false)).toBe(false);
    expect(noteStreaming(b, "A", "A", false)).toBe(false);
    expect(noteStreaming(b, "A", "A", false)).toBe(false);
  });

  it("空 key 也按会话算（ChatView 的 resetKey 缺省是空串）", () => {
    const b = fresh();
    expect(noteStreaming(b, "", "", true)).toBe(false);
    expect(noteStreaming(b, "", "", false)).toBe(true);
  });

  // ── 2026-12-11：这一帧的观测属于别人 ────────────────────────────
  //
  // 现场（`legion-2026-12-11.jsonl`，09:40:19 本地）：
  //
  // ```text
  // switch      key=yan  msgs=16  strm=True   prevKey=paxc   ← 16 条是 paxc 的
  // stream-edge key=yan  msgs=16  from=False to=True         ← 拿 paxc 的"在流"给 yan 记了 true
  // stream-edge key=yan  msgs=23  strm=False from=True justEnded=True
  // turn-start  key=yan  gap=566                             ← 视口被顶走
  // ```

  it("⭐⭐ 错配帧不写基线 ⇒ 真数据到了也没有假边沿（2026-12-11 本体）", () => {
    const b = fresh();

    // 帧 1：界面已经切到 yan，但拿到的 messages 还是 paxc 那份（在流）
    expect(noteStreaming(b, "yan", "paxc", true)).toBe(false);
    // ⇒ 这一帧**什么都没写**（写什么都是错的）
    expect(b.has("yan")).toBe(false);

    // 帧 2：yan 的真数据到了，没在流 —— 这才是这个会话第一次被观测
    expect(noteStreaming(b, "yan", "yan", false)).toBe(false);
  });

  it("错配帧不会把别人的状态写进这个会话（基线仍然不存在）", () => {
    const b = fresh();
    noteStreaming(b, "A", "A", true); // A 在流，基线 true

    noteStreaming(b, "B", "A", true); // 错配帧：界面在 B，数据还是 A 的

    expect(b.has("B")).toBe(false); // B 的档没被建
    expect(b.get("A")).toBe(true); // A 的档也没被动
  });

  it("错配帧不会把已有会话的基线改脏（否则下一次真数据就是假边沿）", () => {
    const b = fresh();
    noteStreaming(b, "A", "A", true);
    noteStreaming(b, "A", "A", false); // 真边沿已经触发过了
    expect(b.get("A")).toBe(false);

    // 错配帧：此时 A 的 messages 里恰好有一条在流的（别的会话串进来的）
    expect(noteStreaming(b, "A", "B", true)).toBe(false);
    expect(b.get("A")).toBe(false); // ← 关键：基线没被别人的 true 改掉

    // 所以下一次 A 的真数据仍然只是「还是没在流」，不会翻出边沿
    expect(noteStreaming(b, "A", "A", false)).toBe(false);
  });

  it("闸门不能把正常路径一起掐死：错配帧之后真边沿仍要能触发", () => {
    const b = fresh();
    noteStreaming(b, "A", "B", true); // 错配帧，丢弃

    expect(noteStreaming(b, "A", "A", true)).toBe(false); // A 真的开始流了
    expect(noteStreaming(b, "A", "A", false)).toBe(true); // 跑完了 ⇒ 边沿
  });

  it("空串不能当「不检查」的哨兵（resetKey 缺省是空串）", () => {
    const b = fresh();
    // 没有会话（空串）却拿到了 A 的数据 ⇒ 同样是错配，不许写
    expect(noteStreaming(b, "", "A", true)).toBe(false);
    expect(b.has("")).toBe(false);
  });
});
