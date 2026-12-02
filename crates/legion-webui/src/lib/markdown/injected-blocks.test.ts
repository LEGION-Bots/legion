/**
 * 注入上下文块的出口剥壳（issue #1318）。
 *
 * 这一组测试守的是**四条验收判据**（issue 正文里列的）＋ 现场复现：
 *
 * | 判据 | 用例 |
 * |---|---|
 * | 能挡住 | `现场形状` / `闭合块` |
 * | 破坏验证（关掉那一步必须红） | `关掉剥壳的对照组` |
 * | 不误伤（行内提及 / 围栏 / 缩进） | 三组 `不误伤` |
 * | 不丢内容（字数 + 逐字一致） | `不丢内容` |
 *
 * ⚠️ 「能挡住」这条**同时**断言了两件事：块正文不在输出里、**而且**转义后的
 *    字面量 `<memory_experience>` 也不在。只断言前者会漏掉「换成别的东西显示」
 *    的实现错误（比如变成 `&lt;memory_experience&gt;` 裸文字）。
 */
import { afterEach, describe, expect, it } from "vitest";
import { applyLocaleChoice, LOCALE_SYSTEM } from "$lib/i18n/index.svelte";
import { collapseInjectedBlocks } from "./injected-blocks";
import { renderBubbleMarkdown } from "./render-bubble";

/**
 * ⚠️ i18n 的当前语言是**模块级** state，用例之间会串（同
 *    `AppearanceSection.test.ts` 的 afterEach）。默认兜底是 `zh`，
 *    所以下面那些断言中文文案的用例在「没写过语言」时本来就是 zh ——
 *    但切过 en 的那条必须把它拨回去，否则后面全是连坐红。
 */
afterEach(() => {
  applyLocaleChoice(LOCALE_SYSTEM, "zh-CN");
});

/** 把 `escapeHtml` 的产物还原（测试用，只覆盖那四个实体）。 */
function unescapeHtml(s: string): string {
  return s.replace(/&(amp|lt|gt|quot);/g, (_, e: string) => {
    if (e === "amp") return "&";
    if (e === "lt") return "<";
    if (e === "gt") return ">";
    return '"';
  });
}

/** 从渲染结果里取所有折叠条的「pre 原文」和「summary 文案」。 */
function detailsOf(html: string): { summary: string; body: string }[] {
  const out: { summary: string; body: string }[] = [];
  const re = /<details class="md-injected"[^>]*><summary>([\s\S]*?)<\/summary><pre>([\s\S]*?)<\/pre><\/details>/g;
  for (const m of html.matchAll(re)) {
    out.push({ summary: m[1], body: m[2] });
  }
  return out;
}

/**
 * 去掉所有折叠条之后剩下的 HTML —— 也就是**用户第一眼看到的正文区**。
 *
 * ⚠️ 为什么「能挡住」不能简单地写成 `expect(html).not.toContain(块正文)`：
 *    issue 的两条验收判据（① 输的 HTML 里不含块正文 ② 展开后逐字一致）
 *    **互相矛盾** —— 纯渲染层要做到「展开后逐字一致」，正文就必须还在
 *    HTML 里（在 `<details>` 那个默认收起的分支里）。
 *
 *    我按 ② 做（作者的意图写得很清楚：「默认折叠不删除，信息不丢」），
 *    所以 ① 的正确形式是「**正文区**不含块正文」。这两件事必须分开写，
 *    不然下一个人会拿 `not.toContain` 把展开功能给删了。
 */
function outsideDetails(html: string): string {
  return html.replace(
    /<details class="md-injected"[\s\S]*?<\/details>/g,
    "",
  );
}

/**
 * 现场形状 —— 照 `chat_turn.seq=2748`（er，2026-12-01）的结构：
 * 汇报 → 未闭合的 `<memory_experience>`（块内又跳回汇报正文）→ 未闭合的 `<memory_recall>`。
 *
 * ⚠️ 两块**都没有闭合标签**，这是现场最反直觉的一点（「整段复制」会连闭合标签一起抄）。
 */
const LEAK = [
  "本轮汇报：三件事做完，账也核过了。",
  "",
  "<memory_experience>",
  "## 经历",
  "共 4369 条 REM 记录。以下是你最近的经历：",
  "2026年11月30日 10:50：PR #1256 合进了 main。",
  "这件事只能选一种语言，这个由 user 决定。",
  "<memory_recall>",
  "态势：库里有 4369 条记忆，共 1010 条命中。",
  "（想了解某条的**前因后果**，用 `read_memory` 传它的 id。）",
].join("\n");

