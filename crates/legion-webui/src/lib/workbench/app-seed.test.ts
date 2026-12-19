/**
 * ⭐ 阶段 3（带真 elements 打开 MCP App）的**纯逻辑**判据。
 *
 * 为什么值得单测（2026-12-19 真机踩的）：
 * - 启动台点开 Excalidraw ⇒ `feedTool(conn, bridge, "create_view", {}, …)` ⇒ server 回
 *   `-32602 Input validation error … "path":["elements"]` ⇒ 画布永远空。
 * - 而对话里一次真的 `create_view` 调用**带着** elements（args）与
 *   `structuredContent.checkpointId`（result）—— 只差把它对回目录里那个 App。
 */

import { describe, expect, it } from "vitest";
import type { McpServerView } from "$lib/ipc/contract";
import { mcpAppOfTool, sanitizeToolName, seedOfCall } from "./app-seed";

const server = (over: Partial<McpServerView> = {}): McpServerView =>
  ({
    id: "Excalidraw",
    name: "Excalidraw",
    enabled: true,
    status: "ready",
    tools: [
      { name: "read_me" },
      { name: "create_view", uiResource: "ui://excalidraw/mcp-app.html" },
      { name: "export_to_excalidraw" },
    ],
    uiResources: [{ uri: "ui://excalidraw/mcp-app.html", mime: "text/html;profile=mcp-app" }],
    configPresent: true,
    endpoint: "https://mcp.excalidraw.com/mcp",
    ...over,
  }) as McpServerView;

describe("sanitizeToolName —— Rust ides_core::sanitize_tool_name 的镜像", () => {
  it("合法字符合法名原样返回", () => {
    expect(sanitizeToolName("Excalidraw")).toBe("Excalidraw");
    expect(sanitizeToolName("create_view")).toBe("create_view");
    expect(sanitizeToolName("a-b_9")).toBe("a-b_9");
  });

  it("非法字符逐个换成 `_`（有损，所以只能正着算不能反推）", () => {
    expect(sanitizeToolName("adai.gitea")).toBe("adai_gitea");
    expect(sanitizeToolName("a/b c")).toBe("a_b_c");
    // 对照 ides-core 自己的单测原例
    expect(sanitizeToolName("mcp_luigi.weixin__channel_emit")).toBe(
      "mcp_luigi_weixin__channel_emit",
    );
  });
});

describe("mcpAppOfTool —— agent 侧工具名 → 目录里的 MCP App", () => {
  it("⭐ `mcp_Excalidraw__create_view` ⇒ 那个 App（appId 跟目录同一套 `mcp:` 前缀）", () => {
    expect(mcpAppOfTool("mcp_Excalidraw__create_view", [server()])).toEqual({
      appId: "mcp:Excalidraw:create_view",
      serverId: "Excalidraw",
      tool: "create_view",
    });
  });

  it("不带 uiResource 的工具（read_me / export_to_excalidraw）不算 App", () => {
    expect(mcpAppOfTool("mcp_Excalidraw__read_me", [server()])).toBeNull();
    expect(mcpAppOfTool("mcp_Excalidraw__export_to_excalidraw", [server()])).toBeNull();
  });

  it("不是 mcp_ 前缀 / 别的 server 的名字 ⇒ null（不猜）", () => {
    expect(mcpAppOfTool("legion_todo_add", [server()])).toBeNull();
    expect(mcpAppOfTool("mcp_Other__create_view", [server()])).toBeNull();
  });

  it("server 没 ready 或盘上没配置 ⇒ 不算（跟目录同一个判据）", () => {
    expect(mcpAppOfTool("mcp_Excalidraw__create_view", [server({ status: "stopped" })])).toBeNull();
    expect(
      mcpAppOfTool("mcp_Excalidraw__create_view", [server({ configPresent: false })]),
    ).toBeNull();
  });

  it("server id 带点时按清洗后的名字匹配（`adai.gitea` → `adai_gitea`）", () => {
    const s = server({
      id: "adai.gitea",
      tools: [{ name: "my_view", uiResource: "ui://x/y.html" }],
    });
    expect(mcpAppOfTool("mcp_adai_gitea__my_view", [s])).toEqual({
      appId: "mcp:adai.gitea:my_view",
      serverId: "adai.gitea",
      tool: "my_view",
    });
  });

  it("也认未清洗的历史写法（本地库里有 `mcp_adai.gitea__issue_read` 这种旧记录）", () => {
    const s = server({
      id: "adai.gitea",
      tools: [{ name: "my_view", uiResource: "ui://x/y.html" }],
    });
    expect(mcpAppOfTool("mcp_adai.gitea__my_view", [s])?.appId).toBe("mcp:adai.gitea:my_view");
  });
});

describe("seedOfCall —— 那次调用的 args / result 字符串 → 推给 App 的种子", () => {
  const args = JSON.stringify({ elements: '[{"type":"rectangle","id":"r1"}]' });
  const result = JSON.stringify({
    content: [{ type: "text", text: 'Diagram displayed! Checkpoint id: "abc".' }],
    structuredContent: { checkpointId: "abc" },
  });

  it("args 是对象、result 是 CallToolResult 的 JSON ⇒ 原样解出来", () => {
    const seed = seedOfCall(args, result);
    expect(seed).not.toBeNull();
    expect(seed!.args).toEqual({ elements: '[{"type":"rectangle","id":"r1"}]' });
    expect(
      (seed!.result as { structuredContent?: { checkpointId?: string } }).structuredContent
        ?.checkpointId,
    ).toBe("abc");
  });

  it("args 不是 JSON 对象 ⇒ null（宁可不种子，也不推一个形状不对的 tool-input）", () => {
    expect(seedOfCall("not json", result)).toBeNull();
    expect(seedOfCall("[]", result)).toBeNull();
    expect(seedOfCall('"x"', result)).toBeNull();
  });

  it("result 不是 JSON ⇒ 按 MCP content block 包成纯文本（不丢字）", () => {
    const seed = seedOfCall("{}", "纯文本结果");
    expect(seed!.result).toEqual({ content: [{ type: "text", text: "纯文本结果" }] });
  });
});
