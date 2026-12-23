/**
 * ⭐ 侧栏底部的隐私判据（2026-12-23 煊）：**不再显示账号名 / 手机号 / 邮箱**。
 *
 * 这是需求本身，不是样式偏好 —— 写一条源码级守卫，防止有人以后顺手把
 * `account.info.name` 塞回侧栏。同 `todo/me-label.test.ts` 的手法。
 */
import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；本仓库没装 @types/node）
import { readFileSync } from "node:fs";

const app = readFileSync(new URL("../../App.svelte", import.meta.url), "utf8");

/** 剥掉注释（注释里会提到 account.info.name 的来历） */
function stripComments(src: string): string {
  return src.replace(/<!--[\s\S]*?-->/g, "").replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, "");
}

describe("侧栏底部 —— 不露账号（隐私）", () => {
  const code = stripComments(app);

  it("App.svelte 不再读 account.info.name / email", () => {
    expect(code).not.toContain("account.info.name");
    expect(code).not.toContain("account.info.email");
  });

  it("Sidebar.Footer 里用的是 UsageSummary（用量摘要），不是账号条目", () => {
    const start = code.indexOf("<Sidebar.Footer>");
    const end = code.indexOf("</Sidebar.Footer>", start);
    expect(start).toBeGreaterThan(-1);
    expect(end).toBeGreaterThan(start);
    const footer = code.slice(start, end);
    expect(footer).toContain("<UsageSummary stats={usage.stats} />");
    expect(footer).not.toContain("account.info");
  });

  it("图标是柱状图（首字母头像删掉了）", () => {
    expect(code).toContain("<ChartNoAxesColumn");
  });

  it("Order: App 调了 usage.load()（不是只声明不拉）", () => {
    expect(code).toMatch(/void\s+usage\.load\(\)/);
  });
});
