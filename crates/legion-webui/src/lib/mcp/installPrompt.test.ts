/**
 * 「题词」安装模式（#1604）的判据。
 *
 * 两部分：
 * - 纯函数（拼题词 / 选收件人 / 规划发送）—— 真跑
 * - `InstallDialog.svelte` 源码守卫 —— 只钉「改回去就没了」的形状
 *   （组件进不了 vitest；真交互在快通道用真鼠标点过，见交付记录）
 *
 * ⚠️ 源码守卫先 `stripComments` —— 注释里提到某个词就把判据骗过去，本仓真发生过。
 */
// @ts-expect-error —— TS2307：仓库没装 @types/node，运行时存在
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { zh } from "../i18n/messages/zh";
import {
  buildInstallPrompt,
  planPromptSend,
  promptRecipient,
  type InstallPromptLabels,
} from "./installPrompt";

const L: InstallPromptLabels = {
  heading: zh.mcp.installPromptHeading,
  name: zh.mcp.installPromptName,
  title: zh.mcp.installPromptTitle,
  home: zh.mcp.installPromptHome,
  publicNote: zh.mcp.installPromptPublicNote,
};

const entry = {
  name: "ai.example/foo",
  title: "示例 Server",
  homeUrl: "https://example.com",
};

describe("buildInstallPrompt：由 name / title / websiteUrl 拼题词", () => {
  it("三个字段都在 + 公共：逐行都在，且点名装到公共", () => {
    const text = buildInstallPrompt(entry, true, L);
    expect(text).toBe(
      [
        "帮我安装这个 MCP server：",
        "",
        "名称：ai.example/foo",
        "标题：示例 Server",
        "主页：https://example.com",
        "",
        "装到公共（所有 agent 共用一份配置）。",
      ].join("\n"),
    );
    expect(text).toContain("装到公共");
  });

  it("选具体 agent（非公共）：不出现「装到公共」那句", () => {
    const text = buildInstallPrompt(entry, false, L);
    expect(text).not.toContain("装到公共");
    expect(text).toContain("名称：ai.example/foo");
  });

  it("阴性对照：缺 websiteUrl ⇒ 不出现「主页」那一行（不编空的「主页：」）", () => {
    const text = buildInstallPrompt({ name: "ai.example/foo", title: "示例 Server" }, false, L);
    expect(text).not.toContain("主页");
    expect(text).not.toMatch(/主页：\s*$/m);
    expect(text).toContain("名称：ai.example/foo");
    expect(text).toContain("标题：示例 Server");
  });

  it("缺 title ⇒ 不出现「标题」那一行；只有 name 时也成文", () => {
    const text = buildInstallPrompt({ name: "ai.example/bar" }, false, L);
    expect(text).not.toContain("标题");
    expect(text).not.toContain("主页");
    expect(text).toBe(["帮我安装这个 MCP server：", "", "名称：ai.example/bar"].join("\n"));
  });

  it("title / homeUrl 是空白串 ⇒ 同样不拼那一行", () => {
    const text = buildInstallPrompt({ name: "x/y", title: "  ", homeUrl: " " }, false, L);
    expect(text).not.toContain("标题");
    expect(text).not.toContain("主页");
  });
});

describe("promptRecipient：发给谁", () => {
  it("选了具体 agent ⇒ 发给它", () => {
    expect(promptRecipient("adai", "alex")).toEqual({ ok: true, agentId: "adai" });
  });

  it("选「公共」（owner=null）⇒ 发给总管（org.toml 的 chief_of_staff）", () => {
    expect(promptRecipient(null, "alex")).toEqual({ ok: true, agentId: "alex" });
  });

  it("选「公共」但没总管 ⇒ no-chief（不悄悄改发给别人）", () => {
    expect(promptRecipient(null, null)).toEqual({ ok: false, reason: "no-chief" });
  });
});

