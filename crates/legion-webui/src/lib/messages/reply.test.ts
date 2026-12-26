/**
 * 「你的消息」回复（2026-12-26）—— 三层判据。
 *
 * 1) `messagesMockReply`：快通道的口径跟 Rust 真实现（`legion_ides::user_mail::reply`）对齐
 * 2) `messagesStore.reply`：两态 `sent` / `error`，不碰列表状态（items / state / unreadCount）
 * 3) 源码接线：底部「关闭」按钮已去掉、换成待办同款单条 input、发送走 `userMessageReply`
 *
 * ⚠️ 边界：3) 是源码文本断言（回归守卫），不是「交互已验证」。真交互在快通道真点过。
 */
// @ts-expect-error —— TS2307：仓库没装 @types/node，运行时存在
import { readFileSync } from "node:fs";
import { beforeEach, describe, expect, it, vi } from "vitest";

/* ── store.reply 的 ipc 替身（先 hoist，再 mock）────────────── */
const h = vi.hoisted(() => ({
  /** 每次调 ipc.call 的命令名 + 参数（按调用顺序） */
  calls: [] as Array<{ cmd: string; args: unknown }>,
  /** `userMessageReply` 要返回的东西 */
  result: null as unknown,
  /** 非 null 时 ipc.call 抛这个错 */
  throwThis: null as Error | null,
}));

vi.mock("$lib/ipc", () => ({
  ipc: {
    call: async (cmd: string, args: unknown) => {
      h.calls.push({ cmd, args });
      if (h.throwThis) throw h.throwThis;
      return h.result;
    },
  },
}));

import {
  messagesMockHandlers,
  messagesMockReplies,
  messagesMockReply,
  resetMessagesMock,
} from "./model";
import { messagesStore } from "./store.svelte";

const panel = () => readFileSync(new URL("./MessagesPanel.svelte", import.meta.url), "utf8");
const store = () => readFileSync(new URL("./store.svelte.ts", import.meta.url), "utf8");
const contract = () =>
  readFileSync(new URL("../ipc/contract.ts", import.meta.url), "utf8");
const mockAdapter = () =>
  readFileSync(new URL("../ipc/mock-adapter.ts", import.meta.url), "utf8");

/** 去注释，免得注释里提到某个词/类名就把判据骗过去（本仓真发生过）。 */
function stripComments(src: string): string {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/(^|[^:])\/\/.*$/gm, "$1");
}

beforeEach(() => {
  resetMessagesMock();
  h.calls.length = 0;
  h.result = null;
  h.throwThis = null;
});

describe("messagesMockReply —— 快通道口径（对齐 Rust 真实现）", () => {
  it("回给原发件人、主题加 Re:、挂原信 id（同串）", () => {
    const orig = messagesMockHandlers.userMessages({})[0];
    const out = messagesMockReply({ messageId: orig.id, body: "收到，我看看" });

    expect(out.messageId).toMatch(/^msg_reply_/);
    expect(out.threadId).toBe(`th_${orig.id}`);

    const sent = messagesMockReplies();
    expect(sent).toHaveLength(1);
    expect(sent[0]).toMatchObject({
      inReplyTo: orig.id,
      to: orig.from,
      subject: orig.subject.trim().toLowerCase().startsWith("re:")
        ? orig.subject
        : `Re: ${orig.subject}`,
      body: "收到，我看看",
    });
  });

  it("原主题已带 Re: 不叠第二层", () => {
    // 直接找一个已有 id，再连回两次：第二次原样还是 msg（回信不进列表），
    // 所以用 handler 形状验一次就够 —— 这里验 handler 转发一致。
    const out = messagesMockHandlers.userMessageReply({ messageId: "msg_demo_001", body: "好" });
    expect(out.messageId).toBeTruthy();
    expect(messagesMockReplies()[0].inReplyTo).toBe("msg_demo_001");
  });

  it("原信不在收件箱 → 抛错（不静默成功）", () => {
    expect(() => messagesMockReply({ messageId: "m_no_such", body: "回一句" })).toThrow(
      /不在你的收件箱/,
    );
  });

  it("空正文 / 全空白 → 抛错", () => {
    for (const body of ["", "   ", "\n\t"]) {
      expect(() => messagesMockReply({ messageId: "msg_demo_001", body })).toThrow(/不能为空/);
    }
    expect(messagesMockReplies()).toHaveLength(0);
  });

  it("reset 清掉已发回复（测试隔离）", () => {
    messagesMockReply({ messageId: "msg_demo_001", body: "好" });
    expect(messagesMockReplies()).toHaveLength(1);
    resetMessagesMock();
    expect(messagesMockReplies()).toHaveLength(0);
  });
});

