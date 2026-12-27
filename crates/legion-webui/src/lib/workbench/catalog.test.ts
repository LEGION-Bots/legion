/**
 * 工作台目录的**真发现**（阶段 1，`lib/workbench/catalog.ts`）。
 *
 * 之前 `workbenches` 只返回 `WORKBENCHES` 常量（2 条内建），已安装 server 的
 * `tools[].uiResource` 零消费者 ⇒ G1–G3。这里钉的是：**发现规则**。
 */

import { describe, expect, it } from "vitest";
import type { McpServerView } from "$lib/ipc/contract";
import { WORKBENCHES } from "./fixtures";
import {
  catalogOf,
  isEntrypointTool,
  launcherCatalogOf,
  mcpAppId,
  mcpLauncherEntries,
  mcpToolLaunchers,
  mcpWorkbenches,
  safeIconSrc,
} from "./catalog";

/** 造一个「就绪的、盘上有配置的」已安装 server（其余字段不关心） */
function server(over: Partial<McpServerView> & { id: string }): McpServerView {
  return {
    name: over.id,
    enabled: true,
    status: "ready",
    tools: [],
    uiResources: [],
    configPresent: true,
    endpoint: "https://example.test/mcp",
    ...over,
  } as McpServerView;
}

const uiTool = (name: string, uiResource = "ui://excalidraw/mcp-app.html") => ({
  name,
  uiResource,
});

describe("mcpWorkbenches —— 从已安装 server 的 UI 工具发现", () => {
  it("★ ready + 带 uiResource 的工具 ⇒ 一条工作台，mount 指回真 server 与工具", () => {
    const s = server({
      id: "excalidraw",
      name: "Excalidraw白板",
      tools: [uiTool("create_view")],
    });
    const apps = mcpWorkbenches([s]);
    expect(apps).toHaveLength(1);
    expect(apps[0]).toMatchObject({
      id: mcpAppId("excalidraw", "create_view"),
      name: "Excalidraw白板", // 单 UI 工具 ⇒ 用 server 的名字（用户认的是它）
      badge: "E",
      src: "excalidraw · create_view",
      mount: { kind: "mcp", serverId: "excalidraw", tool: "create_view" },
    });
    // MCP app 不发 i18n key（名字是 server 给的，译不了）
    expect(apps[0].nameKey).toBeUndefined();
  });

  it("⭐ 副行 `desc` 用入口工具 description 的首行（不是 `serverId · 工具名`）", () => {
    const s = server({
      id: "excalidraw",
      name: "Excalidraw",
      tools: [
        {
          ...uiTool("create_view"),
          description:
            "Renders a hand-drawn diagram using Excalidraw elements.\nElements stream in one by one.\nCall read_me first.",
        },
      ],
    });
    const [app] = mcpWorkbenches([s]);
    expect(app.desc).toBe("Renders a hand-drawn diagram using Excalidraw elements.");
    // `src` 不变（技术身份，tooltip 用）
    expect(app.src).toBe("excalidraw · create_view");
  });

  it("⚠️ description 没给 / 全空白 ⇒ 不填 desc（appDescOf 退回 src）—— 不编", () => {
    const s1 = server({ id: "x", name: "X", tools: [uiTool("ok")] });
    const s2 = server({
      id: "y",
      name: "Y",
      tools: [{ ...uiTool("ok"), description: "  \n  " }],
    });
    expect(mcpWorkbenches([s1])[0].desc).toBeUndefined();
    expect(mcpWorkbenches([s2])[0].desc).toBeUndefined();
  });

  it("一个 server 多个 UI 工具 ⇒ 每个一条，名字带上工具名（tab 上分得清）", () => {
    const s = server({
      id: "multi",
      name: "Multi",
      tools: [uiTool("draw"), uiTool("chart"), { name: "read_me" }],
    });
    const apps = mcpWorkbenches([s]);
    expect(apps.map((a) => a.id)).toEqual([
      mcpAppId("multi", "draw"),
      mcpAppId("multi", "chart"),
    ]);
    expect(apps.map((a) => a.name)).toEqual(["Multi · draw", "Multi · chart"]);
  });

  it("⚠️ 没有 uiResource 的工具、非 ui:// 的坏地址 ⇒ 都不算 app", () => {
    const s = server({
      id: "x",
      tools: [{ name: "read_me" }, uiTool("bad", "http://evil.test/app.html"), uiTool("ok")],
    });
    const apps = mcpWorkbenches([s]);
    expect(apps.map((a) => a.mount && a.mount.kind === "mcp" && a.mount.tool)).toEqual(["ok"]);
  });

  it("没就绪（stopped / failed）的 server 不进目录（没跑过 tools/list）", () => {
    for (const status of ["stopped", "failed"] as const) {
      const s = server({ id: "x", status, tools: [uiTool("create_view")] });
      expect(mcpWorkbenches([s])).toEqual([]);
    }
  });

  it("configPresent: false（只在内存里的）不进目录 —— 同 installedVisible 的口径", () => {
    const s = server({ id: "x", configPresent: false, tools: [uiTool("create_view")] });
    expect(mcpWorkbenches([s])).toEqual([]);
  });

  it("id 带 serverId + 工具名 ⇒ 两个 server 同名工具不撞", () => {
    const a = server({ id: "a", tools: [uiTool("create_view")] });
    const b = server({ id: "b", tools: [uiTool("create_view")] });
    const ids = mcpWorkbenches([a, b]).map((w) => w.id);
    expect(new Set(ids).size).toBe(2);
    expect(ids.every((id) => id.startsWith("mcp:"))).toBe(true);
  });
});

