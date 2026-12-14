import { describe, expect, it } from "vitest";
import {
  billingChars,
  extractSpeech,
  pickSpeech,
  SMART_FULL_LIMIT,
  TTS_MAX_BILLING_CHARS,
} from "./tts-text";

/**
 * 判据对照 issue #1509 的表（docs 在 `tts-text.ts` 文件头）。
 * 每条 `it` 的名字就是被判的那个行为 —— 拆掉实现里对应的分支，它必须变红。
 */
describe("extractSpeech —— 剥记号 + 抽两份文本", () => {
  it("剥掉 md 记号：`**` / `#` / 反引号 都不进朗读文本", () => {
    const { all, highlights } = extractSpeech("## 结论\n\n这一轮**修了 A**。");
    expect(all).toBe("结论\n这一轮修了 A。");
    // ⭐ 整行进重点，不是只抠 strong 内那几个字
    expect(highlights).toBe("这一轮修了 A。");
    expect(all).not.toContain("*");
    expect(all).not.toContain("#");
  });

  it("含 **强调** 的那一整行进 highlights（按 md 行念，不拆碎片）；斜体 / 行内代码不入选", () => {
    const { all, highlights } = extractSpeech("这是 *斜体* 和 `code span`，还有**重点**。");
    expect(all).toBe("这是 斜体 和 code span，还有重点。");
    expect(highlights).toBe("这是 斜体 和 code span，还有重点。");
  });

  it("段内软换行（md 的 `\\n`）各算一行：只念有强调的那一行，同一段的其他行不沾", () => {
    const src = "第一行没重点\n第二行有**重点**在这里\n第三行也没重点";
    const { all, highlights } = extractSpeech(src);
    expect(all).toBe("第一行没重点\n第二行有重点在这里\n第三行也没重点");
    expect(highlights).toBe("第二行有重点在这里");
  });

  it("硬换行（行尾两空格 / `\\`）也是另起一行", () => {
    const { highlights } = extractSpeech("上面一行  \n下面有**重点**");
    expect(highlights).toBe("下面有重点");
  });

  it("同一段里两行都有强调 ⇒ 两行都进（各整行）", () => {
    const { highlights } = extractSpeech("**甲**行\n没重点的行\n**乙**行");
    expect(highlights).toBe("甲行\n乙行");
  });

  it("强调自己跨行（`**甲\\n乙**`）⇒ 它跳过的每一行都进", () => {
    const { highlights } = extractSpeech("开头\n**甲\n乙**\n结尾");
    expect(highlights).toBe("甲\n乙");
  });

  it("不含强调的相邻段落**不**跟着进重点（逐行判，不串行）", () => {
    const { highlights } = extractSpeech("上一段没重点。\n\n本段有**重点**。\n\n下一段也没重点。");
    expect(highlights).toBe("本段有重点。");
  });

  it("标题含强调 ⇒ 整个标题进重点", () => {
    const { highlights } = extractSpeech("## 这一轮**修好了**");
    expect(highlights).toBe("这一轮修好了");
  });

  it("列表项里软换行也逐行：只念含强调的那一行，不问整项", () => {
    const { highlights } = extractSpeech("- 第一项\n- 第二项第一行\n  第二项第二行**有重点**");
    expect(highlights).toBe("第二项第二行有重点");
  });

  it("列表项各自判：只有含强调的那一项入选（整项，不切碎片）", () => {
    const { all, highlights } = extractSpeech("- 第一条\n- 第二条**加粗项**\n- 第三条");
    expect(all).toBe("第一条\n第二条加粗项\n第三条");
    expect(highlights).toBe("第二条加粗项");
  });

  it("强调只在被跳过的 ask 选项里 ⇒ 整段**不**入选（选项是点的不是听的）", () => {
    const { highlights } = extractSpeech("正文。\n\n[**选我**](legion://ask)");
    expect(highlights).toBe("");
  });

  it("callout 整块进 highlights，且 `[!NOTE]` 记号不被念", () => {
    const { all, highlights } = extractSpeech("> [!NOTE]\n> 提醒里**重点**。");
    expect(all).toBe("提醒里重点。");
    expect(highlights).toBe("提醒里重点。");
    expect(all).not.toContain("[!");
    expect(all).not.toContain("NOTE");
  });

  it("callout 里的 strong 不再重复进 highlights（整块已经进了）", () => {
    const { highlights } = extractSpeech("> [!WARNING]\n> A**B**C");
    expect(highlights).toBe("ABC");
  });

  it("代码块不念；块里的 `**not bold**` 也不算重点", () => {
    const { all, highlights } = extractSpeech(
      "先说一句。\n\n```ts\nconst x = **not bold**;\n```\n\n后说一句。",
    );
    expect(all).toBe("先说一句。\n后说一句。");
    expect(highlights).toBe("");
    expect(all).not.toContain("const");
    expect(all).not.toContain("```");
  });

  it("表格不念（连单元格里的 strong 也不算重点）", () => {
    const { all, highlights } = extractSpeech("前文\n\n| 列 | 值 |\n|---|---|\n| a | **b** |\n\n后文");
    expect(all).toBe("前文\n后文");
    expect(highlights).toBe("");
  });

  it("选项 `[文案](legion://ask)` 整条跳过（是点的不是听的）", () => {
    const { all, highlights } = extractSpeech(
      "做完了。\n\n[✅ 让我看 #72](legion://ask) [先放着](legion://ask)",
    );
    expect(all).toBe("做完了。");
    expect(highlights).toBe("");
    expect(all).not.toContain("让我看");
  });

  it("选项大小写不敏感（跟渲染侧 isSafeHref 同一口径）", () => {
    const { all } = extractSpeech("[选我](LEGION://ASK) 尾巴");
    expect(all).toBe("尾巴");
  });

  it("普通链接只念文案、不念 href；图片不念", () => {
    const { all } = extractSpeech("看[这份文档](C:/x/a.md) 和 ![说明](C:/x/a.png) 就好");
    expect(all).toBe("看这份文档 和  就好");
    expect(all).not.toContain("C:/x");
  });

  it("列表（含嵌套）逐项念", () => {
    const { all } = extractSpeech("- 第一条\n- 第二条**加粗项**\n  - 嵌套一");
    expect(all).toBe("第一条\n第二条加粗项\n嵌套一");
  });

  it("分隔线 / 原始 HTML 不念", () => {
    const { all } = extractSpeech("上\n\n---\n\n普通 <b>html</b> 收尾。");
    expect(all).toBe("上\n普通 html 收尾。");
  });

  it("空串 / 只有空白 / 只有代码块 ⇒ all 为空串", () => {
    expect(extractSpeech("").all).toBe("");
    expect(extractSpeech("   \n\n").all).toBe("");
    expect(extractSpeech("```\nx\n```").all).toBe("");
  });

  it("allChars 按码点算、**不含空白**（空白是排版不是字数）", () => {
    expect(extractSpeech("a b\nc").allChars).toBe(3);
    expect(extractSpeech("中文 四字").allChars).toBe(4);
  });
});

