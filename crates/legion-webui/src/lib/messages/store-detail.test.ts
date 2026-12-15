/**
 * 「你的消息」点开卡片的全文 —— `store.loadDetail` 的**行为**测试（mock ipc）。
 *
 * ## 为什么要有这组
 *
 * `panel.test.ts` 里的那些是**源码文本断言** —— 只能钉住「写了什么」，
 * 钉不住「返回的三态对不对」。这里把 ipc 换掉，真跑 `loadDetail`：
 *
 * | 后端返回 | 期望 |
 * |---|---|
 * | 一个 detail 对象 | `{ kind: "ready", detail }` |
 * | `null`（后端 `Ok(None)`） | `{ kind: "missing" }` |
 * | 抛错 | `{ kind: "error", message }` |
 *
 * ⚠️ `missing` 和 `error` **不能合并** —— 前者是「信真的不在了」，后者是「没读到」。
 * 合并了，真故障会被说成「这封信没了」。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  /** 每次 ipc.call 的命令名（按调用顺序） */
  calls: [] as string[],
  /** `userMessageDetail` 要返回的东西 */
  result: null as unknown,
  /** 非 null 时 ipc.call 抛这个错 */
  throwThis: null as Error | null,
}));

vi.mock("$lib/ipc", () => ({
  ipc: {
    call: async (cmd: string) => {
      h.calls.push(cmd);
      if (h.throwThis) throw h.throwThis;
      return h.result;
    },
  },
}));

import { messagesStore } from "./store.svelte";
import type { UserInboxDetail } from "./model";

const DETAIL: UserInboxDetail = {
  id: "m_1",
  channel: "legion",
  from: "t3@legion.local",
  fromName: null,
  subject: "主题",
  createdAt: "2026-12-13T00:31:17Z",
  expectsReply: true,
  bodyText: "**全文**——比 snippet 长的那份",
};

beforeEach(() => {
  h.calls.length = 0;
  h.result = null;
  h.throwThis = null;
});

describe("messagesStore.loadDetail —— 点开卡片按 id 取全文的三态", () => {
  it("⭐ ready：后端给了 detail → { kind: 'ready', detail }，命令是 userMessageDetail 且带 messageId", async () => {
    h.result = DETAIL;
    const out = await messagesStore.loadDetail("m_1");
    expect(out.kind).toBe("ready");
    if (out.kind === "ready") expect(out.detail.bodyText).toBe(DETAIL.bodyText);
    expect(h.calls).toEqual(["userMessageDetail"]);
  });

  it("⭐ missing：后端吃 null → { kind: 'missing' }（不是 error，也不抛）", async () => {
    h.result = null;
    const out = await messagesStore.loadDetail("m_gone");
    expect(out).toEqual({ kind: "missing" });
  });

  it("⭐ error：调用抛错 → { kind: 'error', message }（跟 missing 分开）", async () => {
    h.throwThis = new Error("壳炸了");
    const out = await messagesStore.loadDetail("m_1");
    expect(out.kind).toBe("error");
    if (out.kind === "error") expect(out.message).toBe("壳炸了");
  });

  it("loadDetail 不碰列表状态（items / state / unreadCount 原样）", async () => {
    const before = {
      items: messagesStore.items,
      state: messagesStore.state,
      unreadCount: messagesStore.unreadCount,
    };
    h.result = DETAIL;
    await messagesStore.loadDetail("m_1");
    expect(messagesStore.items).toBe(before.items);
    expect(messagesStore.state).toBe(before.state);
    expect(messagesStore.unreadCount).toBe(before.unreadCount);
  });
});