describe("判据 1：能挡住（现场形状）", () => {
  it("整块正文不在正文区，换成折叠条", () => {
    const html = renderBubbleMarkdown(LEAK);
    const visible = outsideDetails(html);

    expect(html).toContain("md-injected");
    // 正文区一个字都不在（原文仍在 details 里 —— 见 `outsideDetails` 的注释）
    expect(visible).not.toContain("共 4369 条 REM 记录");
    expect(visible).not.toContain("PR #1256 合进了 main");
    expect(visible).not.toContain("态势：库里有");
    // 转义后的字面量也不在（「换个形式显示」同样是漏）
    expect(visible).not.toContain("&lt;memory_experience&gt;");
    expect(visible).not.toContain("&lt;memory_recall&gt;");
    // 块外的真汇报还在
    expect(visible).toContain("本轮汇报：三件事做完");
  });

  it("⭐ 两个块 → 两个折叠条，标签各归各的", () => {
    const html = renderBubbleMarkdown(LEAK);
    const details = detailsOf(html);
    expect(details).toHaveLength(2);
    expect(html).toContain('data-injected-block="memory_experience"');
    expect(html).toContain('data-injected-block="memory_recall"');
  });

  it("⭐ 占位不残留（一旦残留就是一行裸 div 露在气泡里）", () => {
    const html = renderBubbleMarkdown(LEAK);
    expect(html).not.toContain("data-injected-collapsed");
  });

  it("闭合块（正常 turn 的形状）也认", () => {
    const src = [
      "汇报一句话。",
      "",
      "<memory_recall>",
      "态势：库里有 3 条。",
      "</memory_recall>",
      "",
      "汇报的第二段。",
    ].join("\n");

    const html = renderBubbleMarkdown(src);
    expect(detailsOf(html)).toHaveLength(1);
    expect(outsideDetails(html)).not.toContain("态势：库里有 3 条");
    expect(html).toContain("汇报一句话");
    expect(html).toContain("汇报的第二段");
  });

  it("⭐ 嵌套（<memory_hint> 包在 <memory_recall> 里）不被切成两截", () => {
    const src = [
      "<memory_recall>",
      "<memory_hint>",
      "（这条**不是**记忆内容，是关于记忆库的提示）",
      "</memory_hint>",
      "</memory_recall>",
    ].join("\n");

    const html = renderBubbleMarkdown(src);
    // 一个块，不是两个：hint 的签名不该把 recall 切断
    expect(detailsOf(html)).toHaveLength(1);
    expect(outsideDetails(html)).not.toContain("这条**不是**记忆内容");
  });
});

describe("破坏验证：关掉剥壳，上面的判据必须红", () => {
  /**
   * ⚠️ 这条是**对照组**，不是「另一个功能」。
   *
   * 它证明「挡住」这件事是剥壳那一步干的 —— 不是 marked 的转义、不是
   * `{@html}` 的什么行为碰巧做到的。把 `collapseInjected: false` 传下去，
   * 同一个输入必须把正文露出来。
   */
  it("collapseInjected: false ⇒ 同样输入，块正文可见", () => {
    const html = renderBubbleMarkdown(LEAK, { collapseInjected: false });
    expect(html).toContain("共 4369 条 REM 记录");
    expect(html).toContain("态势：库里有");
    expect(html).not.toContain("md-injected");
  });
});

describe("判据 3：不误伤", () => {
  it("行内提及 —— 标签在句子中间，不折", () => {
    const html = renderBubbleMarkdown(
      "我查了 `<memory_experience>` 这个标签，它是 tail 里的记忆块。",
    );
    expect(html).not.toContain("md-injected");
    expect(html).toContain("&lt;memory_experience&gt;");
  });

  it("⭐ 行内提及但独占一行、后面还跟着字 —— 不折（不是块形态）", () => {
    const html = renderBubbleMarkdown("<memory_recall> 这个标签是什么意思？");
    expect(html).not.toContain("md-injected");
    expect(html).toContain("&lt;memory_recall&gt;");
  });

  it("围栏（```）里引用一段注入原文 —— 不折，它是正常写作", () => {
    const src = [
      "报告里我引用一下原文：",
      "",
      "```text",
      "<memory_experience>",
      "## 经历",
      "共 4369 条 REM 记录。",
      "```",
      "",
      "以上是现场。",
    ].join("\n");

    const html = renderBubbleMarkdown(src);
    expect(html).not.toContain("md-injected");
    // 代码块里的内容仍然被转义成可见文字（不是消失，也不是变元素）
    expect(html).toContain("&lt;memory_experience&gt;");
    expect(html).toContain("共 4369 条 REM 记录");
  });

  it("波浪号围栏（~~~）也一样", () => {
    const src = [
      "~~~md",
      "<memory_experience>",
      "## 经历",
      "共 1 条。",
      "~~~",
    ].join("\n");
    expect(renderBubbleMarkdown(src)).not.toContain("md-injected");
  });

  it("缩进（四空格代码块 / 列表里的引用）不算块签名", () => {
    const src = ["    <memory_experience>", "    ## 经历", "    共 1 条。"].join("\n");
    expect(renderBubbleMarkdown(src)).not.toContain("md-injected");
  });

  it("普通正文完全不受影响", () => {
    const html = renderBubbleMarkdown("**粗** 和 `code` 和 [链接](https://a.com)");
    expect(html).not.toContain("md-injected");
    expect(html).toContain("<strong>粗</strong>");
  });
});

