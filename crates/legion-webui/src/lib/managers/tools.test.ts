import { describe, expect, it } from "vitest";
import { toolSummary } from "./tools";

/**
 * `toolSummary` 是纯函数 —— 一条数据、两种呈现：
 * agent 拿 `description` 全文，人看这里的摘要。
 */
describe("toolSummary（tool 说明书的界面摘要）", () => {
  it("短描述原样返回", () => {
    const d = "读取或切换 legion 界面的主题模式（auto / light / dark）。";
    expect(toolSummary(d)).toBe(d);
  });

  it("只取第一段，后面的小节丢掉", () => {
    // ⚠️ 这是实测形状：`legion_show` 的 description 带 `##` 小节
    const d = [
      "把一份文档展示给用户看（PDF / markdown / HTML 报告）。",
      "",
      "⚠️ 这个工具是给用户看的，不是给你自己读的。",
      "",
      "## ⚠️ 一律开副本",
      "`editing` 是副本路径。",
    ].join("\n");

    const got = toolSummary(d);
    expect(got).toBe("把一份文档展示给用户看（PDF / markdown / HTML 报告）。");
    expect(got).not.toContain("##");
    expect(got).not.toContain("一律开副本");
  });

  it("抹掉 markdown 标记（标题 / 粗体 / 行内代码 / 引用）", () => {
    const d = "### 平台工具\n**重要**：用 `editing` 那份。";
    expect(toolSummary(d)).toBe("平台工具 重要：用 editing 那份。");
  });

  it("段内换行并成一行（不把一句话拆成两段显示）", () => {
    const d = "第一行\n第二行\n第三行";
    expect(toolSummary(d)).toBe("第一行 第二行 第三行");
  });

  it("超长时在句末截断并加省略号", () => {
    const d = "这是一句很长的说明。".repeat(20);
    const got = toolSummary(d, 40);
    expect(got.length).toBeLessThanOrEqual(41); // 40 + 省略号
    expect(got.endsWith("…")).toBe(true);
    // 在句号处断（不是在字中间硬切）
    expect(got.endsWith("。…")).toBe(true);
  });

  it("没有合适断句点时硬切，也要加省略号", () => {
    const d = "a".repeat(200);
    const got = toolSummary(d, 50);
    expect(got.length).toBe(51);
    expect(got.endsWith("…")).toBe(true);
  });

  it("空描述不炸", () => {
    expect(toolSummary("")).toBe("");
    expect(toolSummary("   ")).toBe("");
  });
});