describe("catalogOf —— 内建平台 app + 发现的 MCP App（唯一入口）", () => {
  it("内建在前且原样保留，MCP App 接在后面", () => {
    const s = server({ id: "excalidraw", tools: [uiTool("create_view")] });
    const cat = catalogOf(WORKBENCHES, [s]);
    expect(cat.slice(0, WORKBENCHES.length)).toEqual(WORKBENCHES);
    expect(cat).toHaveLength(WORKBENCHES.length + 1);
    expect(cat[cat.length - 1].id).toBe(mcpAppId("excalidraw", "create_view"));
  });

  it("没有已安装 server ⇒ 就是内建那几条（不编假 app）", () => {
    expect(catalogOf(WORKBENCHES, [])).toEqual(WORKBENCHES);
  });
});

// ============ #1681：启动台入口（entrypoints）============
//
// 只影响**右栏启动台能看到什么**（视觉层）—— app 定义（mcpWorkbenches）不变，
// agent 调工具打开 View 的路也不变。

describe("isEntrypointTool —— 只有声明了宿主认识的 entrypoints 才算入口", () => {
  it("global / thread ⇒ 是入口", () => {
    expect(isEntrypointTool({ entrypoints: ["global"] })).toBe(true);
    expect(isEntrypointTool({ entrypoints: ["thread"] })).toBe(true);
  });

  it("没声明 / 空数组 / 只有不认识的 type ⇒ 不是入口（不认识的 MUST ignore）", () => {
    expect(isEntrypointTool({})).toBe(false);
    expect(isEntrypointTool({ entrypoints: [] })).toBe(false);
    expect(isEntrypointTool({ entrypoints: ["file"] })).toBe(false);
    expect(isEntrypointTool({ entrypoints: ["com.example/custom", "future"] })).toBe(false);
  });

  it("混了不认识的 type，但有认识的 ⇒ 仍算入口", () => {
    expect(isEntrypointTool({ entrypoints: ["future", "global"] })).toBe(true);
  });
});

