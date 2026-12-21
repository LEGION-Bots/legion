/**
 * ⭐ 阶段 1：工作台目录接真发现 —— store 这一跳（G3）。
 *
 * `catalog.ts` 的纯函数由 `catalog.test.ts` 钉；这里钉的是**接线**：
 *
 *   - `store.workbenches` / `candidates` 真的把发现的 MCP App 带出来；
 *   - `openTab(mcp app id)` 真的会 `attachWorkbench`（`syncMCP` 认得出这个 mount）——
 *     之前 `syncMCP` 只查 `WORKBENCHES` 常量，就算硬塞个 tab 进去也只会静默 return。
 */

import { afterEach, describe, expect, it, vi } from "vitest";
import { ipc } from "$lib/ipc";
import type { McpServerView } from "$lib/ipc/contract";
import { createWorkbenchStore } from "./store.svelte";
import { memoryPanePrefStorage } from "./pane-prefs";
import { mcpAppId } from "./catalog";

const server: McpServerView = {
  id: "excalidraw",
  name: "Excalidraw白板",
  enabled: true,
  status: "ready",
  tools: [{ name: "create_view", uiResource: "ui://excalidraw/mcp-app.html" }],
  uiResources: [{ uri: "ui://excalidraw/mcp-app.html", mime: "text/html;profile=mcp-app" }],
  configPresent: true,
  endpoint: "https://mcp.excalidraw.com/mcp",
} as McpServerView;

type Call = { name: string; args: unknown };

afterEach(() => {
  vi.restoreAllMocks();
});

describe("工作台 store × 真发现（阶段 1）", () => {
  it("store.workbenches / candidates 带出从已安装 server 发现的 MCP App", async () => {
    const store = createWorkbenchStore(memoryPanePrefStorage(), () => [server]);
    await store.loadAgents();
    const id = mcpAppId("excalidraw", "create_view");

    expect(store.workbenches.map((w) => w.id)).toContain(id);
    expect(store.candidates.map((w) => w.id)).toContain(id);
    expect(store.workbenches.find((w) => w.id === id)?.mount).toEqual({
      kind: "mcp",
      serverId: "excalidraw",
      tool: "create_view",
    });
  });

  it("★ openTab(mcp app) ⇒ attachWorkbench；关掉 tab ⇒ detachWorkbench", async () => {
    const store = createWorkbenchStore(memoryPanePrefStorage(), () => [server]);
    await store.loadAgents();
    const agentId = store.view.agent?.id;
    expect(agentId).toBeTruthy();

    const calls: Call[] = [];
    vi.spyOn(ipc, "call").mockImplementation((async (name: string, args: unknown) => {
      calls.push({ name, args });
      return undefined;
    }) as never);

    const id = mcpAppId("excalidraw", "create_view");
    store.openTab(id);

    expect(calls).toContainEqual({
      name: "attachWorkbench",
      args: { agentId, serverId: "excalidraw" },
    });

    const tabId = store.view.tabs[0]?.id;
    expect(tabId).toBeTruthy();
    store.closeTabById(tabId!);

    expect(calls).toContainEqual({
      name: "detachWorkbench",
      args: { agentId, serverId: "excalidraw" },
    });
  });

  // ============ #1681：启动台入口只算 entrypoints，但 app 定义 / 挂载不变 ============

  it("★ 没声明 entrypoints 的 UI 工具：不进 launcherApps，但在 workbenches 里（定义不删）", async () => {
    const store = createWorkbenchStore(memoryPanePrefStorage(), () => [server]);
    await store.loadAgents();
    const id = mcpAppId("excalidraw", "create_view");

    expect(store.workbenches.map((w) => w.id)).toContain(id);
    expect(store.launcherApps.map((w) => w.id)).not.toContain(id);
    // 内建 app 一直在启动台（它们不靠 MCP entrypoints）
    expect(store.launcherApps.length).toBeGreaterThan(0);
  });

  it("⭐ 声明了 entrypoints 的 UI 工具 ⇒ 进 launcherApps", async () => {
    const withEntry = {
      ...server,
      tools: [
        {
          name: "create_view",
          uiResource: "ui://excalidraw/mcp-app.html",
          entrypoints: ["global"],
        },
      ],
    } as McpServerView;
    const store = createWorkbenchStore(memoryPanePrefStorage(), () => [withEntry]);
    await store.loadAgents();
    expect(store.launcherApps.map((w) => w.id)).toContain(
      mcpAppId("excalidraw", "create_view"),
    );
  });

  it("⭐ 非入口 app 被 agent 打开（openOrFocusApp）⇒ 仍能挂 tab、activeApp 找得到（不是后端干掉）", async () => {
    const store = createWorkbenchStore(memoryPanePrefStorage(), () => [server]);
    await store.loadAgents();
    vi.spyOn(ipc, "call").mockImplementation((async () => undefined) as never);
    const id = mcpAppId("excalidraw", "create_view");

    store.openOrFocusApp(id);

    expect(store.view.activeApp?.id).toBe(id);
    expect(store.view.activeApp?.mount).toEqual({
      kind: "mcp",
      serverId: "excalidraw",
      tool: "create_view",
    });
  });

  it("⭐ #1701 store.toolLaunchers 真的从 listMcpServers 带出来（没 entrypoints 的 UI 工具）", async () => {
    const store = createWorkbenchStore(memoryPanePrefStorage(), () => [server]);
    await store.loadAgents();
    expect(store.toolLaunchers).toHaveLength(1);
    expect(store.toolLaunchers[0].serverId).toBe("excalidraw");
    expect(store.toolLaunchers[0].tools.map((t) => t.name)).toEqual(["create_view"]);
    // 跟启动台真入口（launcherApps）是两个东西：这个 server 没声明 entrypoints ⇒ 不在那里面
    expect(store.launcherApps).not.toContainEqual(
      expect.objectContaining({ mount: { kind: "mcp", serverId: "excalidraw", tool: "create_view" } }),
    );
  });
});
