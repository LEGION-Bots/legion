import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import ChatMessage from "./ChatMessage.svelte";
import type { AssistantTurn, UserMessage } from "$lib/chat/reducer";
import { t } from "$lib/i18n/index.svelte";
import { resetBuildModeForTest, setBuildMode } from "$lib/platform/build-mode";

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
 * ⭐ **消息 footer 的时间戳**（煊 2026-11-21 要的「11月21日09:48」）。
 *
 * 这里守的是**接线** —— `fmtStamp` 自己的日期运算在 `records/date.test.ts`
 * 已经测透了，但「`ChatMessage` 真的把 `message.at` 喂给它、
 * 并落到 `<TurnStatus>` 里」只能在这里跑。
 *
 * ⚠️ 时区：`vite.config.ts` 钉了 `TZ=Asia/Shanghai` ⇒ `01:48Z` 是本地 `09:48`。
 */
describe("ChatMessage —— footer 时间戳（接线）", () => {
  const turn = (extra: Partial<AssistantTurn> = {}): AssistantTurn => ({
    kind: "assistant",
    id: "t1",
    status: "done",
    iters: [{ index: 1, parts: [{ kind: "text", text: "收工。", status: "done" }] }],
    ...extra,
  });

  it("⭐ 时间在「总耗时」**右边**（顺序由 DOM 决定，不靠 CSS）", () => {
    const out = html(turn({ at: "2026-11-21T01:48:00Z", elapsedMs: 7000 }));
    const iElapsed = out.indexOf("7秒");
    const iStamp = out.indexOf("11月21日09:48");
    expect(iElapsed).toBeGreaterThan(-1);
    expect(iStamp).toBeGreaterThan(iElapsed);
  });

  it("⭐ 没有 `elapsedMs` 的老数据，时间**照样要画**", () => {
    // 回归防线：`hasAny` 如果只判「有耗时就画」，这条会整块消失
    const out = html(turn({ at: "2026-11-21T01:48:00Z" }));
    expect(out).toContain("data-testid=\"turn-status\"");
    expect(out).toContain("11月21日09:48");
  });

  it("两项都有时都在（耗时 + 时间）", () => {
    const out = html(turn({ at: "2026-11-21T01:48:00Z", elapsedMs: 7000 }));
    expect(out).toContain("11月21日09:48");
    expect(out).toContain("7秒");
  });

  it("没有 `at` ⇒ 不画，也不 fallback 成「现在」", () => {
    const out = html(turn({ elapsedMs: 7000 }));
    // 耗时尚在（旧行为不能退化）
    expect(out).toContain("7秒");
    // 但没有任何像是日期的「月…日」
    expect(out).not.toMatch(/\d+月\d+日/);
  });

  it("`at` 解析不了 ⇒ 同样不画（不给假的）", () => {
    const out = html(turn({ at: "not-a-date", elapsedMs: 7000 }));
    expect(out).not.toMatch(/\d+月\d+日/);
  });

  it("流式中不画 footer（时间也不该提前露头）", () => {
    const out = html(turn({ status: "streaming", at: "2026-11-21T01:48:00Z" }));
    expect(out).not.toContain("11月21日09:48");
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

/**
 * ⭐⭐ 错误详情行的**接线**（#640，2026-11-20）
 *
 * # 这组守的是「接线」，不是「零件」
 *
 * `chat/error-text.test.ts` 测的是 `displayError()` 这个**零件** —— 它绿只能
 * 证明「函数该简化时会简化」，**证明不了 `ChatMessage` 真的调了它**。
 *
 * 把模板改回 `<p class="err">✕ {message.error}</p>`，零件测试 **5/5 依然全绿**，
 * 而 release 包会把 403 报文原样摊给用户 —— 正是本文件头那句
 * 「测了零件不等于测了接线」。
 *
 * # ⚠️ 默认构建模式是 unknown ⇒ 走 release 分支
 *
 * `setBuildMode()` 只在 `main.ts` 启动时调，测试进程里没人调 ⇒ `isDevBuild()` 是
 * `null` ⇒ 按 release 处理。**这恰好是要断言的默认安全侧。**
 */
describe("ChatMessage —— 错误详情行（接线）", () => {
  /** 夹具是**事故原文**（#640 真机截图 2026-11-16），不是编的 */
  const REAL_403 =
    "chat completion 流式请求失败: 403 Forbidden new_api_error: token quota is not " +
    "enough, token remain quota: $ 0.020000, need quota: $ 0.067700 (request id: " +
    "202611161257337568190638268d9d7U7d4Wd) (param: ) (code: pre_consume_token_quota_failed)";

  /** 用户不该在界面上看到的后端细节 —— 逐条列，别只断言「等于兜底文案」 */
  const LEAKS = [
    "new_api_error",
    "token remain quota",
    "$ 0.020000",
    "request id",
    "pre_consume_token_quota_failed",
  ];

  const failedTurn = (error: string): AssistantTurn => ({
    kind: "assistant",
    id: "a1",
    status: "error",
    error,
    iters: [],
  });

  it("⚠️⭐ release（默认）：HTML 里一个后端细节都不许有", () => {
    resetBuildModeForTest();
    const out = html(failedTurn(REAL_403));

    for (const leak of LEAKS) {
      expect(out, `release 界面上漏了「${leak}」`).not.toContain(leak);
    }
    // 正向着断言：显示的是 i18n 里那句兜底文案（语言无关，不硬编码中文）
    expect(out).toContain(t().chat.errorUnknown);
  });

  it("dev 构建：原文必须逐字出现（排障全靠它）", () => {
    setBuildMode(true);
    try {
      const out = html(failedTurn(REAL_403));
      // 用标识符断言而不是整串 —— SSR 出来的 HTML 里空白可能被规整
      expect(out).toContain("new_api_error");
      expect(out).toContain("pre_consume_token_quota_failed");
      expect(out).not.toContain(t().chat.errorUnknown);
    } finally {
      resetBuildModeForTest();
    }
  });

  it("失败但没有 error 文本 ⇒ 兜底文案，不是空的红色 ✕", () => {
    resetBuildModeForTest();
    const out = html({ kind: "assistant", id: "a1", status: "error", iters: [] });
    expect(out).toContain(t().chat.errorUnknown);
  });
});
/**
 * ⭐ **消息 footer 的 token 用量 / 估算费用**（#1593，煊 2026-12-22 拍的 A 案）。
 *
 * 口径：`inputTokens` **含**缓存命中（`prompt_tokens` 子集关系）⇒ 写成
 * 「输入 15.2k（缓存 3.1k）」括号从属，不平铺成并列项；`cachedTokens`
 * 不知道就只有「输入 15.2k」（不编 0），`totalUsd` 不知道就不出现 `≈$`。
 */
describe("ChatMessage —— footer usage（#1593 接线）", () => {
  const withUsage = (usage: NonNullable<AssistantTurn["usage"]>): AssistantTurn => ({
    kind: "assistant",
    id: "a1",
    status: "done",
    iters: [{ index: 1, parts: [{ kind: "text", text: "收工。", status: "done" }] }],
    usage,
  });

  it("⭐ 有缓存命中 ⇒ 输入括号里带缓存数（不单列百分比、不平铺成并列项）", () => {
    const out = html(
      withUsage({
        inputTokens: 15200,
        outputTokens: 2400,
        cachedTokens: 3100,
        calls: 2,
        totalUsd: 0.0143,
        priceSource: "fresh",
        priceUpdatedAt: "2026-12-21",
      }),
    );
    expect(out).toContain("输入 15.2k（缓存 3.1k）");
    expect(out).toContain("输出 2.4k");
    expect(out).toContain("≈$0.014");
    // 百分比退到 hover 提示，不单独占位
    expect(out).not.toContain("缓存 20%");
    expect(out).toContain("缓存命中 20%");
    // 顺序：输入 → 输出 → ≈$
    expect(out.indexOf("输入 15.2k")).toBeLessThan(out.indexOf("输出 2.4k"));
    expect(out.indexOf("输出 2.4k")).toBeLessThan(out.indexOf("≈$0.014"));
  });

  it("⭐ cachedTokens 不知道 ⇒ 只有「输入 15.2k」，不出现「缓存」也不编 0", () => {
    const out = html(withUsage({ inputTokens: 15200, outputTokens: 2400, calls: 1 }));
    expect(out).toContain("输入 15.2k");
    expect(out).toContain("输出 2.4k");
    expect(out).not.toContain("缓存");
  });

  it("⭐ totalUsd 不知道（未知模型）⇒ 不出现 ≈$，token 照画", () => {
    const out = html(
      withUsage({ inputTokens: 15200, outputTokens: 2400, cachedTokens: 0, calls: 1 }),
    );
    expect(out).toContain("输入 15.2k（缓存 0）");
    expect(out).toContain("输出 2.4k");
    expect(out).not.toContain("≈$");
  });

  it("没有 usage ⇒ 整个 usage 段不出现", () => {
    const out = html({ kind: "assistant", id: "a2", status: "done", iters: [], elapsedMs: 7000 });
    expect(out).toContain("7秒");
    expect(out).not.toContain("输入 ");
    expect(out).not.toContain("≈$");
  });
});
