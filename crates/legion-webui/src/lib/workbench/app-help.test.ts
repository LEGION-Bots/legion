/**
 * ⭐ MCP App 空态 / 错误页的「帮帮我」—— 发给 agent 的那句话（#1659）。
 *
 * 判据：这句话带不带齐**四样事实** —— server id（agent 靠它自己 attach）·
 * 工具名 · `required` 清单 · 出错原文（**逐字**，不吞细节）。
 * 不齐的话 agent 得回头翻 schema 或猜，就白花一个 turn。
 *
 * ⚠️ 这里只测「拼话」（纯函数）；按钮渲染在 `ResidentState.test.ts`，
 *    点击 → `bus.emit` 那一步是组件里的 `askPartner()`（走真浏览器验）。
 */

import { describe, expect, it } from "vitest";
import { helpFactsOf, helpMessageOf, helpRequestOf, toolAskRequestOf } from "./app-help";

describe("helpMessageOf —— 工作台替你说的那句话（#1659）", () => {
  it("空态：server id + 工具名 + required 清单；没有报错", () => {
    const msg = helpMessageOf({
      serverId: "sentry-mcp",
      tool: "render_sentry_chart",
      required: ["dataset", "yAxis"],
      error: null,
    });
    expect(msg).toContain("sentry-mcp");
    expect(msg).toContain("render_sentry_chart");
    // ⚠️ 每个必填字段名都要在 —— 少一个 agent 就得自己翻 schema
    expect(msg).toContain("dataset");
    expect(msg).toContain("yAxis");
    // 空态没调过 ⇒ 不该出现「报错」
    expect(msg).not.toContain("报错");
  });

  it("错误态：isError 原文逐字带上（不吞细节、不截断）", () => {
    const raw = "**Input Error**\nIt looks like there was a problem with the input you provided.";
    const msg = helpMessageOf({
      serverId: "sentry-mcp",
      tool: "render_issue_chart",
      required: [],
      error: raw,
    });
    expect(msg).toContain(raw);
    expect(msg).toContain("没有必填参数");
  });

  it("⚠️ required = null（还没拿到 tools/list）⇒ 整句不提必填", () => {
    // null 不能当 [] 用 —— 拿空数组冒充「没有必填参数」就是编
    const msg = helpMessageOf({ serverId: "sentry-mcp", tool: "t", required: null, error: "boom" });
    expect(msg).not.toContain("必填");
    expect(msg).toContain("boom");
  });
});

describe("helpRequestOf —— 发出去的是 chat/send（source: workbench）", () => {
  it("不是 user —— 不能冒充用户自己打的字", () => {
    const ev = helpRequestOf({
      serverId: "sentry-mcp",
      tool: "render_issue_chart",
      required: [],
      error: null,
    });
    expect(ev.type).toBe("chat/send");
    expect(ev.source).toBe("workbench");
    expect(ev.text).toContain("sentry-mcp");
    expect(ev.text).toContain("render_issue_chart");
  });
});

describe("helpFactsOf —— 从住户状态里挑四样事实（DockResident.askPartner 的全部逻辑）", () => {
  const TOOLS = [
    { name: "render_sentry_chart", required: ["dataset", "yAxis"] },
    { name: "render_issue_chart", required: [] },
  ];

  it("空态：从 uiTools 找到入口工具 ⇒ 带它的 required；error 恒为 null", () => {
    const f = helpFactsOf({
      serverId: "sentry-mcp",
      tool: "render_sentry_chart",
      uiTools: TOOLS,
      phase: "empty",
      // ⚠️ 别的相位里残留的 message 不能当成「出错原文」
      message: "上次的旧错",
    });
    expect(f.required).toEqual(["dataset", "yAxis"]);
    expect(f.error).toBeNull();
  });

  it("错误态：带 session.message 原文（isError 逐字）", () => {
    const raw = "Either issueId or issueUrl must be provided";
    const f = helpFactsOf({
      serverId: "sentry-mcp",
      tool: "render_issue_chart",
      uiTools: TOOLS,
      phase: "error",
      message: raw,
    });
    expect(f.required).toEqual([]);
    expect(f.error).toBe(raw);
  });

  it("uiTools 里没有这个工具（tools/list 没拿到 / 不匹配）⇒ required = null（不知道）", () => {
    const f = helpFactsOf({
      serverId: "sentry-mcp",
      tool: "render_sentry_chart",
      uiTools: [{ name: "别的工具", required: ["x"] }],
      phase: "error",
      message: "connect failed",
    });
    expect(f.required).toBeNull();
  });

  it("uiTools 为空（还在连接）= loading 态 ⇒ required null，不编空数组", () => {
    const f = helpFactsOf({ serverId: "s", tool: "t", uiTools: [], phase: "loading" });
    expect(f.required).toBeNull();
    expect(f.error).toBeNull();
    // 拼出来不能有「没有必填参数」这种编的话
    expect(helpMessageOf(f)).not.toContain("必填");
  });
});

// ============ #1701：工具启动器（启动台 dialog 选一条 tool ⇒ 让伙伴代你调）============

describe("toolAskRequestOf —— 工具启动器选一条 tool 时发给伙伴的那句", () => {
  it("★ source 是 workbench（不冒充用户）；text 带 server id + 工具名 + required", () => {
    const ev = toolAskRequestOf("debug-server", {
      name: "debug-tool",
      required: ["dataset", "yAxis"],
    });
    expect(ev.type).toBe("chat/send");
    expect(ev.source).toBe("workbench");
    expect(ev.text).toContain("debug-server");
    expect(ev.text).toContain("debug-tool");
    expect(ev.text).toContain("dataset");
    expect(ev.text).toContain("yAxis");
    // 空态没有开过的错误 ⇒ 不该提「报错」
    expect(ev.text).not.toContain("报错");
  });

  it("required = []（schema 没写）⇒ 文案说「没有必填参数」（不是「还不知道」）", () => {
    const ev = toolAskRequestOf("x", { name: "t", required: [] });
    expect(ev.text).toContain("没有必填参数");
  });
});
