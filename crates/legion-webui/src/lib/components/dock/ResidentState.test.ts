/**
 * ⭐ MCP App 住户的**宿主状态页**（loading / empty / error）—— #1627。
 *
 * 为什么值得单独测：DockResident 里 `empty` / `error` 那两支在 SSR 里**走不到**
 * （`$effect` 不跑 ⇒ 模块级 runtimes 的状态永远是 `idle` ⇒ 只会画 loading）——
 * 把状态页拆成这个纯 props 组件，三支才都能被渲染断言到。
 */

import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import { t } from "$lib/i18n/index.svelte";
import ResidentState from "./ResidentState.svelte";

const html = (props: Record<string, unknown>) =>
  render(ResidentState, { props: props as never }).body;

describe("ResidentState —— 住户的宿主状态页（#1627）", () => {
  it("loading：大 spinner + 「正在加载 <name>…」+ role=status", () => {
    const out = html({ phase: "loading", name: "Excalidraw" });
    expect(out).toContain('data-testid="dock-resident-loading"');
    expect(out).toContain(t().dock.appLoading("Excalidraw"));
    expect(out).toContain("rst-spinner");
    expect(out).toContain('role="status"');
    // 负向：loading 不该出现空态 / 错误的东西
    expect(out).not.toContain(t().dock.appEmptyTitle("Excalidraw"));
    expect(out).not.toContain("rst-badge-danger");
  });

  it("empty：图标位（无 icon ⇒ 退回首字 badge）+ 标题 + 「让伙伴调一次 <tool>」", () => {
    const out = html({ phase: "empty", name: "Excalidraw", badge: "E", tool: "create_view" });
    expect(out).toContain('data-testid="dock-resident-empty"');
    expect(out).toContain(t().dock.appEmptyTitle("Excalidraw"));
    expect(out).toContain(t().dock.appEmptyDetail("create_view"));
    // 首字角标：MCP app 没有图标时的降级（不能画个空方块）
    expect(out).toContain("rst-glyph");
    expect(out).toContain(">E<");
    // 负向：空态不是 loading（没有转圈）
    expect(out).not.toContain("rst-spinner");
  });

  it("⭐ empty：有 iconUrl 时画图片图标（带 no-referrer），不画首字 badge 也不编占位", () => {
    const out = html({
      phase: "empty",
      name: "Excalidraw",
      badge: "E",
      iconUrl: "https://example.test/icon.png",
      tool: "create_view",
    });
    expect(out).toMatch(/class="rst-img\b/);
    expect(out).toContain('src="https://example.test/icon.png"');
    expect(out).toContain('referrerpolicy="no-referrer"');
    expect(out).not.toContain("rst-glyph");
  });

  it("⭐ 标题 / 说明里的 app 名与 tool 都是真的（不是写死的 Excalidraw）", () => {
    const out = html({ phase: "empty", name: "别的白板", badge: "别", tool: "draw_thing" });
    expect(out).toContain(t().dock.appEmptyTitle("别的白板"));
    expect(out).toContain(t().dock.appEmptyDetail("draw_thing"));
    expect(out).not.toContain("Excalidraw");
    expect(out).not.toContain("create_view");
  });

  it("error：danger 圆徽 + 人话标题 + **原话**（不吞细节）", () => {
    const raw = "MCP error -32602: Input validation error: elements …";
    const out = html({ phase: "error", name: "Excalidraw", message: raw });
    expect(out).toContain('data-testid="dock-resident-error"');
    expect(out).toContain(t().dock.appErrorTitle("Excalidraw"));
    expect(out).toContain("rst-badge-danger");
    expect(out).toContain(raw);
    expect(out).toContain('role="alert"');
    // 负向：不是 loading
    expect(out).not.toContain("rst-spinner");
  });

  it("⭐ 「帮帮我」按钮：empty / error 有 onHelp 才画，文案是 t().dock.appHelp（#1659）", () => {
    const onHelp = () => {};
    const empty = html({ phase: "empty", name: "Excalidraw", tool: "create_view", onHelp });
    const error = html({ phase: "error", name: "Excalidraw", message: "boom", onHelp });
    for (const out of [empty, error]) {
      expect(out).toContain('data-testid="dock-resident-help"');
      expect(out).toContain(t().dock.appHelp);
      // 是一个真 <button>（键盘 / 无障碍）—— 不是 div 装样子
      expect(out).toMatch(/<button[^>]*data-testid="dock-resident-help"/);
    }
  });

  it("⚠️ loading 态不画「帮帮我」—— 还不知道发生了什么，没有可转给伙伴的事", () => {
    const out = html({ phase: "loading", name: "Excalidraw", onHelp: () => {} });
    expect(out).not.toContain("dock-resident-help");
    expect(out).not.toContain(t().dock.appHelp);
  });

  it("不给 onHelp ⇒ 不画按钮（只读渲染 / 未接线时不凭空多一个点不动的钮）", () => {
    const out = html({ phase: "empty", name: "Excalidraw", tool: "create_view" });
    expect(out).not.toContain("dock-resident-help");
  });

  it("⭐ 错误页的「重试」：给 onRetry 才画（文案 appRetry）+ 脚注（2026-12-29）", () => {
    const out = html({
      phase: "error",
      name: "README.md",
      message: "文件读写失败：系统找不到指定的文件。 (os error 2)",
      onRetry: () => {},
      retryHint: "重试还是不行：文件可能已经被移走",
    });
    expect(out).toContain('data-testid="dock-resident-retry"');
    expect(out).toContain(t().dock.appRetry);
    // 是一个真 <button>（键盘 / 无障碍）—— 不是 div 装样子
    expect(out).toMatch(/<button[^>]*data-testid="dock-resident-retry"/);
    // 标题是「<name> 没能打开」+ 原话（不吞细节）
    expect(out).toContain(t().dock.appErrorTitle("README.md"));
    expect(out).toContain("文件读写失败：系统找不到指定的文件。 (os error 2)");
    expect(out).toContain("rst-foot");
    expect(out).toContain("重试还是不行：文件可能已经被移走");
  });

  it("⚠️ 不给 onRetry ⇒ 不画重试按钮（MCP app 走「帮帮我」，不凭空多一个钮）", () => {
    const out = html({ phase: "error", name: "Excalidraw", message: "boom" });
    expect(out).not.toContain("dock-resident-retry");
    expect(out).not.toContain(t().dock.appRetry);
  });

  it("⚠️ 只有错误态画重试（loading / 空态不画），脚注也不画", () => {
    for (const phase of ["loading", "empty"] as const) {
      const out = html({
        phase,
        name: "x",
        tool: "t",
        onRetry: () => {},
        retryHint: "又不行了",
      });
      expect(out, `${phase} 不该画重试`).not.toContain("dock-resident-retry");
      expect(out, `${phase} 不该画脚注`).not.toContain("又不行了");
    }
  });

  it("⚠️ 给了 onRetry 但没给 retryHint ⇒ 只画按钮，不凭空造脚注", () => {
    const out = html({ phase: "error", name: "x", message: "boom", onRetry: () => {} });
    expect(out).toContain('data-testid="dock-resident-retry"');
    expect(out).not.toContain("rst-foot");
  });
});