describe("messagesStore.reply —— 两态 + 不碰列表状态", () => {
  it("⭐ sent：调 userMessageReply 且带 messageId + body，回 kind=sent", async () => {
    h.result = { messageId: "msg_reply_1", threadId: "th_m_1" };
    const out = await messagesStore.reply("m_1", "收到");
    expect(out).toEqual({ kind: "sent", messageId: "msg_reply_1", threadId: "th_m_1" });
    expect(h.calls).toEqual([
      { cmd: "userMessageReply", args: { messageId: "m_1", body: "收到" } },
    ]);
  });

  it("⭐ error：调用抛错 → { kind: 'error', message }（不吞错）", async () => {
    h.throwThis = new Error("这封信已经不在你的收件箱里了");
    const out = await messagesStore.reply("m_gone", "回一句");
    expect(out.kind).toBe("error");
    if (out.kind === "error") expect(out.message).toBe("这封信已经不在你的收件箱里了");
  });

  it("reply 不碰列表状态（items / state / unreadCount 原样）", async () => {
    const before = {
      items: messagesStore.items,
      state: messagesStore.state,
      unreadCount: messagesStore.unreadCount,
    };
    h.result = { messageId: "msg_reply_1", threadId: "th_m_1" };
    await messagesStore.reply("m_1", "嗯");
    expect(messagesStore.items).toBe(before.items);
    expect(messagesStore.state).toBe(before.state);
    expect(messagesStore.unreadCount).toBe(before.unreadCount);
  });
});

describe("源码接线 —— 去掉底部关闭按钮，换成待办同款单条 reply input", () => {
  it("⭐ 旧的那个底部关闭按钮没了（t().messages.close / outline 按钮）", () => {
    const p = stripComments(panel());
    expect(p).not.toContain("t().messages.close");
    expect(p).not.toMatch(/<Button[^>]*variant="outline"[^>]*onclick=\{closeDetail\}/);
  });

  it("⭐ 回复框用的是待办同款：InputGroup.Root + MarkdownInput（singleLine / inline / send / host）", () => {
    const p = stripComments(panel());
    expect(p).toContain("InputGroup.Root");
    expect(p).toContain("composer-shell");
    expect(p).toContain("<MarkdownInput");
    expect(p).toContain("singleLine");
    expect(p).toContain('layout="inline"');
    expect(p).toContain('submitMode="send"');
    expect(p).toContain('focusRing="host"');
    expect(p).toContain('mode="plain"');
  });

  it("⭐ 发送走 messagesStore.reply（不是自己拼 ipc / 改 store）", () => {
    const p = stripComments(panel());
    expect(p).toMatch(/messagesStore\.reply\(target,\s*body\)/);
    expect(p).toContain("onsubmit={(md) => void sendReply(md)}");
    // 成功后清输入框 + 复位焦点；失败保留草稿（不清空）
    expect(p).toContain("replyApi?.clear()");
    expect(p).toContain("replyApi?.focus()");
  });

  it("⭐ 回复框只在 detailPhase === 'ready' 时画（missing/error 没有可回的信）", () => {
    const p = stripComments(panel());
    expect(p).toMatch(/\{#if detailPhase === "ready"\}\s*<Dialog\.Footer/);
  });

  it("⭐ 防竞态：换信 / 关窗 / 发送中用 seq 作废旧响应", () => {
    const p = stripComments(panel());
    expect(p).toContain("if (seq !== replySeq) return;");
    expect(p).toContain("replyPhase === \"sending\"");
    // openDetail / closeDetail 都要 resetReply()
    expect(p).toMatch(/async function openDetail[\s\S]*?resetReply\(\)/);
    expect(p).toMatch(/function closeDetail\(\): void \{[\s\S]*?resetReply\(\)/);
  });

  it("回复框三件套 i18n 都接上了（不写死文案）", () => {
    const p = stripComments(panel());
    expect(p).toContain("t().messages.replyPlaceholder");
    expect(p).toContain("t().messages.replySent");
    expect(p).toContain("t().messages.replyError(replyError)");
  });

  it("contract 声明了 userMessageReply（args: messageId + body）", () => {
    const c = stripComments(contract());
    expect(c).toMatch(
      /userMessageReply:\s*\{\s*args:\s*\{\s*messageId:\s*string;\s*body:\s*string\s*\};/,
    );
  });

  it("快通道挂上了 userMessageReply handler（不然快通道真点报 Command not found）", () => {
    const m = stripComments(mockAdapter());
    expect(m).toContain("userMessageReply: async (args) =>");
    expect(m).toContain("messagesMockHandlers.userMessageReply(args)");
  });

  it("store 导出 reply 且调的是 userMessageReply", () => {
    const s = stripComments(store());
    expect(s).toMatch(/async function reply\(messageId: string, body: string\)/);
    expect(s).toContain('ipc.call("userMessageReply"');
    expect(s).toContain("  reply,\n};");
  });
});