describe("planPromptSend：点「安装」= 发一条 agentSubmitMessage 的参数", () => {
  it("选公共 + 总管 alex ⇒ agentId=alex、forPublic=true、文本去掉首尾空白", () => {
    expect(planPromptSend({ owner: null, chiefId: "alex", text: "  帮我装 foo  \n" })).toEqual({
      ok: true,
      agentId: "alex",
      text: "帮我装 foo",
      forPublic: true,
    });
  });

  it("选具体 agent ⇒ agentId=它、forPublic=false", () => {
    expect(planPromptSend({ owner: "adai", chiefId: "alex", text: "帮我装 foo" })).toEqual({
      ok: true,
      agentId: "adai",
      text: "帮我装 foo",
      forPublic: false,
    });
  });

  it("空题词 ⇒ empty（不把空消息发出去）", () => {
    expect(planPromptSend({ owner: null, chiefId: "alex", text: "   \n" })).toEqual({
      ok: false,
      reason: "empty",
    });
  });

  it("公共但没总管 ⇒ no-chief", () => {
    expect(planPromptSend({ owner: null, chiefId: null, text: "帮我装 foo" })).toEqual({
      ok: false,
      reason: "no-chief",
    });
  });
});

/* ───────────────────────── 源码守卫 ───────────────────────── */

const dialogSrc = () => readFileSync(new URL("./InstallDialog.svelte", import.meta.url), "utf8");

/** 去注释，免得注释里提到某个词就把判据骗过去 */
function stripComments(src: string): string {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/(^|[^:])\/\/.*$/gm, "$1");
}

describe("InstallDialog 源码守卫（#1604）", () => {
  it("三个 tab：题词 / 表单 / JSON，且值受控于单一 `mode`（不再是布尔 jsonMode）", () => {
    const p = stripComments(dialogSrc());
    expect(p).toContain('data-testid="mcp-install-tab-prompt"');
    expect(p).toContain('data-testid="mcp-install-tab-form"');
    expect(p).toContain('data-testid="mcp-install-tab-json"');
    expect(p).toMatch(/<Tabs\.Root\s+value=\{mode\}/);
    expect(p).not.toMatch(/\bjsonMode\b/);
  });

  it("题词 tab 只在有 registry 条目时出现（`{#if entry}` 包住 prompt trigger）", () => {
    const p = stripComments(dialogSrc());
    expect(p).toMatch(/\{#if entry\}\s*<Tabs\.Trigger value="prompt"/);
  });

  it("编辑态没有题词 tab：Tabs 整块在 `{#if !editServer}` 里", () => {
    const p = stripComments(dialogSrc());
    const tabsAt = p.indexOf("<Tabs.Root");
    const guardAt = p.lastIndexOf("{#if !editServer}", tabsAt);
    expect(guardAt).toBeGreaterThan(-1);
    // `{#if !editServer}` 和 tabs 之间没有闭合（`{/if}`）把它截断
    expect(p.slice(guardAt, tabsAt)).not.toContain("{/if}");
  });

  it("点「发给 agent」走 `agentSubmitMessage`（agentId + text 来自 planPromptSend）", () => {
    const p = stripComments(dialogSrc());
    const start = p.indexOf("async function submitPrompt");
    const end = p.indexOf("function applyJson");
    expect(start).toBeGreaterThan(-1);
    expect(end).toBeGreaterThan(start);
    const body = p.slice(start, end);
    expect(body).toContain('ipc.call("agentSubmitMessage"');
    expect(body).toContain("agentId: plan.agentId");
    expect(body).toContain("text: plan.text");
    expect(body).toContain("planPromptSend(");
  });

  it("题词这条路**不调 installMcpServer**（不落 ~/.legion/mcp/*.toml）", () => {
    const p = stripComments(dialogSrc());
    // 整个组件里都不该出现 installMcpServer
    expect(p).not.toContain("installMcpServer");
    const start = p.indexOf("async function submitPrompt");
    const end = p.indexOf("function applyJson");
    const promptBody = p.slice(start, end);
    expect(promptBody).not.toMatch(/mcpStore\.install\s*\(/);
    // 阳性对照：表单态的 submit 确实调了 mcpStore.install（切片不是空的/错的）
    const submitBody = p.slice(p.indexOf("async function submit("), start);
    expect(submitBody).toMatch(/mcpStore\.install\s*\(/);
  });

  it("题词态用的是同一个 ownerToggle snippet（不抄第二份）", () => {
    const p = stripComments(dialogSrc());
    expect(p).toContain("{#snippet ownerToggle()}");
    // 两处 render：题词态 + 表单态
    expect(p.match(/\{@render ownerToggle\(\)\}/g)?.length).toBe(2);
  });
});