describe("mcpLauncherEntries —— 启动台只列声明了 entrypoints 的 UI 工具", () => {
  const entryTool = (name: string, type = "global") => ({
    ...uiTool(name),
    entrypoints: [type],
  });

  it("★ 声明了 entrypoints 的 ⇒ 进启动台；没声明的 ⇒ 不进（但仍是 app 定义）", () => {
    const s = server({
      id: "system-monitor",
      name: "System Monitor",
      tools: [
        entryTool("get-system-info"),
        { ...uiTool("debug-tool") }, // 没 entrypoints
      ],
    });
    const entries = mcpLauncherEntries([s]);
    expect(entries.map((a) => a.id)).toEqual([mcpAppId("system-monitor", "get-system-info")]);
    // 同一个 server 的全量定义仍在（两条）——视觉过滤不删定义
    expect(mcpWorkbenches([s]).map((a) => a.id)).toEqual([
      mcpAppId("system-monitor", "get-system-info"),
      mcpAppId("system-monitor", "debug-tool"),
    ]);
  });

  it("⭐ visibility:[\"app\"] + entrypoints ⇒ 仍算入口（visibility 不管用户打开）", () => {
    const s = server({
      id: "x",
      tools: [{ ...uiTool("entry"), visibility: ["app"], entrypoints: ["global"] }],
    });
    expect(mcpLauncherEntries([s]).map((a) => a.mount)).toEqual([
      { kind: "mcp", serverId: "x", tool: "entry" },
    ]);
  });

  it("visibility:[\"app\"] 但没 entrypoints ⇒ 不进启动台", () => {
    const s = server({
      id: "x",
      tools: [{ ...uiTool("refresh"), visibility: ["app"] }, { ...uiTool("log"), visibility: ["app"] }],
    });
    expect(mcpLauncherEntries([s])).toEqual([]);
  });

  it("thread 型 entrypoint 也进启动台（宿主两个 type 都认）", () => {
    const s = server({ id: "x", name: "X", tools: [entryTool("view", "thread")] });
    expect(mcpLauncherEntries([s]).map((a) => a.name)).toEqual(["X"]);
  });
});

describe("launcherCatalogOf —— 内建 app 一直是入口 + 入口级 MCP App", () => {
  it("内建保留；只有 entrypoint 的 MCP App 接在后面；没 entrypoints 的不进启动台", () => {
    const s = server({
      id: "debug-server",
      name: "Debug Server",
      tools: [
        { ...uiTool("debug-tool") },
        { ...uiTool("debug-refresh"), visibility: ["app"] },
      ],
    });
    expect(launcherCatalogOf(WORKBENCHES, [s])).toEqual(WORKBENCHES);

    const m = server({
      id: "system-monitor",
      name: "System Monitor",
      tools: [{ ...uiTool("get-system-info"), entrypoints: ["global"] }],
    });
    const cat = launcherCatalogOf(WORKBENCHES, [s, m]);
    expect(cat.slice(0, WORKBENCHES.length)).toEqual(WORKBENCHES);
    expect(cat.map((w) => w.id)).toEqual([
      ...WORKBENCHES.map((w) => w.id),
      mcpAppId("system-monitor", "get-system-info"),
    ]);
  });
});

// ============ #1701：工具启动器（没有 entrypoints 的 UI 工具，让伙伴代你调）============
//
// 判据表在 `catalog.ts` 的 `mcpToolLaunchers` 头上。这里钉的是：
//   ① app-only（visibility:["app"]）的工具**不能**列（agent 看不见，点了也调不成）
//   ② 有 entrypoints 的**不重复列**（它已经是真入口，启动台里就有）
//   ③ 没 UI 的、没就绪的、盘上没配置的不进
//   ④ required 从 inputSchema 取；desc 取说明首行

