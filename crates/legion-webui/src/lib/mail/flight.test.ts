import { describe, expect, it } from "vitest";
import {
  agentIdFromAddress,
  flightFromEvent,
  LEGION_MAIL_DOMAIN,
  recipientsFromArgs,
} from "./flight";

/** 造一条 send_msg 的 toolCall 事件（线格式见 contract.ts 的 toolCall 变体） */
function sendMsg(over: Record<string, unknown> = {}) {
  return {
    type: "toolCall",
    turnId: "t1",
    iter: 1,
    callId: "c1",
    name: "send_msg",
    args: JSON.stringify({ to: ["ade@legion.local"], subject: "hi", body: "..." }),
    agentId: "rush",
    ...over,
  };
}

describe("agentIdFromAddress", () => {
  it("本域地址取 @ 前的 profile 名", () => {
    expect(agentIdFromAddress("ade@legion.local")).toBe("ade");
    expect(agentIdFromAddress("  Er@Legion.Local  ")).toBe("er");
  });

  it("非本域 / 空 / 畸形地址 → null", () => {
    expect(agentIdFromAddress("ade@example.com")).toBeNull();
    expect(agentIdFromAddress("ade@legion.local.evil")).toBeNull();
    expect(agentIdFromAddress("")).toBeNull();
    expect(agentIdFromAddress("a b@legion.local")).toBeNull();
    expect(agentIdFromAddress("a@ADE@legion.local")).toBeNull();
    expect(agentIdFromAddress("../x@legion.local")).toBeNull();
  });

  it("域名常量本身稳定（跟后端约定一致）", () => {
    expect(LEGION_MAIL_DOMAIN).toBe("@legion.local");
  });
});

describe("recipientsFromArgs", () => {
  it("正常 to 数组", () => {
    expect(recipientsFromArgs('{"to":["a@legion.local","b@legion.local"]}')).toEqual([
      "a@legion.local",
      "b@legion.local",
    ]);
  });

  it("坏 JSON / 缺 to / 非数组 / 混类型 → 不抛，过滤出字符串", () => {
    expect(recipientsFromArgs("not json")).toEqual([]);
    expect(recipientsFromArgs("{}")).toEqual([]);
    expect(recipientsFromArgs('{"to":"a@legion.local"}')).toEqual([]);
    expect(recipientsFromArgs('{"to":[1,null,"a@legion.local"]}')).toEqual([
      "a@legion.local",
    ]);
    expect(recipientsFromArgs("")).toEqual([]);
  });
});

describe("flightFromEvent —— 什么才算一次飞行", () => {
  it("send_msg 且收件人在列表 → 飞，方向 = 发信人→收件人", () => {
    expect(flightFromEvent(sendMsg(), ["rush", "ade"])).toEqual({
      from: "rush",
      to: "ade",
      callId: "c1",
    });
  });

  it("非 toolCall / 非 send_msg 的工具 → 不飞（别把 read/write 画成飞信）", () => {
    expect(flightFromEvent(sendMsg({ type: "toolResult" }), ["rush", "ade"])).toBeNull();
    expect(flightFromEvent(sendMsg({ name: "read" }), ["rush", "ade"])).toBeNull();
    expect(flightFromEvent(sendMsg({ name: "inbox" }), ["rush", "ade"])).toBeNull();
  });

  it("缺 agentId → 不飞（没有起点就不画）", () => {
    expect(flightFromEvent(sendMsg({ agentId: "  " }), ["rush", "ade"])).toBeNull();
    expect(flightFromEvent(sendMsg({ agentId: undefined }), ["rush", "ade"])).toBeNull();
  });

  it("收件人不在已知列表 → 不飞（不对着空气画弧线）", () => {
    expect(flightFromEvent(sendMsg(), ["rush", "er"])).toBeNull();
  });

  it("全部是非本域地址 → 不飞", () => {
    expect(
      flightFromEvent(sendMsg({ args: '{"to":["x@gmail.com"]}' }), ["rush", "x"]),
    ).toBeNull();
  });

  it("群发取第一个能映射的收件人（一次只画一条）", () => {
    const ev = sendMsg({
      args: '{"to":["outsider@gmail.com","er@legion.local","ade@legion.local"]}',
    });
    expect(flightFromEvent(ev, ["rush", "ade", "er"])).toMatchObject({ to: "er" });
  });

  it("自己发给自己 → 也飞（回环）", () => {
    const ev = sendMsg({ args: '{"to":["rush@legion.local"]}' });
    expect(flightFromEvent(ev, ["rush"])).toMatchObject({ from: "rush", to: "rush" });
  });

  it("缺 callId 时用 from:addr 兜底去重键", () => {
    const ev = sendMsg({ callId: undefined });
    expect(flightFromEvent(ev, ["rush", "ade"])?.callId).toBe("rush:ade@legion.local");
  });
});
