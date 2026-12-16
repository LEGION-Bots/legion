/**
 * 设置 · 开源许可 —— SSR 初态断言（#1587）。
 *
 * ⚠️ 这里只能测到**挂载前**的那一帧（`onMount` 在 SSR 里不跑）：
 * 证明「点开之前不读 / 不渲染正文」—— 1 MB 的 md 不许在首屏同步渲染。
 *
 * 读到了 / 读不到两条路靠快通道（真浏览器 + mock 的 `__MOCK_CONFIG__.notices`）
 * 和真包验；这里不断言它们。
 */
import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import LicensesSection from "./LicensesSection.svelte";

describe("开源许可节 —— 初态", () => {
  it("渲染出 section 容器 + 「正在读取」占位", () => {
    const h = render(LicensesSection).body;
    expect(h).toContain('data-testid="licenses-section"');
    expect(h).toContain('data-testid="licenses-loading"');
  });

  it("⭐ 挂载前不渲染正文（1 MB 的 md 只在点开这一节之后才读）", () => {
    const h = render(LicensesSection).body;
    expect(h).not.toContain('data-testid="licenses-card"');
    expect(h).not.toContain('data-testid="licenses-error"');
  });
});