describe("mcpToolLaunchers —— 没有 entrypoints、但 agent 调得动的 UI 工具", () => {
  it("★ debug-server：debug-tool 列进去；debug-refresh/debug-log（visibility:[app]）不列", () => {
    const s = server({
      id: "debug-server",
      name: "Debug Server",
      tools: [
        { ...uiTool("debug-tool") },
        { ...uiTool("debug-refresh"), visibility: ["app"] },
        { ...uiTool("debug-log"), visibility: ["app"] },
      ],
    });
    const groups = mcpToolLaunchers([s]);
    expect(groups).toHaveLength(1);
    expect(groups[0]).toMatchObject({
      id: "tool-launcher:debug-server",
      serverId: "debug-server",
      serverName: "Debug Server",
      badge: "D",
    });
    expect(groups[0].tools.map((t) => t.name)).toEqual(["debug-tool"]);
  });

  it("★ 有 entrypoints 的工具不列（system-monitor 的 get-system-info 已是真入口；poll 是 app-only）", () => {
    const s = server({
      id: "system-monitor",
      name: "System Monitor",
      tools: [
        { ...uiTool("get-system-info"), entrypoints: ["global"] },
        { ...uiTool("poll-system-stats"), visibility: ["app"] },
      ],
    });
    expect(mcpToolLaunchers([s])).toEqual([]);
  });

  it("同一 server 可两者共存：真入口进 launcher，非入口进 toolLauncher", () => {
    const s = server({
      id: "mixed",
      name: "Mixed",
      tools: [
        { ...uiTool("entry"), entrypoints: ["global"] },
        { ...uiTool("plain") },
      ],
    });
    expect(mcpLauncherEntries([s]).map((a) => a.mount)).toEqual([
      { kind: "mcp", serverId: "mixed", tool: "entry" },
    ]);
    expect(mcpToolLaunchers([s])[0].tools.map((t) => t.name)).toEqual(["plain"]);
  });

  it("visibility 含 \"model\"（或省略）⇒ agent 调得动 ⇒ 列；只有别的值 ⇒ 不列", () => {
    const s = server({
      id: "x",
      tools: [
        { ...uiTool("a"), visibility: ["model"] },
        { ...uiTool("b"), visibility: ["model", "app"] },
        { ...uiTool("c"), visibility: ["app"] },
      ],
    });
    expect(mcpToolLaunchers([s])[0].tools.map((t) => t.name)).toEqual(["a", "b"]);
  });

  it("门槛：没就绪 / 盘上没配置 ⇒ 不进（同 mcpWorkbenches 的口径）", () => {
    expect(
      mcpToolLaunchers([
        server({ id: "stopped", tools: [uiTool("t")], status: "stopped" }),
        server({ id: "failed", tools: [uiTool("t")], status: "failed" }),
        server({ id: "nocfg", tools: [uiTool("t")], configPresent: false }),
      ]),
    ).toEqual([]);
  });

  it("没 UI 的工具（没 uiResource）不进；uiResource 不是 ui:// 也不进", () => {
    const s = server({
      id: "x",
      tools: [
        { name: "plain" },
        { name: "weird", uiResource: "http://example.test/x" },
      ],
    });
    expect(mcpToolLaunchers([s])).toEqual([]);
  });

  it("★ required 从 inputSchema.required 取；desc 取 description 首行；没 schema ⇒ []", () => {
    const s = server({
      id: "x",
      tools: [
        {
          ...uiTool("a"),
          description: "Render a chart.\nSecond line for the model.",
          inputSchema: { type: "object", properties: {}, required: ["dataset", "yAxis"] },
        },
        { ...uiTool("b") },
        { ...uiTool("c"), inputSchema: { type: "object", required: "oops" } },
      ],
    });
    const tools = mcpToolLaunchers([s])[0].tools;
    expect(tools[0]).toEqual({
      name: "a",
      desc: "Render a chart.",
      required: ["dataset", "yAxis"],
    });
    expect(tools[1]).toEqual({ name: "b", desc: undefined, required: [] });
    // required 不是字符串数组（脏数据）⇒ []，不抛
    expect(tools[2]).toEqual({ name: "c", desc: undefined, required: [] });
  });

  it("server 没有 name ⇒ serverName 退回 id（不编一个）", () => {
    const s = server({ id: "x", name: "", tools: [uiTool("t")] });
    expect(mcpToolLaunchers([s])[0].serverName).toBe("x");
  });
});


