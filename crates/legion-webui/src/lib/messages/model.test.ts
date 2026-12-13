/**
 * 「你的消息」mock 判据。
 *
 * 钉住煊 2026-12-13 拍板的「全进」：知会（expectsReply=false）也进列表，
 * 不能偷偷只留「等我回」的 —— 那是我自己加戏，不是产品决定。
 */
import { beforeEach, describe, expect, it } from "vitest";
import { messagesMockHandlers, messagesMockList, resetMessagesMock } from "./model";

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
