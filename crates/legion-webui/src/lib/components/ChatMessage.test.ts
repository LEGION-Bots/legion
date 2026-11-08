import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import ChatMessage from "./ChatMessage.svelte";
import type { AssistantTurn, UserMessage } from "$lib/chat/reducer";

/**
 * 组件级渲染断言（L1 层，**不起浏览器**）。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么这个文件存在（#98 的教训）
 * ══════════════════════════════════════════════════════════════
 * `9336a0b` 修过「用户气泡不渲染 markdown」，`652c649` 重构时又退回了纯文本。
 * **中间没有任何东西变红** —— 因为 `render-bubble.test.ts` 测的是渲染器本身
 * （`renderBubbleMarkdown`），而不是「`ChatMessage` 真的用它渲染 user 消息」。
 *
 * ⇒ 判据：**测了零件不等于测了接线**。这里测的是接线。
 *
 * ══════════════════════════════════════════════════════════════
 * 怎么做到「不起浏览器也能断言 DOM」
 * ══════════════════════════════════════════════════════════════
 * 用 `svelte/server` 的 `render()`（Svelte 5 自带，**零新依赖**）。
 * 它走的是真的组件编译产物 + 真的 `renderBubbleMarkdown()`，
 * 输出的 HTML 里 `<span data-file-card=…>` 就是浏览器里会拿到的那个标记。
 *
 * ⚠️ 它验不了「`attachFileCards()` 把占位换成真卡片」那一步 —— 那要 DOM。
 *    但**占位标记在不在**恰好是分界点：标记不在 ⇒ 卡片永远换不出来。
 *    而标记在不在，正是 `9336a0b` / `652c649` 那次回归改变的东西。
 */

const userMsg = (text: string): UserMessage => ({ kind: "user", id: "u1", text });

/** SSR 出的 HTML 串（`body` 就是组件渲染结果） */
const html = (m: UserMessage | AssistantTurn): string =>
  render(ChatMessage, { props: { message: m } }).body;

describe("ChatMessage —— user 消息必须走 markdown 渲染（#98 回归防线）", () => {
  it("⭐⭐ 附件 md 语法要变成卡片占位，不是原样的 `![](…)` 源码", () => {
    const raw = "![bench-报告.md](/Users/x/Desktop/bench-报告.md) 这是测试报告";
    const out = html(userMsg(raw));

    // ⭐ 核心断严：占位标记必须在（attachFileCards 靠它才能换成真卡片）
    expect(out).toContain('data-file-card="bench-报告.md"');
    expect(out).toContain('data-href="/Users/x/Desktop/bench-报告.md"');

    // ⭐ 负向：md 源码**不该原样出现在气泡文本里**
    //   （`![](...)` 还在 ⇒ 就是没渲染，跟 bug 现象一模一样）
    expect(out).not.toContain("![bench-报告.md]");
  });

  it("⭐ 粗体 / 行内 code / 列表都要真的渲染成标签", () => {
    const out = html(userMsg("**粗体** 和 `code`\n\n- 一\n- 二"));

    expect(out).toContain("<strong>粗体</strong>");
    expect(out).toContain("<code>code</code>");
    expect(out).toContain("<li>一</li>");
    // 负向：裸语法不该漏出来
    expect(out).not.toContain("**粗体**");
  });

  it("普通纯文本消息不受影响（没有 md 语法时就是一段 p）", () => {
    const out = html(userMsg("你好"));
    expect(out).toContain("<p>你好</p>");
  });

  it("user 内容里的原始 HTML 也被两道闸挡住（安全性不因走 user 侧而放松）", () => {
    const out = html(userMsg('前面 <img src=x onerror="alert(1)"> 后面'));
    // 原始 HTML token 被丢弃 ⇒ 不产生真 img 标签
    expect(out).not.toContain("<img");
    // 但文字信息留住了（不是整段消失）
    expect(out).toContain("前面");
  });

  it("危险协议链接不产出 href", () => {
    const out = html(userMsg("[点我](javascript:alert(1))"));
    expect(out).not.toContain("javascript:");
    expect(out).toContain("点我"); // 文本留住
  });
});