describe("判据 4：不丢内容", () => {
  it("⭐ 展开后与原文逐字一致，字数与内容自洽", () => {
    const html = renderBubbleMarkdown(LEAK);
    const [first] = detailsOf(html);
    expect(first).toBeDefined();

    const body = unescapeHtml(first.body);
    // 逐字：块的原文 = 从签名行到下一个签名之前
    const expected = [
      "<memory_experience>",
      "## 经历",
      "共 4369 条 REM 记录。以下是你最近的经历：",
      "2026年11月30日 10:50：PR #1256 合进了 main。",
      "这件事只能选一种语言，这个由 user 决定。",
    ].join("\n");
    expect(body).toBe(expected);

    // 摘要里的字数 == 展开内容的长度（不是另算一份）
    expect(first.summary).toContain(`记忆注入 ${expected.length} 字`);
  });

  it("摘要带标签名，用户知道被收起的是哪一块", () => {
    const html = renderBubbleMarkdown(LEAK);
    const [first] = detailsOf(html);
    expect(first.summary).toContain("memory_experience");
  });

  it("内容里有 `</pre>` / 尖括号也不会破坏元素边界", () => {
    const src = ["<memory_experience>", "## 经历", "这里写了 </pre><script>x</script>", "</memory_experience>"].join(
      "\n",
    );
    const html = renderBubbleMarkdown(src);
    const [first] = detailsOf(html);
    expect(first).toBeDefined();
    expect(unescapeHtml(first.body)).toContain("</pre><script>x</script>");
    expect(html).not.toContain("<script>");
  });
});

describe("安全：闸 1 没有被这条改动软化", () => {
  it("⭐ 正文自己伪造占位 → 仍是转义后的文字，不是元素", () => {
    const html = renderBubbleMarkdown('看这个 <div data-injected-collapsed="0"></div> 占位');
    expect(html).not.toContain('data-injected-collapsed="0"></div>');
    expect(html).toContain("&lt;div data-injected-collapsed=");
  });

  it("⭐ 下标越界不认（伪造下标 7 但没有第 7 块）", () => {
    const html = renderBubbleMarkdown(
      ["<memory_experience>", "## 经历", "x", '<div data-injected-collapsed="7"></div>'].join("\n"),
    );
    // 真块被折了（1 个），伪造的那个仍是文字
    expect(detailsOf(html)).toHaveLength(1);
    expect(html).toContain("&lt;div data-injected-collapsed=");
  });
});

describe("纯函数层（collapseInjectedBlocks）", () => {
  it("没命中 ⇒ 原样返回，blocks 为空", () => {
    const src = "普通正文\n\n<memory_experience> 行内提及";
    const r = collapseInjectedBlocks(src);
    expect(r.src).toBe(src);
    expect(r.blocks).toHaveLength(0);
  });

  it("未闭合 ⇒ 吞到下一个签名之前（现场形状）", () => {
    const r = collapseInjectedBlocks(LEAK);
    expect(r.blocks).toHaveLength(2);
    expect(r.blocks[0].tag).toBe("memory_experience");
    expect(r.blocks[0].text).not.toContain("<memory_recall>");
    expect(r.blocks[1].tag).toBe("memory_recall");
    expect(r.blocks[1].text).toContain("（想了解某条的");
  });

  it("未闭合且没有下一个签名 ⇒ 吞到文末", () => {
    const r = collapseInjectedBlocks("<memory_hint>\n提示正文");
    expect(r.blocks).toHaveLength(1);
    expect(r.blocks[0].text).toBe("<memory_hint>\n提示正文");
  });

  it("占位前后各有一行空行（marked 的 html block 会吞邻行）", () => {
    const r = collapseInjectedBlocks(
      "正文A\n<memory_experience>\n## 经历\n块正文\n</memory_experience>\n正文C",
    );
    expect(r.blocks).toHaveLength(1);
    expect(r.src).toContain("\n\n<div data-injected-collapsed=\"0\"></div>\n\n");
    // 块外的两段都还在，且没被吞进块里
    expect(r.src).toContain("正文A");
    expect(r.src).toContain("正文C");
    expect(r.blocks[0].text).not.toContain("正文C");
  });
});

/**
 * 摘要文案走 i18n，不是写死在渲染器里（CI 的 `check:i18n` 逮到过一次，#1332）。
 *
 * ⚠️ 这条不是为了「中文好看」—— 它验的是**接线**：摘要真的从
 *    `t().chat.injectedCollapsed` 取，而不是在 `injected-blocks.ts` 里拼。
 *    只断言中文的话，**当初红的那版（写死中文）也能过** —— 那就是自证式断言。
 */
describe("判据 5：摘要文案走 i18n", () => {
  it("⭐ 切到 en，同一次渲染的摘要跟着变英文", () => {
    expect(detailsOf(renderBubbleMarkdown(LEAK))[0].summary).toContain("已收起");

    applyLocaleChoice("en", "en-US");
    const en = detailsOf(renderBubbleMarkdown(LEAK))[0].summary;
    expect(en).toContain("Collapsed");
    expect(en).not.toContain("已收起");
  });
});
