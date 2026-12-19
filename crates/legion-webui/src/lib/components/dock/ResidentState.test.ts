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
});
