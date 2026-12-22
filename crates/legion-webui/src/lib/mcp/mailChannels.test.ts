import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 dock.test.ts）
import { readFileSync } from "node:fs";

import { MAIL_CHANNEL_TOOLS, isMailChannel, mailChannelsOf } from "./mailChannels";

type View = Parameters<typeof mailChannelsOf>[0][number];

/** 造一条最小的 view —— 只填这两个函数真的会看的字段 */
function v(id: string, over: Partial<Record<string, unknown>> = {}): View {
  return {
    id,
    name: id,
    owner: "xiaoyue",
    enabled: true,
    status: "ready",
    tools: MAIL_CHANNEL_TOOLS.map((name) => ({ name })),
    uiResources: [],
    cost: null,
    configPresent: true,
    endpoint: "https://x/mcp",
    ...over,
  } as unknown as View;
}

describe("isMailChannel", () => {
  it("三个工具都在 + ready ⇒ 是通道", () => {
    expect(isMailChannel(v("xiaoyue.telegram"))).toBe(true);
  });

  it("缺一个工具（mail_send）就不是 —— 契约要三个都在", () => {
    const s = v("xiaoyue.telegram", {
      tools: [{ name: "mail_status" }, { name: "mail_poll" }],
    });
    expect(isMailChannel(s)).toBe(false);
  });

  it("`mail_identity` 可缺（规范里可选）", () => {
    const s = v("xiaoyue.telegram", {
      tools: [{ name: "mail_status" }, { name: "mail_poll" }, { name: "mail_send" }],
    });
    expect(isMailChannel(s)).toBe(true);
  });

  it("⚠️ 三个工具都在但 status 是 failed ⇒ 不是（tools 可能是上次留下的旧数组）", () => {
    expect(isMailChannel(v("xiaoyue.telegram", { status: "failed" }))).toBe(false);
    expect(isMailChannel(v("xiaoyue.telegram", { status: "stopped" }))).toBe(false);
  });

  it("没起来（tools 空数组）就不是", () => {
    expect(isMailChannel(v("xiaoyue.telegram", { tools: [] }))).toBe(false);
  });
});

describe("mailChannelsOf —— 伙伴「通信」tab 列哪几行", () => {
  it("只列这个伙伴自己的（owner === agentId）", () => {
    const got = mailChannelsOf(
      [
        v("xiaoyue.telegram"),
        v("ade.telegram", { owner: "ade" }),
      ],
      "xiaoyue",
    );
    expect(got.map((s) => s.id)).toEqual(["xiaoyue.telegram"]);
  });

  it("公共装（owner 没有）不列 —— 装配层 v1 本来就拒", () => {
    const got = mailChannelsOf([v("telegram", { owner: undefined })], "xiaoyue");
    expect(got).toEqual([]);
  });

  it("人关掉的（enabled: false）不列", () => {
    const got = mailChannelsOf([v("xiaoyue.telegram", { enabled: false })], "xiaoyue");
    expect(got).toEqual([]);
  });

  it("configPresent: false（只在内存里的幽灵条目）不列", () => {
    const got = mailChannelsOf([v("xiaoyue.telegram", { configPresent: false })], "xiaoyue");
    expect(got).toEqual([]);
  });

  it("工具有但不是通道（没有那个三个名字）不列", () => {
    const got = mailChannelsOf(
      [v("xiaoyue.gitea", { tools: [{ name: "search_repos" }, { name: "get_file" }] })],
      "xiaoyue",
    );
    expect(got).toEqual([]);
  });

  it("保持后端给的顺序（不重排 —— 列表不该在起停之间跳）", () => {
    const got = mailChannelsOf(
      [v("xiaoyue.b"), v("xiaoyue.a"), v("xiaoyue.c")],
      "xiaoyue",
    );
    expect(got.map((s) => s.id)).toEqual(["xiaoyue.b", "xiaoyue.a", "xiaoyue.c"]);
  });

  it("空列表不崩", () => {
    expect(mailChannelsOf([], "xiaoyue")).toEqual([]);
  });
});

/* ══════════════════════════════════════════════════════════
   ⭐ 接线断言（#1229 ④：伙伴「通信」tab 的「设置」要通到 MCP 的编辑对话框）
   ══════════════════════════════════════════════════════════

   ⚠️ 只能靠源码断言：跳转在 `onclick` / 点击里，**SSR 没有 DOM 事件**
   （同 `dock.test.ts` 的 onWarmup 那条）。而这条链路要穿 4 层 props：
   App → SettingsPanel → PartnersSection → PartnerChannelTab ——
   中间漏传一处，按钮就静默不做事。所以每一层都钉。 */

function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/^[ \t]*\/\/.*$/gm, "");
}

const srcOf = (rel: string) =>
  stripComments(readFileSync(new URL(rel, import.meta.url), "utf8"));

describe("「设置」的接线（#1229 ④）", () => {
  const app = srcOf("../../App.svelte");
  const panel = srcOf("../components/SettingsPanel.svelte");
  const partners = srcOf("../components/settings/PartnersSection.svelte");
  const tab = srcOf("../components/settings/PartnerChannelTab.svelte");

  it("App.openMcpSettings：关设置 → 切到 mcp → 已安装 → openEdit（四件都要做）", () => {
    const m = app.match(/function openMcpSettings\(server: McpServerView\) \{([\s\S]*?)\n  \}/);
    expect(m, "App.svelte 里找不到 openMcpSettings").not.toBeNull();
    const body = m![1];
    expect(body).toMatch(/shell\.closeSettings\(\)/);
    expect(body).toMatch(/shell\.selectNav\("mcp"\)/);
    expect(body).toMatch(/mcpStore\.setView\("installed"\)/);
    expect(body).toMatch(/mcpStore\.openEdit\(server\)/);
  });

  it("⚠️ openEdit 在 selectNav 之后 —— McpPanel 没挂上就没人渲染 InstallDialog（#798 那个坑）", () => {
    const m = app.match(/function openMcpSettings\(server: McpServerView\) \{([\s\S]*?)\n  \}/);
    const body = m![1];
    expect(body.indexOf("mcpStore.openEdit(server)")).toBeGreaterThan(
      body.indexOf('shell.selectNav("mcp")'),
    );
  });

  it("App → SettingsPanel 传了 onOpenMcpSettings", () => {
    expect(app).toMatch(/<SettingsPanel[\s\S]*?onOpenMcpSettings=\{openMcpSettings\}/);
  });

  it("SettingsPanel → PartnersSection 传了 onOpenMcpSettings", () => {
    expect(panel).toMatch(/<PartnersSection[^>]*\{onOpenMcpSettings\}/);
  });

  it("PartnersSection → PartnerChannelTab 传了 onOpenMcpSettings", () => {
    expect(partners).toMatch(/<PartnerChannelTab[^>]*\{onOpenMcpSettings\}/);
  });

  it("PartnerChannelTab：按钮的 onclick 带着这条 server 调到 onOpenMcpSettings（不是空操作）", () => {
    expect(tab).toMatch(/onclick=\{\(\) => onOpenMcpSettings\?\.\(s\)\}/);
  });

  it("⚠️ 拉 mcpStore.installed 挂 onMount（放 $effect 会自激，见 store 的 setView 注释）", () => {
    expect(tab).toMatch(/onMount\(\(\) => \{\s*void mcpStore\.loadInstalled\(\);/);
    expect(tab).not.toMatch(/\$effect\([\s\S]*?mcpStore\.loadInstalled\(\)/);
  });
});