describe("MCP App 图标 —— 优先级 / 安全筛 / 首字降级", () => {
  const ic = (src: string) => ({ src });

  it("★ tool.icons 优先于 server.icons；都没有 ⇒ 不带 iconUrl（退首字 badge）", () => {
    const s = server({
      id: "ex",
      name: "Excalidraw",
      icons: [ic("https://example.test/server.png")],
      tools: [{ ...uiTool("create_view"), icons: [ic("https://example.test/tool.png")] }],
    });
    expect(mcpWorkbenches([s])[0].iconUrl).toBe("https://example.test/tool.png");

    const onlyServer = server({
      id: "ex2",
      name: "Excalidraw",
      icons: [ic("https://example.test/server.png")],
      tools: [uiTool("create_view")],
    });
    expect(mcpWorkbenches([onlyServer])[0].iconUrl).toBe("https://example.test/server.png");

    const none = server({ id: "ex3", name: "Excalidraw", tools: [uiTool("create_view")] });
    const app = mcpWorkbenches([none])[0];
    expect(app.iconUrl).toBeUndefined();
    expect(app.badge).toBe("E");
  });

  it("⚠️ 不安全 / 坏的 icon 被跳过：坏 tool icon 退到 server icon；全坏 ⇒ 无 iconUrl", () => {
    const s = server({
      id: "x",
      name: "X",
      icons: [ic("javascript:alert(1)"), ic("https://example.test/ok.png")],
      tools: [
        { ...uiTool("draw"), icons: [ic("http://example.test/plain.png")] },
      ],
    });
    expect(mcpWorkbenches([s])[0].iconUrl).toBe("https://example.test/ok.png");

    const allBad = server({
      id: "y",
      name: "Y",
      icons: [ic("javascript:alert(1)"), ic("https://u:p@example.test/x.png"), ic("data:text/html,<b>")],
      tools: [{ ...uiTool("draw"), icons: [ic("file:///tmp/x.png")] }],
    });
    const app = mcpWorkbenches([allBad])[0];
    expect(app.iconUrl).toBeUndefined();
    expect(app.badge).toBe("Y");
  });

  it("安全筛：https / data:image 放行；http / javascript / file / 带凭证 拒绝", () => {
    expect(safeIconSrc("https://example.test/a.png")).toBe("https://example.test/a.png");
    expect(safeIconSrc("  https://example.test/a.png  ")).toBe("https://example.test/a.png");
    expect(safeIconSrc("data:image/png;base64,AAAA")).toBe("data:image/png;base64,AAAA");
    for (const bad of [
      "http://example.test/a.png",
      "javascript:alert(1)",
      "JaVaScRiPt:alert(1)",
      "file:///etc/passwd",
      "https://user:pass@example.test/a.png",
      "https://example.test@evil.test/a.png",
      "data:text/html,<script>alert(1)</script>",
      "",
      123 as unknown as string,
    ]) {
      expect(safeIconSrc(bad), `不该放行：${String(bad)}`).toBeUndefined();
    }
  });

  it("工具启动器的 server 级卡也拿 server icons（没有 ⇒ 不带 iconUrl，退 badge）", () => {
    const withIcon = server({
      id: "debug",
      name: "Debug",
      icons: [ic("https://example.test/debug.png")],
      tools: [uiTool("debug-tool")],
    });
    const g = mcpToolLaunchers([withIcon])[0];
    expect(g.iconUrl).toBe("https://example.test/debug.png");
    expect(g.badge).toBe("D");

    const without = server({ id: "debug2", name: "Debug", tools: [uiTool("debug-tool")] });
    expect(mcpToolLaunchers([without])[0].iconUrl).toBeUndefined();
  });
});
