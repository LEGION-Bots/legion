/**
 * 「你的消息」mock 判据。
 *
 * 钉住煊 2026-12-13 拍板的「全进」：知会（expectsReply=false）也进列表，
 * 不能偷偷只留「等我回」的 —— 那是我自己加戏，不是产品决定。
 */
import { beforeEach, describe, expect, it } from "vitest";
import {
  isNewAt,
  markFresh,
  messagesMockDetail,
  messagesMockHandlers,
  messagesMockList,
  resetMessagesMock,
  type UserInboxMessage,
} from "./model";

describe("「你的消息」mock —— 全进原则", () => {
  beforeEach(() => resetMessagesMock());

  it("知会（expectsReply=false）也在列表里（全进，不偷偷过滤）", () => {
    const all = messagesMockList();
    expect(all.length).toBeGreaterThan(0);
    expect(all.some((m) => m.expectsReply === false)).toBe(true);
    expect(all.some((m) => m.expectsReply === true)).toBe(true);
  });

  it("handler 形状对齐 contract：userMessages 返回数组", () => {
    const out = messagesMockHandlers.userMessages({});
    expect(Array.isArray(out)).toBe(true);
    expect(out[0]).toHaveProperty("id");
    expect(out[0]).toHaveProperty("subject");
    expect(out[0]).toHaveProperty("expectsReply");
    expect(out[0]).toHaveProperty("channel");
  });

  it("limit 生效，且被夹在 1..200", () => {
    expect(messagesMockList(2).length).toBe(2);
    expect(messagesMockList(999).length).toBe(messagesMockList().length);
    expect(messagesMockList(0).length).toBeGreaterThanOrEqual(1);
  });

  it("reset 能复位（HMR / 测试隔离）", () => {
    const first = messagesMockList().map((m) => m.id);
    resetMessagesMock();
    expect(messagesMockList().map((m) => m.id)).toEqual(first);
  });
});

describe("「你的消息」全文 mock（点开卡片时按 id 取）", () => {
  beforeEach(() => resetMessagesMock());

  it("已知 id → 头部 + bodyText 全文（比 snippet 长，带 markdown）", () => {
    const d = messagesMockDetail("msg_demo_001");
    expect(d).not.toBeNull();
    expect(d!.id).toBe("msg_demo_001");
    expect(d!.bodyText).toBeTruthy();
    const head = messagesMockList().find((m) => m.id === "msg_demo_001")!;
    expect(d!.bodyText!.length).toBeGreaterThan(head.snippet.length);
    // ⚠️ 不返回 snippet —— 跟后端 detail_json 同形
    expect(d).not.toHaveProperty("snippet");
  });

  it("未知 id → null（跟后端 `Ok(None)` 同语义，不是抛错）", () => {
    expect(messagesMockDetail("nope")).toBeNull();
  });

  it("handler 形状对齐 contract：userMessageDetail 收 messageId", () => {
    const out = messagesMockHandlers.userMessageDetail({ messageId: "msg_demo_002" });
    expect(out?.subject).toBeTruthy();
    expect(out?.bodyText).toBeTruthy();
  });
});

describe("「你的消息」新消息水位（煊 2026-12-13：靠不刷新实现）", () => {
  const msg = (id: string, createdAt: string): UserInboxMessage => ({
    id,
    channel: "legion",
    from: "t3@legion.local",
    fromName: null,
    subject: id,
    createdAt,
    expectsReply: false,
    snippet: "",
  });

  it("createdAt 晚于水位才算新；等于/早于都不算（边界时刻甩得掉）", () => {
    const wm = Date.parse("2026-12-13T10:00:00Z");
    const out = markFresh(
      [
        msg("before", "2026-12-13T09:59:59Z"),
        msg("exact", "2026-12-13T10:00:00Z"),
        msg("after", "2026-12-13T10:00:01Z"),
      ],
      wm,
    );
    expect(out.map((m) => m.isNew)).toEqual([false, false, true]);
  });

  it("⭐ 下次打开用新水位重算 → 上次那批变非新（不做同步刷新的核心语义）", () => {
    const old = [msg("a", "2026-12-13T10:00:01Z")];
    // 本次打开：水位 10:00 → a 是新
    const thisOpen = markFresh(old, Date.parse("2026-12-13T10:00:00Z"));
    expect(thisOpen[0].isNew).toBe(true);
    // markRead 把水位推到 10:05，但不改本次快照对象（模拟 view 不刷新）
    const newWatermark = Date.parse("2026-12-13T10:05:00Z");
    expect(thisOpen[0].isNew).toBe(true); // 本次渲染仍是新
    // 下次打开：用新水位重新 markFresh → 变非新
    const nextOpen = markFresh(old, newWatermark);
    expect(nextOpen[0].isNew).toBe(false);
  });

  it("坏时间串保守算非新（不误报）", () => {
    expect(markFresh([msg("bad", "not-a-date")], 0)[0].isNew).toBe(false);
  });
});

describe("isNewAt —— 侧栏红点轮询与卡片 new 徽标共用同一判断", () => {
  it("晚于水位算新，等于/早于/坏串都不算（跟 markFresh 同源）", () => {
    const wm = Date.parse("2026-12-13T10:00:00Z");
    expect(isNewAt("2026-12-13T10:00:01Z", wm)).toBe(true);
    expect(isNewAt("2026-12-13T10:00:00Z", wm)).toBe(false);
    expect(isNewAt("2026-12-13T09:59:59Z", wm)).toBe(false);
    expect(isNewAt("not-a-date", wm)).toBe(false);
  });
});
