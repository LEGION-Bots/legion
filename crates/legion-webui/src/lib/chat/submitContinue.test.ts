import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ipc, mockBus } from "$lib/ipc";
import { createChatStore } from "./chatStore.svelte";

/**
 * `submitContinue` 的语义测试（#276 / #292）。
 *
 * ## 这个函数只有两条判据，但两条都能悄悄错
 *
 * 1. **必须带 `origin: "system"`** —— 漏了就成了「用户打的字」，
 *    聊天记录里会多出一条用户从没说过的话。
 * 2. **不能自己 append 用户气泡** —— 气泡由后端事件流决定（`origin=injected`
 *    那条不该被画成用户气泡）。前端先加一个等于**绕过**了那条规则。
 *
 * ⚠️ 这两条都是「漏了也能跑、界面上看着还挺正常」的那种错误，
 * 所以必须有测试挡着（照 AGENTS.md §3.2：写一条测试 ≠ 这条测试能挡住删除）。
 *
 * ✅ 负向验证过：把 `origin: "system"` 删掉 ⇒ 第一条红；
 *    在 `submitContinue` 里补一句 `appendUser` ⇒ 第二条红。
 */

describe("chatStore.submitContinue（#276）", () => {
  let chat: ReturnType<typeof createChatStore>;

  beforeEach(async () => {
    mockBus.clear();
    chat = createChatStore();
    await chat.connect();
    chat.setAgent("cet");
  });

  afterEach(() => {
    vi.restoreAllMocks();
    chat.disconnect();
    mockBus.clear();
  });

  it("投递时带 origin=system —— 这是「继续」不是「用户打字」的全部区别", () => {
    const spy = vi.spyOn(ipc, "call");

    chat.submitContinue("cet", "用户点击了「继续」，请接着往下做。");

    expect(spy).toHaveBeenCalledTimes(1);
    const [cmd, arg] = spy.mock.calls[0] as [string, { agentId: string; text: string; origin?: string }];
    expect(cmd).toBe("agentSubmitMessage");
    expect(arg.agentId).toBe("cet");
    expect(arg.origin).toBe("system");
    expect(arg.text).toContain("继续");
  });

  it("⭐ 不自己加用户气泡 —— 气泡归事件流管", () => {
    vi.spyOn(ipc, "call");

    const before = chat.messages.length;
    chat.submitContinue("cet", "接着做");

    // 一条都不该多出来。如果这里变成 before + 1，就说明有人在本地
    // appendUser 了 —— 那会绕过「origin=injected 不画用户气泡」的规则。
    expect(chat.messages).toHaveLength(before);
  });

  it("没有 agentId 就不投递，而且说出来（不静默丢弃）", () => {
    const spy = vi.spyOn(ipc, "call");
    const err = vi.spyOn(console, "error").mockImplementation(() => {});

    chat.submitContinue("", "接着做");

    expect(spy).not.toHaveBeenCalled();
    expect(err).toHaveBeenCalled();
  });

  it("不重发上一条 user 消息 —— 只发「继续」本身", () => {
    // 判据（#276）：上游中断是「保留半截 turn + 落盘 raw」⇒ 内容已在上下文里。
    // 重发 = 同一份输入出现两次。这里只能看到一个 call，且正文不是原消息。
    const spy = vi.spyOn(ipc, "call");

    chat.submitContinue("cet", "用户点击了「继续」，请接着往下做。");

    expect(spy).toHaveBeenCalledTimes(1);
    const [, { text }] = spy.mock.calls[0] as [string, { text: string }];
    expect(text).not.toBe("");
    // 只打长度不打正文（隐私）—— 这里断言的是「没夹带别的东西」
    expect(text.length).toBeLessThan(100);
  });
});