describe("ChatMessage —— assistant 侧不回归", () => {
  const assistant = (text: string): AssistantTurn => ({
    kind: "assistant",
    id: "t1",
    status: "done",
    iters: [{ index: 1, parts: [{ kind: "text", text, status: "done" }] }],
  });

  it("assistant 正文照样渲染 markdown（两路现在走同一个组件）", () => {
    const out = html(assistant("**粗体** 和 ![a.pdf](/x/a.pdf)"));
    expect(out).toContain("<strong>粗体</strong>");
    expect(out).toContain('data-file-card="a.pdf"');
  });
});

/**
 * ⭐⭐ 思考块的默认展开/折叠（2026-11-08 真机 bug 的回归防线）
 *
 * # 这个 bug 是什么
 *
 * 用户报：**思维链块一展开就被收回去**（同一个气泡里，最新的思考块刚出现时）。
 *
 * 根因不在 `shouldExpandThinking`（那个纯函数一直是对的），
 * 而在**它被当成受控属性绑进了 effect**：
 *
 * ```js
 * // ChatMessage.svelte 的编译产物（Svelte 5）
 * $.template_effect(($0, $1) => {
 *   details_1.open = $0;                 // ← 无条件赋值
 *   $.set_text(text_10, $.get(p).text);  // ← 同一个 effect 里读了 p.text
 * }, [() => shouldExpandThinking(...), …]);
 * ```
 *
 * 编译器把 `open` 和 `{p.text}` 合进一个 effect ⇒ 流式每来一个 delta
 * 就整个 effect 重跑 ⇒ `open` 被写回默认值 ⇒ 用户手动展开的被抹掉。
 *
 * ⚠️ 所以这是**流式期间思考块永远打不开**，不是"偶尔闪一下"。
 *
 * # 这个文件守什么
 *
 * SSR（`svelte/server`）测不了「点了之后不被收回」—— 那需要真 DOM 和真 delta。
 * 但那一段的**前提**可以测：**没有用户表态时，默认值必须正确落到 HTML 上**。
 * 默认值一旦接错线（比如恒定 false），下面的断言先红。
 *
 * 交互那一半的证据在 PR 正文里（快通道 CDP 实测：修复前 1 秒后 open=true→false，
 * 修复后保持 true；负向验证做过，回退代码确实能复现）。
 */
describe("ChatMessage —— 思考块默认展开状态（#thinking-toggle 回归）", () => {
  /** 一条 assistant 消息，可选带正文 */
  const turn = (parts: AssistantTurn["iters"][number]["parts"], aborted = false): AssistantTurn => ({
    kind: "assistant",
    id: "a1",
    status: aborted ? "done" : "streaming",
    iters: [{ index: 1, parts, ...(aborted ? { endReason: "aborted" as const } : {}) }],
  });

  const thinkingPart = { kind: "thinking" as const, text: "想一想", status: "streaming" as const };
  const textPart = { kind: "text" as const, text: "正文", status: "done" as const };

  it("没有正文 ⇒ 思考块默认展开（`open` 出现在模板里）", () => {
    const out = html(turn([thinkingPart]));
    expect(out).toContain("<details");
    expect(out).toMatch(/<details[^>]*\bopen\b/);
  });

  it("⭐ 有正文 ⇒ 思考块默认折叠（不该摊开一大块推理）", () => {
    const out = html(turn([textPart, thinkingPart]));
    // 负向断言：这个 details 上不能有 open
    const details = out.match(/<details[^>]*class="[^"]*thinking[^"]*"[^>]*>/)?.[0] ?? "";
    expect(details).not.toBe("");
    expect(details).not.toMatch(/\bopen\b/);
  });

  it("⭐ 被 abort ⇒ 即使没有正文也折叠（用户点了停止=不想看了）", () => {
    const out = html(turn([thinkingPart], true));
    const details = out.match(/<details[^>]*class="[^"]*thinking[^"]*"[^>]*>/)?.[0] ?? "";
    expect(details).not.toBe("");
    expect(details).not.toMatch(/\bopen\b/);
  });
});
