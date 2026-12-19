/**
 * ⭐ 阶段 3 的**接线判据**：一条 `agent:stream` 事件该不该打开 / 种子一个 MCP App。
 *
 * 盯的是这几条（错了就是「agent 说画好了、右栏什么都没有」或者「别人会话的调用把
 * 用户正在看的东西顶掉」）：
 * - toolCall 记 args → toolResult 配对 → 当前会话 + ok ⇒ **先 seed 再 openApp**
 * - 不是 App 工具 / 没成功 / 没 args / 别的会话 ⇒ 一律不碰界面
 */

import { describe, expect, it } from "vitest";
import type { AgentStreamEvent, McpServerView } from "$lib/ipc/contract";
import { applyAgentEvent, type SeedWireDeps } from "./wire";

const exc = {
  id: "Excalidraw",
  name: "Excalidraw",
  enabled: true,
  status: "ready",
  tools: [
    { name: "read_me" },
    { name: "create_view", uiResource: "ui://excalidraw/mcp-app.html" },
  ],
  uiResources: [{ uri: "ui://excalidraw/mcp-app.html", mime: "text/html;profile=mcp-app" }],
  configPresent: true,
  endpoint: "https://mcp.excalidraw.com/mcp",
} as McpServerView;

const APP_ID = "mcp:Excalidraw:create_view";
const ARGS = JSON.stringify({ elements: '[{"type":"rectangle","id":"r1"}]' });
const RESULT = JSON.stringify({
  content: [{ type: "text", text: "Diagram displayed!" }],
  structuredContent: { checkpointId: "abc" },
});

const ev = (x: Record<string, unknown>): AgentStreamEvent =>
  ({ turnId: "turn1", iter: 1, ...x }) as unknown as AgentStreamEvent;

const call = (over: Record<string, unknown> = {}) =>
  ev({
    type: "toolCall",
    agentId: "a1",
    callId: "c1",
    name: "mcp_Excalidraw__create_view",
    args: ARGS,
    ...over,
  });

const result = (over: Record<string, unknown> = {}) =>
  ev({
    type: "toolResult",
    agentId: "a1",
    callId: "c1",
    name: "mcp_Excalidraw__create_view",
    result: RESULT,
    ok: true,
    elapsedMs: 42,
    ...over,
  });

function harness(over: Partial<SeedWireDeps> = {}) {
  /** 记录调用的顺序 —— `seed` 必须在 `openApp` 之前 */
  const calls: unknown[] = [];
  const deps: SeedWireDeps = {
    currentAgentId: () => "a1",
    servers: () => [exc],
    openApp: (appId) => calls.push(["open", appId]),
    seed: (agentId, appId, seed) => calls.push(["seed", agentId, appId, seed]),
    ...over,
  };
  return { deps, calls, pending: new Map<string, string>() };
}

describe("applyAgentEvent —— 对话里一次 create_view ⇒ 带真 elements 打开 App", () => {
  it("⭐ toolCall 记 args；toolResult（当前会话 + ok）⇒ seed → openApp（顺序不能反）", () => {
    const h = harness();
    expect(applyAgentEvent(call(), h.deps, h.pending)).toBe("pending-args");
    expect(h.calls).toEqual([]);

    expect(applyAgentEvent(result(), h.deps, h.pending)).toBe("seeded");
    expect(h.calls).toEqual([
      [
        "seed",
        "a1",
        APP_ID,
        {
          args: { elements: '[{"type":"rectangle","id":"r1"}]' },
          result: {
            content: [{ type: "text", text: "Diagram displayed!" }],
            structuredContent: { checkpointId: "abc" },
          },
        },
      ],
      ["open", APP_ID],
    ]);
    expect(h.pending.size).toBe(0);
  });

  it("不是 App 工具（没有 uiResource / 别的名字）⇒ not-app-tool，什么都不动", () => {
    const h = harness();
    expect(applyAgentEvent(call({ name: "mcp_Excalidraw__read_me" }), h.deps, h.pending)).toBe(
      "not-app-tool",
    );
    expect(applyAgentEvent(call({ name: "legion_todo_add" }), h.deps, h.pending)).toBe(
      "not-app-tool",
    );
    expect(applyAgentEvent(result({ name: "legion_todo_add" }), h.deps, h.pending)).toBe(
      "not-app-tool",
    );
    expect(h.calls).toEqual([]);
  });

  it("toolResult ok=false ⇒ ignored-not-ok（失败的结果不该拿去渲染）", () => {
    const h = harness();
    applyAgentEvent(call(), h.deps, h.pending);
    expect(applyAgentEvent(result({ ok: false }), h.deps, h.pending)).toBe("ignored-not-ok");
    expect(h.calls).toEqual([]);
  });

  it("没见到配对的 toolCall（缺 args）⇒ ignored-no-args", () => {
    const h = harness();
    expect(applyAgentEvent(result(), h.deps, h.pending)).toBe("ignored-no-args");
    expect(h.calls).toEqual([]);
  });

  it("不是当前会话 ⇒ ignored-other-agent（不动用户正在看的右栏）", () => {
    const h = harness({ currentAgentId: () => "a2" });
    applyAgentEvent(call(), h.deps, h.pending);
    expect(applyAgentEvent(result(), h.deps, h.pending)).toBe("ignored-other-agent");
    expect(h.calls).toEqual([]);
  });

  it("缺 agentId（契约破了）⇒ 不当成当前会话", () => {
    const h = harness();
    applyAgentEvent(call({ agentId: undefined }), h.deps, h.pending);
    expect(applyAgentEvent(result({ agentId: undefined }), h.deps, h.pending)).toBe(
      "ignored-other-agent",
    );
    expect(h.calls).toEqual([]);
  });

  it("args 不是 JSON 对象 ⇒ ignored-bad-args", () => {
    const h = harness();
    applyAgentEvent(call({ args: "not json" }), h.deps, h.pending);
    expect(applyAgentEvent(result(), h.deps, h.pending)).toBe("ignored-bad-args");
    expect(h.calls).toEqual([]);
  });

  it("同名工具并发：按 callId 配对，不会把上一次的 args 配到这一次（分得开）", () => {
    const h = harness();
    applyAgentEvent(call({ callId: "c1", args: JSON.stringify({ elements: "A" }) }), h.deps, h.pending);
    applyAgentEvent(call({ callId: "c2", args: JSON.stringify({ elements: "B" }) }), h.deps, h.pending);
    expect(applyAgentEvent(result({ callId: "c2" }), h.deps, h.pending)).toBe("seeded");
    expect(h.calls[0]).toEqual([
      "seed",
      "a1",
      APP_ID,
      {
        args: { elements: "B" },
        result: JSON.parse(RESULT),
      },
    ]);
    // c1 的还没来 —— 它自己再来一次仍然能配上
    expect(applyAgentEvent(result({ callId: "c1" }), h.deps, h.pending)).toBe("seeded");
    expect(h.calls[2]).toEqual([
      "seed",
      "a1",
      APP_ID,
      { args: { elements: "A" }, result: JSON.parse(RESULT) },
    ]);
  });

  it("别的类型的事件（delta / done …）⇒ not-app-tool（不碰）", () => {
    const h = harness();
    expect(applyAgentEvent(ev({ type: "delta", agentId: "a1", text: "hi" }), h.deps, h.pending)).toBe(
      "not-app-tool",
    );
    expect(applyAgentEvent(ev({ type: "done", agentId: "a1" }), h.deps, h.pending)).toBe(
      "not-app-tool",
    );
  });
});