describe("billingChars —— 跟后端 media_common::billing_chars 同一口径", () => {
  it("汉字算 2、其它算 1", () => {
    expect(billingChars("你好")).toBe(4);
    expect(billingChars("ab")).toBe(2);
    expect(billingChars("你好ab")).toBe(6);
  });

  it("空串 = 0", () => {
    expect(billingChars("")).toBe(0);
  });
});

describe("pickSpeech —— 三种模式", () => {
  it("manual / auto ⇒ 全文", () => {
    const src = "一句话。**重点**";
    expect(pickSpeech(src, "manual")).toMatchObject({ speak: true, text: "一句话。重点", via: "all" });
    expect(pickSpeech(src, "auto")).toMatchObject({ speak: true, text: "一句话。重点", via: "all" });
  });

  it("smart ≤300 字 ⇒ 全文", () => {
    const src = "字".repeat(SMART_FULL_LIMIT);
    expect(pickSpeech(src, "smart")).toMatchObject({ speak: true, via: "all" });
  });

  it("smart 301 字 ⇒ 只念重点（＝含强调的那一整段）", () => {
    const src = "字".repeat(SMART_FULL_LIMIT) + "\n\n**重点**";
    const r = pickSpeech(src, "smart");
    expect(r).toMatchObject({ speak: true, via: "highlights", text: "重点" });
  });

  it("强调在长段中间 ⇒ 只念含它的那一行（不是整段）", () => {
    const src =
      "字".repeat(SMART_FULL_LIMIT) + "\n\n第一行没重点\n这一行里**重点**在这\n最后一行没重点";
    const r = pickSpeech(src, "smart");
    expect(r).toMatchObject({
      speak: true,
      via: "highlights",
      text: "这一行里重点在这",
    });
  });

  it("smart ＞300 字且零重点 ⇒ 静音（no-highlight）", () => {
    const r = pickSpeech("字".repeat(SMART_FULL_LIMIT + 1), "smart");
    expect(r).toMatchObject({ speak: false, reason: "no-highlight" });
  });

  it("smart ＞300 字，重点 = 含强调的行 + callout", () => {
    const src = "字".repeat(SMART_FULL_LIMIT) + "\n\n正文里**强调**\n\n> [!TIP]\n> 一句提醒";
    expect(pickSpeech(src, "smart")).toMatchObject({
      speak: true,
      via: "highlights",
      text: "正文里强调\n一句提醒",
    });
  });

  it("空消息 ⇒ 静音（empty）", () => {
    expect(pickSpeech("", "auto")).toMatchObject({ speak: false, reason: "empty" });
    expect(pickSpeech("```\ncode\n```", "smart")).toMatchObject({ speak: false, reason: "empty" });
  });

  it(`超过 ${TTS_MAX_BILLING_CHARS} 计费字符 ⇒ 不念（too-long）`, () => {
    // 汉字算 2 ⇒ 5001 个汉字 = 10002 计费字符
    const src = "字".repeat(TTS_MAX_BILLING_CHARS / 2 + 1);
    const r = pickSpeech(src, "auto");
    expect(r).toMatchObject({ speak: false, reason: "too-long" });
    if (!r.speak) expect(r.billingChars).toBeGreaterThan(TTS_MAX_BILLING_CHARS);
  });

  it("刚好在上限内 ⇒ 照念", () => {
    const src = "字".repeat(TTS_MAX_BILLING_CHARS / 2);
    const r = pickSpeech(src, "auto");
    expect(r).toMatchObject({ speak: true });
    if (r.speak) expect(r.billingChars).toBe(TTS_MAX_BILLING_CHARS);
  });

  it("billingChars 跟着选中的那份文本走（smart 只算重点，不算全文）", () => {
    const src = "字".repeat(TTS_MAX_BILLING_CHARS / 2 + 1) + "\n\n**嗯**";
    const r = pickSpeech(src, "smart");
    expect(r).toMatchObject({ speak: true, via: "highlights", text: "嗯" });
  });
});
