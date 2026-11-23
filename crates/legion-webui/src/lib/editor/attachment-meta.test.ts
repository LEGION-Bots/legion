/**
 * 附件卡的类型判定（`cardExtOf`）。
 *
 * ⚠️ 这层的判据是「**用户看得见什么**」：40px 方块里的图标、副标题里的 `MD` 徽章。
 * 不是「函数的返回值对不对」—— 返回值只是手段。
 */

import { describe, expect, it } from "vitest";
import { baseName, cardExtOf, extOf } from "./attachment-meta";

describe("cardExtOf —— 显示名与真实文件各管各的", () => {
  /**
   * ⭐⭐ **主验收：技能卡必须有 `MD` 徽章。**
   *
   * 真机形状（#4 阶段 3）：`insertAttachment({ name: "verify-discipline",
   * href: "C:\\...\\skills\\verify-discipline\\SKILL.md" })`。
   * 显示名是技能名（没有扩展名），真实文件是 `.md`。
   *
   * 旧写法 `extOf(name || href)` 在这里返回 `""` ⇒ 通用图标 + 徽章被静默清空
   * （`[ext ? ext.toUpperCase() : ""]` 那个三元直接给空串）。
   */
  it("技能卡（name 无扩展名 + href 是 SKILL.md）⇒ md", () => {
    expect(
      cardExtOf("verify-discipline", "C:\\Users\\x\\.legion\\skills\\verify-discipline\\SKILL.md")
    ).toBe("md");
  });

  /** 用户重命名过附件：显示名 `季度报告`，真实文件 `.pdf`。 */
  it("重命名过的附件（显示名无扩展名）⇒ 回落路径的 pdf", () => {
    expect(cardExtOf("季度报告", "/home/x/report.pdf")).toBe("pdf");
  });

  /** 正常路径：显示名自己带扩展名 —— 用它的，别去翻 href（可能指向别处）。 */
  it("显示名自带扩展名 ⇒ 用它，不看 href", () => {
    expect(cardExtOf("a.pdf", "/tmp/unrelated.md")).toBe("pdf");
  });

  /** 大小写 / 点号都归一成小写无点 —— 徽章和配色表都按这个查。 */
  it("扩展名归一成小写", () => {
    expect(cardExtOf("REPORT.PDF", "")).toBe("pdf");
    expect(cardExtOf("x", "Y.MD")).toBe("md");
  });

  /** 两边都没有扩展名 ⇒ 空串（调用方会退到通用图标，这是有意的）。 */
  it("两边都没扩展名 ⇒ 空串", () => {
    expect(cardExtOf("agent-data-mcp", "C:\\x\\agent-data-mcp")).toBe("");
    expect(cardExtOf(undefined, undefined)).toBe("");
    expect(cardExtOf("", "")).toBe("");
  });

  /**
   * ⚠️ `extOf` 的既有约定：**隐藏文件名不算扩展名**。
   *
   * `.gitignore` 的 `lastIndexOf(".")` 是 0，`i > 0` 拦住了 ⇒ 空串。
   * `cardExtOf` 不能把这个约定吃掉（否则 `.env` 会显示成 `ENV` 徽章）。
   */
  it("点开头的隐藏文件名不算扩展名", () => {
    expect(extOf(".gitignore")).toBe("");
    expect(cardExtOf(".gitignore", "")).toBe("");
    // 但可以回落 href
    expect(cardExtOf(".gitignore", "/x/y.md")).toBe("md");
  });

  /** 路径里带点的目录名不能被当成文件扩展名。 */
  it("带点的目录名不误判", () => {
    expect(cardExtOf("", "/home/v1.2/report")).toBe("");
    expect(baseName("/home/v1.2/report")).toBe("report");
  });
});

describe("cardExtOf 的反向护栏", () => {
  /**
   * ⚠️ 如果谁把它改回 `extOf(name || href)`，上面第一条会红。
   *
   * 这里显式把这个「错答案」写出来钉住 —— 免得将来有人「简化」回去时
   * 以为两种写法等价（它们在技能卡这个形状上不等价）。
   */
  it("`extOf(name || href)` 在技能卡的形状下是错的", () => {
    const name = "verify-discipline";
    const href = "C:\\x\\SKILL.md";
    const wrong = extOf(name || href); // ← 旧写法
    expect(wrong).toBe("");
    expect(cardExtOf(name, href)).toBe("md");
    expect(cardExtOf(name, href)).not.toBe(wrong);
  });
});
