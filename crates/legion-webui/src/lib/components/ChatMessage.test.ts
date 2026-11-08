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
 * ⭐⭐ 轨迹（trace）的渲染（v4 设计稿，2026-11-08）
 *
 * # 守什么
 *
 * 判据与坑在 `lib/chat/trace.ts` 的模块文档里。这里只守**接线**：
 * 那套模型有没有真的落到 HTML 上（`trace.ts` 自己的单测测不到这个）。
 *
 * ⚠️ 为什么旧的「思考块默认展开」测试删掉了：
 * 它测的是 `<details class="thinking" open>` 那个结构 —— **设计变了**，
 * thinking 不再是可展开的块，而是变成 trace 里的一行 murmur。
 * 它守的 bug（流式期间思考块打不开）在新结构下**不存在**。
 * ⇒ 不是删测试逃避，是跟着设计换断言。
 */
describe("ChatMessage —— 轨迹渲染（接线）", () => {
  const makeTurn = (iters: AssistantTurn["iters"], status: "streaming" | "done" = "done"): AssistantTurn => ({
    kind: "assistant",
    id: "a1",
    status,
    iters,
  });

  const text = (t: string) => ({ kind: "text" as const, text: t, status: "done" as const });
  const think = (t: string) => ({ kind: "thinking" as const, text: t, status: "done" as const });
  const tool = (name: string, args: string, status: "done" | "error" = "done") => ({
    kind: "tool" as const,
    callId: "c1",
    name,
    args,
    status,
  });

  it("判据 ①：纯聊天轮次**不画** trace 壳", () => {
    const out = html(makeTurn([{ index: 1, parts: [text("今天挺好的。")] }]));
    expect(out).not.toContain('class="trace"');
    // 正文照常渲染
    expect(out).toContain("今天挺好的");
  });

  it("有工具调用 ⇒ 画出 trace 壳 + 工具签名", () => {
    const out = html(
      makeTurn([
        {
          index: 1,
          parts: [text("跑一下："), tool("bash", '{"command":"cargo test"}')],
        },
      ]),
    );
    expect(out).toContain('class="trace');
    // 签名是 key="value"，不是原始 JSON
    expect(out).toContain("command=");
    expect(out).toContain("cargo test");
  });

  it("⭐ 汇报**露在窗外**（不在 trace 的 ev-scroll 里）", () => {
    const out = html(
      makeTurn([
        { index: 1, parts: [text("看看："), tool("bash", '{"command":"ls"}')] },
        { index: 2, parts: [think("该怎么写总结。"), text("都好了，一共改了三处。")] },
      ]),
    );
    expect(out).toContain("都好了，一共改了三处");

    // ⭐ 汇报不该出现在**任何一条事件行**里（它不是过程）
    const evRows = out.match(/<div class="ev[^"]*"[^>]*>[\s\S]*?<\/div>/g) ?? [];
    expect(evRows.length).toBeGreaterThan(0);
    for (const row of evRows) {
      expect(row).not.toContain("都好了，一共改了三处");
    }
  });

  it("判据 ③：有失败 ⇒ 失败条单独存在（脱离滚动流）", () => {
    const out = html(
      makeTurn([
        {
          index: 1,
          parts: [text("跑："), tool("bash", '{"command":"cargo fmt"}', "error")],
        },
      ]),
    );
    // Svelte 会给 class 加 scope 后缀（failbar svelte-xxx），别精确匹配
    expect(out).toMatch(/class="failbar\b/);
  });

  it("没有失败 ⇒ 不画失败条", () => {
    const out = html(
      makeTurn([{ index: 1, parts: [text("跑："), tool("bash", '{"command":"cargo test"}')] }]),
    );
    expect(out).not.toMatch(/class="failbar\b/);
  });

  it("判据 ⑤：折叠态那行装的是 murmur（不是 toolcall）", () => {
    const out = html(
      makeTurn([
        {
          index: 1,
          parts: [text("先找 reducer 怎么配对 tool_result"), tool("bash", '{"command":"grep x"}')],
        },
      ]),
    );
    expect(out).toContain("mq-line");
    expect(out).toContain("先找 reducer 怎么配对 tool_result");
  });
});
