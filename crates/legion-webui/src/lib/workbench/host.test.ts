/**
 * 沙箱代理地址的单测 —— ⚠️ **这条守的是一个踩过两次的真坑**。
 *
 * ## 坑是什么（2026-11-02 实测）
 *
 * `sandboxProxyUrl()` 要返回「跟宿主不同源」的地址，做法是拿回环别名互换：
 *
 *     http://localhost:1420   ≠   http://127.0.0.1:1420      ← 两个 origin ✓
 *
 * 上一版换的是 `localhost ↔ [::1]`。**那是错的** ——
 * **vite dev 只监听 IPv4**：
 *
 * ```text
 * $ lsof -nP -iTCP:1420 -sTCP:LISTEN
 * TCP 127.0.0.1:1420 (LISTEN)          ← 只有 IPv4
 *
 * $ curl http://127.0.0.1:1420/sandbox.html  → 200
 * $ curl http://[::1]:1420/sandbox.html      → 000
 * ```
 *
 * 后果：沙箱 iframe 加载失败，界面报
 * **「工作台挂载失败 —— 沙箱容器 5s 内没有报 ready」**。
 *
 * ⚠️ **那个报错在骗人**：读起来像「沙箱容器内部没握手」，
 * 实际是**入口压根没通**。入口不通和内部故障的症状一模一样。
 *
 * ## 为什么这个坑值得写单测
 *
 * `skill mcp-app-dev` §3 坑① **早就记了这条**（连 `lsof` + `curl` 的验证命令都写了），
 * 但**代码里没修** —— 结论存在文档，防线不存在代码。
 *
 * ⇒ 判据：**能靠测试守住的，不靠注释提醒**。
 * 注释没人读；测试会红。
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  /** `ipc.call` 的替身 —— `feedTool` 的 isError 行为靠它验（#1627 B） */
  call: vi.fn(),
}));

vi.mock("$lib/ipc", () => ({ ipc: { call: h.call } }));

import {
  FALLBACK_IFRAME_SANDBOX,
  appCallable,
  connectServer,
  containerDimensionsOf,
  contextTextOf,
  createBridge,
  feedPlan,
  feedTool,
  loopbackAlias,
  openLinkDecision,
  pushToolCall,
  requiredOf,
  resendLater,
  sandboxProxyUrl,
  toolErrorOf,
  toolInfoOf,
  VIEW_LOG_MAX_CHARS,
  VIEW_LOG_PER_WINDOW,
  VIEW_LOG_WINDOW_MS,
  viewLogLevel,
  wantFrameBorder,
  watchContainerSize,
} from "./host";
import type { HostEvent, ServerConnection } from "./host";
import type { McpUiStyles } from "@modelcontextprotocol/ext-apps/app-bridge";
import { McpUiHostContextSchema } from "@modelcontextprotocol/ext-apps/app-bridge";

describe("loopbackAlias —— 回环别名互换（沙箱要跟宿主不同源）", () => {
  it("localhost → 127.0.0.1", () => {
    expect(loopbackAlias("localhost")).toBe("127.0.0.1");
  });

  it("127.0.0.1 → localhost", () => {
    expect(loopbackAlias("127.0.0.1")).toBe("localhost");
  });

  /**
   * ⭐⭐ **核心断言**：绝不返回 IPv6 字面量。
   *
   * vite dev 只听 IPv4，`[::1]` 连不上 ⇒ 沙箱 iframe 加载失败
   * ⇒ 界面报「沙箱容器 5s 内没有报 ready」（假报错，实际是入口没通）。
   */
  it("⚠️ 绝不返回 IPv6 字面量（vite 只听 IPv4）", () => {
    for (const host of ["localhost", "127.0.0.1", "[::1]", "::1", "example.com"]) {
      const got = loopbackAlias(host);
      // 第二个参数是失败消息（vitest 支持）
      expect(
        got ?? "",
        `loopbackAlias("${host}") 返回了 ${got} —— IPv6 在 vite dev 下连不上`
      ).not.toContain("::");
    }
  });

  /**
   * ⭐ 返回值必须**真的不同**（否则「不同源」这个前提就没了，
   * 沙箱隔离白做）。
   */
  it("别名必须跟传入的不一样（否则同源，隔离失效）", () => {
    for (const host of ["localhost", "127.0.0.1"]) {
      expect(loopbackAlias(host)).not.toBe(host);
    }
  });

  /** 没有第二个别名可用时给 null（调用方降级），**不要硬编一个像样的地址** */
  it("其它主机名返回 null（生产 / 局域网没有第二个别名）", () => {
    for (const host of ["tauri.localhost", "192.168.1.10", "example.com", ""]) {
      expect(loopbackAlias(host)).toBeNull();
    }
  });
});

/**
 * ⭐⭐ 显示模式（#1617 阶段 2）：**displayMode 由「面」决定**，不由 App 选。
 *
 * ## 为什么值得单测（2026-12-19 真机踩的）
 *
 * 右栏 tab 里的 Excalidraw 点 Edit 没反应 —— 因为 `createBridge` 把
 * `displayMode: "inline"` 写死了（跟 App 在哪个面无关），而 AppBridge 的默认
 * `ui/request-display-mode` 处理器回的是「当前 hostContext.displayMode」
 * （SDK 文档原话）⇒ App 收到 `{mode:"inline"}` ⇒ 按返回值写回状态 ⇒ 不动。
 *
 * 另外：Excalidraw 的 bundle **不读** `getHostContext().displayMode`，只在
 * `onhostcontextchanged` 里更新（它把状态硬编码初始成 "inline"）⇒ 光在
 * ui/initialize 回包里宣告 fullscreen 不够，握手完还得补推一条通知。
 */
describe("显示模式由「面」决定（#1617 阶段 2）", () => {
  const conn: ServerConnection = { id: "demo", tools: [], toolVisibility: {}, uiTools: [] };
  /** 样式表要 76 个键齐全（省略不传会去读 DOM）—— 测试不关心色板，给个空壳 */
  const noStyles = {} as McpUiStyles;

  /**
   * ⚠️ 读的是 AppBridge 实例上的私有字段 `_hostContext`（vitest 跑的是未压缩的
   * SDK 源码）—— 它就是 `ui/initialize` 回包里带给 App 的那张 hostContext。
   * 只断言 `DISPLAY_OF` 表等于没验「表真的接到 bridge 上了」。
   */
  const hostContextOf = (bridge: ReturnType<typeof createBridge>) =>
    (
      bridge as unknown as {
        _hostContext: { displayMode: string; availableDisplayModes: string[] };
      }
    )._hostContext;

  it("dock 面：hostContext 宣告 displayMode=fullscreen，available 只有 fullscreen（pip 不声明）", () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    const ctx = hostContextOf(bridge);
    expect(ctx.displayMode).toBe("fullscreen");
    expect(ctx.availableDisplayModes).toEqual(["fullscreen"]);
  });

  it("⭐ Excalidraw 的 Edit = requestDisplayMode({mode:'fullscreen'}) ⇒ 回 fullscreen", async () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    expect(bridge.onrequestdisplaymode, "createBridge 没注册 onrequestdisplaymode").toBeTruthy();
    const got = await bridge.onrequestdisplaymode!({ mode: "fullscreen" }, {} as never);
    expect(got).toEqual({ mode: "fullscreen" });
  });

  it("dock 面请求 inline / pip 也回 fullscreen（不降档）", async () => {
    for (const mode of ["inline", "pip"] as const) {
      const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
      const got = await bridge.onrequestdisplaymode!({ mode }, {} as never);
      expect(got).toEqual({ mode: "fullscreen" });
    }
  });

  it("⭐ initialized 之后补推 host-context-changed.displayMode（Excalidraw 不读初始 hostContext.displayMode）", () => {
    const ac = new AbortController();
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles, ac.signal);
    const sent: unknown[] = [];
    // 出站通知截下来（不真连 transport）
    bridge.sendHostContextChange = async (p) => {
      sent.push(p);
    };
    // 触发 SDK 的 initialized 事件分发。⚠️ attachView 用的是 `oninitialized`
    // 单处理器（setter），这边挂的是 `addEventListener("initialized")` 多监听器 ——
    // 所以必须走 dispatch 才能证明 listener 真的挂上了，不能只调 oninitialized。
    (
      bridge as unknown as { _events: { dispatch: (n: string, p: unknown) => void } }
    )._events.dispatch("initialized", {});
    expect(sent).toEqual([{ displayMode: "fullscreen" }]);
    // 定时重发（#1627 C）的计时器收掉 —— 别让它们活过这个用例
    ac.abort();
  });
});

/**
 * ⭐⭐ #1630：`hostContext.toolInfo` —— App 靠它知道自己是被哪个入口工具带出来的。
 *
 * 规范（`McpUiHostContext.toolInfo`）：`{ id?, tool: Tool }`，`tool` 是**完整 MCP Tool 定义**。
 *
 * - 不填 ⇒ App 永远不知道入口工具是哪个（`origin/main` 上 grep `toolInfo` 零命中）
 * - 填坏了 ⇒ App 端解析 `ui/initialize` 回包失败，整条 App 起不来
 *   （SDK 的 Tool schema 要求 `inputSchema.type === "object"`）⇒ 所以用 SDK 自己的
 *   `McpUiHostContextSchema` 验一遍，不只断言字段名。
 */
describe("#1630 —— hostContext.toolInfo（入口工具定义交给 App）", () => {
  const conn: ServerConnection = { id: "demo", tools: [], toolVisibility: {}, uiTools: [] };
  const noStyles = {} as McpUiStyles;
  /** Excalidraw 的 create_view 的形（tools/list 原文的口径） */
  const excalidrawTool = {
    name: "create_view",
    description: "Create an Excalidraw view",
    inputSchema: {
      type: "object",
      properties: { elements: { type: "string" } },
      required: ["elements"],
    },
    resourceUri: "ui://excalidraw/mcp-app.html",
    required: ["elements"],
  };
  const hostContextOf = (bridge: ReturnType<typeof createBridge>) =>
    (bridge as unknown as { _hostContext: Record<string, unknown> })._hostContext;

  it("toolInfo = 入口工具的完整定义（name / description / inputSchema）；不给 id", () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles, undefined, excalidrawTool);
    const ctx = hostContextOf(bridge);
    expect(ctx.toolInfo).toEqual({
      tool: {
        name: "create_view",
        description: "Create an Excalidraw view",
        inputSchema: excalidrawTool.inputSchema,
      },
    });
    // id 是 tools/call 的 JSON-RPC id —— 前端从来没有，不编一个假的
    expect("id" in (ctx.toolInfo as object)).toBe(false);
    expect(McpUiHostContextSchema.safeParse(ctx).success).toBe(true);
  });

  it("inputSchema 不是对象 / 不是 object 类型 ⇒ 归一化（原字段不丢），且过得了 SDK schema", () => {
    for (const bad of [undefined, null, "x", 5, [], {}, { type: "string" }]) {
      const info = toolInfoOf({ ...excalidrawTool, inputSchema: bad });
      expect((info.tool.inputSchema as { type: string }).type).toBe("object");
      expect(McpUiHostContextSchema.safeParse({ toolInfo: info }).success).toBe(true);
    }
    // 对象形状：typo 的 type 被强制成 object，其余字段原样保留
    const kept = toolInfoOf({
      ...excalidrawTool,
      inputSchema: { type: "string", properties: { a: {} } },
    });
    expect((kept.tool.inputSchema as Record<string, unknown>).properties).toEqual({ a: {} });
  });

  it("没传入口工具 ⇒ hostContext 里没有 toolInfo 这个键（老行为不变）", () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    expect("toolInfo" in hostContextOf(bridge)).toBe(false);
  });

  it("⭐ initialized 后补推的 host-context-changed 也带 toolInfo（onhostcontextchanged 注册晚于 initialized）", () => {
    const ac = new AbortController();
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles, ac.signal, excalidrawTool);
    const sent: unknown[] = [];
    bridge.sendHostContextChange = async (p) => {
      sent.push(p);
    };
    (
      bridge as unknown as { _events: { dispatch: (n: string, p: unknown) => void } }
    )._events.dispatch("initialized", {});
    expect(sent).toEqual([{ displayMode: "fullscreen", toolInfo: toolInfoOf(excalidrawTool) }]);
    expect(McpUiHostContextSchema.safeParse(sent[0]).success).toBe(true);
    ac.abort();
  });

  it("connectServer：uiTools 带上 description / inputSchema（toolInfo 的来源，别在映射里被丢掉）", async () => {
    h.call.mockResolvedValueOnce([
      {
        id: "Excalidraw",
        name: "Excalidraw",
        status: "ready",
        tools: [
          {
            name: "create_view",
            description: "Create an Excalidraw view",
            inputSchema: { type: "object", properties: { elements: { type: "string" } }, required: ["elements"] },
            uiResource: "ui://excalidraw/mcp-app.html",
          },
          { name: "read_me", inputSchema: { type: "object" } },
        ],
      },
    ]);
    const c = await connectServer("Excalidraw", () => {});
    expect(c.uiTools).toHaveLength(1);
    expect(c.uiTools[0]).toMatchObject({
      name: "create_view",
      resourceUri: "ui://excalidraw/mcp-app.html",
      required: ["elements"],
      description: "Create an Excalidraw view",
      inputSchema: { type: "object", properties: { elements: { type: "string" } }, required: ["elements"] },
    });
  });
});

/**
 * ⭐⭐ 阶段 3（带真 elements 打开 App）：`pushToolCall` = 把**对话里那次**调用的
 * args / result 推给 App，**不调 server**。
 *
 * 对比 `feedTool`：那条是拿 `{}` 去 `callMcpTool`（对 Excalidraw 的 `create_view`
 * 回 -32602）—— 种子路径不能再调一次工具（会新建 checkpoint / 又报一次错）。
 */
describe("pushToolCall —— 推那次真实调用，不重调 server", () => {
  const conn: ServerConnection = { id: "demo", tools: [], toolVisibility: {}, uiTools: [] };
  const noStyles = {} as McpUiStyles;

  it("sendToolInput.arguments = 那次调用的 args；sendToolResult = 那次调用的 result", () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    const sent: unknown[] = [];
    bridge.sendToolInput = ((p: unknown) => {
      sent.push(["input", p]);
    }) as never;
    bridge.sendToolResult = ((p: unknown) => {
      sent.push(["result", p]);
    }) as never;

    const args = { elements: '[{"type":"rectangle","id":"r1"}]' };
    const result = {
      content: [{ type: "text", text: "Diagram displayed!" }],
      structuredContent: { checkpointId: "abc" },
    };
    pushToolCall(bridge, args, result, () => {});

    expect(sent).toEqual([
      ["input", { arguments: args }],
      ["result", result],
    ]);
  });
});

/**
 * ⭐⭐ #1627 的四步：A 无种子不拿 `{}` 撞 server / B isError 不能标 ready /
 * C 握手后定时重发（handler 注册晚于 initialized，ONE_SHOT 不缓存）。
 *
 * 每条都守一个「不修就静默失败」的点：
 * - `requiredOf` 写错 ⇒ 该走空态的去调 server（`-32602`）或该调的不调（别的 App 空白）
 * - `toolErrorOf` 写错 ⇒ isError 被吞成 ready（真机：一片灰、没报错）
 * - 重发写错 ⇒ Excalidraw 的 ontoolresult 收不到（有种子也灰）
 */
describe("#1627 A —— requiredOf：入口工具的必填参数", () => {
  it("取 inputSchema.required 里的字段名（Excalidraw：create_view.minimum required = ['elements']）", () => {
    expect(requiredOf({ type: "object", properties: { elements: {} }, required: ["elements"] })).toEqual(
      ["elements"],
    );
  });

  it("没有 required / 不是数组 / schema 不是对象 ⇒ []（照旧 feedTool({})）", () => {
    expect(requiredOf({ type: "object", properties: {} })).toEqual([]);
    expect(requiredOf({ required: "elements" })).toEqual([]);
    expect(requiredOf(null)).toEqual([]);
    expect(requiredOf(undefined)).toEqual([]);
    expect(requiredOf("x")).toEqual([]);
  });

  it("数组里非字符串的项丢掉（外部 server 说了算，别崩）", () => {
    expect(requiredOf({ required: ["a", 1, null, "b"] })).toEqual(["a", "b"]);
  });

  it("⭐ feedPlan：有种子 ⇒ seed（不管 required）；无种子 + 有必填 ⇒ empty；无必填 ⇒ feed", () => {
    // Excalidraw：没种子 + create_view 要 elements ⇒ 走空态，**不调 server**
    expect(feedPlan(false, ["elements"])).toBe("empty");
    // 有种子（对话里真调过）⇒ 推那次，不重调
    expect(feedPlan(true, ["elements"])).toBe("seed");
    // 入口工具没有必填参数 ⇒ 老路（拿 {} 调一次）
    expect(feedPlan(false, [])).toBe("feed");
    expect(feedPlan(true, [])).toBe("seed");
  });
});

describe("#1627 B —— toolErrorOf / feedTool 不把 isError 当成成功", () => {
  const conn: ServerConnection = { id: "demo", tools: ["create_view"], toolVisibility: {}, uiTools: [] };
  const noStyles = {} as McpUiStyles;

  beforeEach(() => {
    h.call.mockReset();
  });

  it("toolErrorOf：isError===true ⇒ 取 text 块原文；其它一律 null", () => {
    expect(
      toolErrorOf({
        isError: true,
        content: [{ type: "text", text: "MCP error -32602: elements …" }],
      }),
    ).toBe("MCP error -32602: elements …");
    expect(toolErrorOf({ content: [{ type: "text", text: "ok" }] })).toBeNull();
    expect(toolErrorOf({ isError: false, content: [] })).toBeNull();
    expect(toolErrorOf(null)).toBeNull();
    expect(toolErrorOf("x")).toBeNull();
  });

  it("isError 但没有正文 ⇒ 给一句兜底（不能是空串 —— 空错误文案屏幕上看不见）", () => {
    expect(toolErrorOf({ isError: true, content: [] })).toMatch(/isError/);
  });

  it("⭐ feedTool：result.isError===true ⇒ 抛错（让 sync 标 error），且**不推** tool-result", async () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    const sent: unknown[] = [];
    bridge.sendToolInput = ((p: unknown) => {
      sent.push(["input", p]);
    }) as never;
    bridge.sendToolResult = ((p: unknown) => {
      sent.push(["result", p]);
    }) as never;
    h.call.mockResolvedValue({
      isError: true,
      content: [{ type: "text", text: "MCP error -32602: Input validation error" }],
    });

    await expect(feedTool(conn, bridge, "create_view", {}, () => {})).rejects.toThrow(
      "MCP error -32602: Input validation error",
    );
    // 推了 tool-input（标准 MUST），但结果没推 —— 界面不该拿到一条“成功”的结果
    expect(sent.filter((x) => Array.isArray(x) && x[0] === "result")).toEqual([]);
  });

  it("feedTool：正常结果照旧推 tool-result，不抛", async () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    const sent: unknown[] = [];
    bridge.sendToolInput = (() => {}) as never;
    bridge.sendToolResult = ((p: unknown) => {
      sent.push(p);
    }) as never;
    const ok = { content: [{ type: "text", text: "ok" }] };
    h.call.mockResolvedValue(ok);
    await feedTool(conn, bridge, "create_view", {}, () => {});
    expect(sent).toEqual([ok]);
  });
});

describe("#1627 C —— 握手之后定时重发（handler 注册晚于 initialized）", () => {
  const conn: ServerConnection = { id: "demo", tools: [], toolVisibility: {}, uiTools: [] };
  const noStyles = {} as McpUiStyles;

  afterEach(() => {
    vi.useRealTimers();
  });

  it("resendLater：按时刻重跑 fn；取消后不再跑", () => {
    vi.useFakeTimers();
    let n = 0;
    const stop = resendLater(() => {
      n++;
    }, { onError: () => {}, delays: [150, 500, 1500] });
    expect(n).toBe(0);
    vi.advanceTimersByTime(150);
    expect(n).toBe(1);
    vi.advanceTimersByTime(350);
    expect(n).toBe(2);
    stop();
    vi.advanceTimersByTime(5000);
    expect(n).toBe(2);
  });

  it("fn 抛错 ⇒ onError 收到（不许静默吞）", () => {
    vi.useFakeTimers();
    const errs: unknown[] = [];
    resendLater(
      () => {
        throw new Error("boom");
      },
      { onError: (e) => errs.push(e), delays: [10] },
    );
    vi.advanceTimersByTime(10);
    expect(errs.map((e) => (e as Error).message)).toEqual(["boom"]);
  });

  it("⭐ createBridge：initialized 当场推一次 + 按 RESEND_DELAYS_MS 再推三次；abort 后不推了", () => {
    vi.useFakeTimers();
    const ac = new AbortController();
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles, ac.signal);
    const sent: unknown[] = [];
    bridge.sendHostContextChange = async (p) => {
      sent.push(p);
    };
    (
      bridge as unknown as { _events: { dispatch: (n: string, p: unknown) => void } }
    )._events.dispatch("initialized", {});
    expect(sent.length).toBe(1);
    vi.advanceTimersByTime(150);
    expect(sent.length).toBe(2);
    vi.advanceTimersByTime(350);
    expect(sent.length).toBe(3);
    vi.advanceTimersByTime(1000);
    expect(sent.length).toBe(4);
    // 推出去的都是 displayMode=fullscreen（dock 面）
    expect(sent.every((p) => (p as { displayMode?: string }).displayMode === "fullscreen")).toBe(
      true,
    );
  });

  it("abort 之后不再重发（bridge 卸了，别再往 iframe 里打）", () => {
    vi.useFakeTimers();
    const ac = new AbortController();
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles, ac.signal);
    const sent: unknown[] = [];
    bridge.sendHostContextChange = async (p) => {
      sent.push(p);
    };
    (
      bridge as unknown as { _events: { dispatch: (n: string, p: unknown) => void } }
    )._events.dispatch("initialized", {});
    expect(sent.length).toBe(1);
    ac.abort();
    vi.advanceTimersByTime(5000);
    expect(sent.length).toBe(1);
  });
});

/**
 * ⭐⭐ #146 ①：`ui/open-link` 的判据 —— View 传什么就开什么 ⇒ 任何工作台（含第三方）
 * 都能把用户的浏览器引到任意 URL。规范允许 host 拒（`Policy violation` / `Invalid URL`）。
 */
describe("#146 ① —— openLinkDecision（ui/open-link 只放 https）", () => {
  it("https 放行（真 Excalidraw 的菜单 / export_to_excalidraw 回来的都是 https）", () => {
    for (const u of [
      "https://excalidraw.com/#json=abc",
      "https://github.com/excalidraw/excalidraw",
      "https://plus.excalidraw.com?utm_source=mcp_app_menu",
      "https://discord.gg/UexuTaE",
    ]) {
      expect(openLinkDecision(u).ok, u).toBe(true);
    }
  });

  it("⚠️ 非 https 一律拒：javascript: / data: / file: / tauri: / http:", () => {
    for (const u of [
      "javascript:alert(1)",
      "data:text/html,<script>alert(1)</script>",
      "file:///etc/passwd",
      "tauri://localhost/index.html",
      "http://example.com/",
    ]) {
      const d = openLinkDecision(u);
      expect(d.ok, u).toBe(false);
      expect(d.ok ? "" : d.reason).toContain("https");
    }
  });

  it("不是合法 URL（空串 / 相对路径 / 没协议）⇒ 拒", () => {
    for (const u of ["", "example.com", "/index.html", "https://"]) {
      expect(openLinkDecision(u).ok, JSON.stringify(u)).toBe(false);
    }
  });

  it("⭐ userinfo 诱导（https://bank.com@evil.com）⇒ 拒", () => {
    for (const u of ["https://bank.com@evil.com/", "https://user:pass@evil.com/"]) {
      const d = openLinkDecision(u);
      expect(d.ok, u).toBe(false);
      expect(d.ok ? "" : d.reason).toContain("userinfo");
    }
  });
});

describe("#146 ① —— onopenlink：拒绝回 isError，放行走 openWithDefault（#1721）", () => {
  const noStyles = {} as McpUiStyles;
  const conn: ServerConnection = { id: "demo", tools: [], toolVisibility: {}, uiTools: [] };

  beforeEach(() => {
    h.call.mockReset();
  });

  afterEach(() => {
    vi.unstubAllGlobals();
  });

  it("⭐ javascript: / http: 链接 ⇒ 不调 window.open、不 emit open-link、回 isError", async () => {
    const opened: string[] = [];
    // 这本题跑在 node 环境（没有 window）⇒ 用 stubGlobal 顶一个
    vi.stubGlobal("window", {
      open: (u: unknown) => {
        opened.push(String(u));
        return null;
      },
    });
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);

    const r1 = await bridge.onopenlink!({ url: "javascript:alert(1)" }, {} as never);
    const r2 = await bridge.onopenlink!({ url: "http://example.com/" }, {} as never);

    expect(r1).toEqual({ isError: true });
    expect(r2).toEqual({ isError: true });
    expect(opened).toEqual([]);
    expect(events.some((e) => e.type === "open-link")).toBe(false);
    // 拒绝分支不碰 openWithDefault（不放行就不该打开）
    expect(h.call).not.toHaveBeenCalled();
    // 拒了要留痕（日志里能看见理由）
    expect(events.some((e) => e.type === "log" && e.text.includes("拒绝打开链接"))).toBe(true);
  });

  it("⭐ https 放行 ⇒ 走 openWithDefault 交给系统浏览器，不再 window.open（#1721）", async () => {
    const opened: string[] = [];
    vi.stubGlobal("window", {
      open: (u: unknown) => {
        opened.push(String(u));
        return null;
      },
    });
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);

    const url = "https://github.com/excalidraw/excalidraw";
    const r = await bridge.onopenlink!({ url }, {} as never);

    expect(r).toEqual({});
    // 核心判据：交给系统浏览器（Tauri WebView 里 window.open("_blank") 点了没反应）
    expect(h.call).toHaveBeenCalledWith("openWithDefault", { path: url });
    // window.open 不再被调用 —— 这条把「假绿」钉死
    expect(opened).toEqual([]);
    expect(events.some((e) => e.type === "open-link")).toBe(true);
  });
});

/**
 * ⭐⭐ #146 ②：`tools/call` 侧的 visibility —— 规范 MUST：
 * *Host MUST reject `tools/call` requests from apps for tools that don't include "app"*。
 */
describe("#146 ② —— appCallable 真值表（App 只能调含 \"app\" 的工具）", () => {
  it("没声明 / 含 app ⇒ 放行；只含 model / 空数组 ⇒ 拒", () => {
    expect(appCallable(undefined)).toBe(true);
    expect(appCallable(["app"])).toBe(true);
    expect(appCallable(["model", "app"])).toBe(true);
    expect(appCallable(["future", "app"])).toBe(true);
    expect(appCallable(["model"])).toBe(false);
    expect(appCallable([])).toBe(false);
  });
});

describe("#146 ② —— oncalltool 按 visibility 拒绝 / 放行", () => {
  const noStyles = {} as McpUiStyles;

  beforeEach(() => {
    h.call.mockReset();
  });

  it("⭐ visibility=['model'] ⇒ 抛错，且**不调** callMcpTool（App 知道名字也调不了）", async () => {
    const conn: ServerConnection = {
      id: "demo",
      tools: ["only_model"],
      toolVisibility: { only_model: ["model"] },
      uiTools: [],
    };
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    await expect(
      bridge.oncalltool!({ name: "only_model", arguments: {} }, {} as never),
    ).rejects.toThrow(/visibility/);
    expect(h.call).not.toHaveBeenCalled();
  });

  it("visibility=['app'] ⇒ 放行并转发（Excalidraw 的 export_to_excalidraw / save_checkpoint 走这条）", async () => {
    const conn: ServerConnection = {
      id: "Excalidraw",
      tools: ["export_to_excalidraw"],
      toolVisibility: { export_to_excalidraw: ["app"] },
      uiTools: [],
    };
    h.call.mockResolvedValue({ content: [{ type: "text", text: "https://excalidraw.com/#json=x" }] });
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);

    const r = await bridge.oncalltool!(
      { name: "export_to_excalidraw", arguments: { json: "{}" } },
      {} as never,
    );

    expect(r).toEqual({ content: [{ type: "text", text: "https://excalidraw.com/#json=x" }] });
    expect(h.call).toHaveBeenCalledWith("callMcpTool", {
      id: "Excalidraw",
      tool: "export_to_excalidraw",
      args: { json: "{}" },
    });
  });

  it("没声明（toolVisibility 里没这条）⇒ 照旧转发（规范默认 [\"model\",\"app\"]）", async () => {
    const conn: ServerConnection = { id: "demo", tools: ["create_view"], toolVisibility: {}, uiTools: [] };
    h.call.mockResolvedValue({ content: [] });
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);

    await bridge.oncalltool!({ name: "create_view", arguments: {} }, {} as never);

    expect(h.call).toHaveBeenCalledWith("callMcpTool", {
      id: "demo",
      tool: "create_view",
      args: {},
    });
  });

  it("connectServer：把 view.tools[].visibility 原样带进 toolVisibility（没声明 ⇒ undefined）", async () => {
    h.call.mockResolvedValueOnce([
      {
        id: "Excalidraw",
        name: "Excalidraw",
        status: "ready",
        tools: [
          { name: "create_view", uiResource: "ui://excalidraw/mcp-app.html", visibility: ["model", "app"] },
          { name: "read_me" },
          { name: "export_to_excalidraw", visibility: ["app"] },
        ],
      },
    ]);
    const c = await connectServer("Excalidraw", () => {});
    expect(c.toolVisibility).toEqual({
      create_view: ["model", "app"],
      export_to_excalidraw: ["app"],
    });
    expect(c.toolVisibility.read_me).toBeUndefined();
  });
});

/**
 * ⭐⭐ #146 / G8：生产（tauri）没有第二源 ⇒ 靠不透明源隔离；`sandboxProxyUrl` 只在
 * http(s) 下成立。
 */
describe("#146 / G8 —— sandboxProxyUrl 只认 http(s)；降级路径用不透明源", () => {
  it("dev：http://localhost:1420 → http://127.0.0.1:1420/sandbox.html（不同源）", () => {
    expect(sandboxProxyUrl({ protocol: "http:", hostname: "localhost", port: "1420" })).toBe(
      "http://127.0.0.1:1420/sandbox.html",
    );
  });

  it("dev 反向：127.0.0.1 → localhost", () => {
    expect(sandboxProxyUrl({ protocol: "http:", hostname: "127.0.0.1", port: "1420" })).toBe(
      "http://localhost:1420/sandbox.html",
    );
  });

  it("⭐ 生产 macOS：tauri://localhost 的 hostname 也叫 localhost ⇒ 必须 null（别算出 tauri://127.0.0.1）", () => {
    expect(sandboxProxyUrl({ protocol: "tauri:", hostname: "localhost", port: "" })).toBeNull();
  });

  it("生产 Windows：http://tauri.localhost 没有别名 ⇒ null", () => {
    expect(sandboxProxyUrl({ protocol: "http:", hostname: "tauri.localhost", port: "" })).toBeNull();
  });

  it("⚠️ 降级路径的 sandbox 不含 allow-same-origin（不透明源才算隔离）", () => {
    expect(FALLBACK_IFRAME_SANDBOX).toContain("allow-scripts");
    expect(FALLBACK_IFRAME_SANDBOX).not.toContain("allow-same-origin");
  });
});

/**
 * ⭐ G10：尺寸协商 —— `containerDimensions` / `size-changed` / `prefersBorder`。
 *
 * 规范（apps.mdx §Container Dimensions）把尺寸分三档：固定（`width`/`height`，宿主控）、
 * 灵活（`maxHeight`/`maxWidth`，View 控）、无界（都不给）。dock 面是 fullscreen
 * （`DISPLAY_OF`，iframe `flex:1` 填满右栏）⇒ 宿主控尺寸 ⇒ 该报**固定**。
 *
 * 之前写死 `{ maxHeight: 6000 }`（灵活）、`size-changed` 收到了不用、`prefersBorder`
 * 过了线没人读。
 */
describe("G10 —— 尺寸协商（containerDimensions / size-changed / prefersBorder）", () => {
  const conn: ServerConnection = { id: "demo", tools: [], toolVisibility: {}, uiTools: [] };
  const noStyles = {} as McpUiStyles;
  const hostContextOf = (bridge: ReturnType<typeof createBridge>) =>
    (
      bridge as unknown as {
        _hostContext: { containerDimensions?: Record<string, number> };
      }
    )._hostContext;

  it("containerDimensionsOf：量到了 ⇒ 固定 {width,height}（宿主控尺寸）", () => {
    expect(containerDimensionsOf({ width: 619, height: 761 })).toEqual({ width: 619, height: 761 });
  });

  it("⚠️ 量不到（缺 / 0）⇒ 退回老口径 { maxHeight: 6000 }，绝不报 0×0", () => {
    expect(containerDimensionsOf(undefined)).toEqual({ maxHeight: 6000 });
    expect(containerDimensionsOf({ width: 0, height: 761 })).toEqual({ maxHeight: 6000 });
    expect(containerDimensionsOf({ width: 619, height: 0 })).toEqual({ maxHeight: 6000 });
  });

  it("⭐ createBridge：量到的尺寸报进 hostContext.containerDimensions（不是 maxHeight）", () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles, undefined, undefined, {
      width: 619,
      height: 761,
    });
    const ctx = hostContextOf(bridge);
    expect(ctx.containerDimensions).toEqual({ width: 619, height: 761 });
    // 过 SDK 自己的 schema（别塞一个 SDK 不认的形状给 View）
    expect(McpUiHostContextSchema.safeParse(ctx).success).toBe(true);
  });

  it("createBridge：没传容器（量不到）⇒ 老口径 maxHeight 6000（不把 0×0 报给 App）", () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    expect(hostContextOf(bridge).containerDimensions).toEqual({ maxHeight: 6000 });
  });

  it("⭐ size-changed 收得到：emit 出 {type:'size', width, height}", () => {
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);
    (
      bridge as unknown as { _events: { dispatch: (n: string, p: unknown) => void } }
    )._events.dispatch("sizechange", { width: 640, height: 480 });
    expect(events).toContainEqual({ type: "size", width: 640, height: 480 });
  });

  it("⭐ watchContainerSize：尺寸变了才推 containerDimensions（局部通知），同尺寸不推；dispose 后断开", () => {
    const cbs: Array<() => void> = [];
    let disconnected = 0;
    class FakeRO {
      constructor(cb: () => void) {
        cbs.push(cb);
      }
      observe() {}
      disconnect() {
        disconnected += 1;
      }
    }
    vi.stubGlobal("ResizeObserver", FakeRO);
    try {
      const sent: unknown[] = [];
      const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
      bridge.sendHostContextChange = (p) => {
        sent.push(p);
      };
      const el = { clientWidth: 700, clientHeight: 500 } as unknown as Element;
      const stop = watchContainerSize(bridge, el, () => {});
      expect(cbs.length, "watchContainerSize 没装 ResizeObserver").toBe(1);

      cbs[0]();
      expect(sent).toEqual([{ containerDimensions: { width: 700, height: 500 } }]);

      // 同一尺寸再触发不推（拖拽 / 缩放会连发几十次）
      cbs[0]();
      expect(sent.length).toBe(1);

      (el as unknown as { clientWidth: number }).clientWidth = 800;
      cbs[0]();
      expect(sent.length).toBe(2);
      expect(sent[1]).toEqual({ containerDimensions: { width: 800, height: 500 } });

      stop();
      expect(disconnected).toBe(1);
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("watchContainerSize：没有 ResizeObserver 的环境 ⇒ 不装、返回空取消函数（不炸）", () => {
    vi.stubGlobal("ResizeObserver", undefined);
    try {
      const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
      const stop = watchContainerSize(bridge, { clientWidth: 1, clientHeight: 1 } as unknown as Element, () => {});
      expect(() => stop()).not.toThrow();
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("wantFrameBorder：只有 true 画；false / 省略 / null ⇒ 不画（宿主对「省略」的选择）", () => {
    expect(wantFrameBorder(true)).toBe(true);
    expect(wantFrameBorder(false)).toBe(false);
    expect(wantFrameBorder(undefined)).toBe(false);
    expect(wantFrameBorder(null)).toBe(false);
  });
});

/**
 * ⭐ #1668 后续（2026-12-20）—— `ui/update-model-context` 里的图：
 * **落盘 + 写路径**，不把 base64 灌进 prompt。
 *
 * 真机踩到的病：只带图的 `Update (Image)` 被旧 `textOf()` 吃成空串，
 * 空串带着更大的 seq 把用户刚填的快照整条**静默清掉**。
 */
describe("#1668 后续 —— update-model-context：所有 modality 都落盘写文字路径，读不出就别覆盖", () => {
  const conn: ServerConnection = { id: "demo", tools: [], toolVisibility: {}, uiTools: [] };
  const noStyles = {} as McpUiStyles;
  const ABS = "/Users/x/.legion/attachments/2026-12-20/legion-wb-1.png";

  it("⭐ image 块 ⇒ 调 saveWorkbenchBlob（带 mimeType）落盘；快照里写路径（base64 不进 prompt）", async () => {
    const save = vi.fn().mockResolvedValue(ABS);
    const text = await contextTextOf(
      { content: [{ type: "image", data: "QUJD", mimeType: "image/png" }] },
      save,
    );
    expect(save).toHaveBeenCalledWith("QUJD", "image/png");
    expect(text).toBe(`![工作台图片](${ABS})`);
    expect(text).not.toContain("QUJD");
  });

  it("text + image ⇒ 两样都在（按 content 块顺序）", async () => {
    const save = vi.fn().mockResolvedValue(ABS);
    const text = await contextTextOf(
      {
        content: [
          { type: "text", text: "现在看的是销售报表" },
          { type: "image", data: "QUJD", mimeType: "image/png" },
        ],
      },
      save,
    );
    expect(text).toContain("现在看的是销售报表");
    expect(text).toContain(`![工作台图片](${ABS})`);
    expect(text.indexOf("报表")).toBeLessThan(text.indexOf("![工作台图片]"));
  });

  it("⭐ audio 块 ⇒ 落盘、快照里写 `工作台音频：<路径>`（base64 不进 prompt）", async () => {
    const save = vi.fn().mockResolvedValue("/Users/x/.legion/attachments/2026-12-20/legion-wb-2.ogg");
    const text = await contextTextOf(
      { content: [{ type: "audio", data: "T2dnUw==", mimeType: "audio/ogg" }] },
      save,
    );
    expect(save).toHaveBeenCalledWith("T2dnUw==", "audio/ogg");
    expect(text).toBe("工作台音频：/Users/x/.legion/attachments/2026-12-20/legion-wb-2.ogg");
    expect(text).not.toContain("T2dnUw==");
  });

  it("⭐ resource 带 text ⇒ 文本进快照（带 uri），不落盘", async () => {
    const save = vi.fn();
    const text = await contextTextOf(
      {
        content: [
          {
            type: "resource",
            resource: { uri: "ui://demo/data", mimeType: "text/plain", text: "hello" },
          },
        ],
      },
      save,
    );
    expect(save).not.toHaveBeenCalled();
    expect(text).toBe("工作台资源 ui://demo/data：hello");
  });

  it("⭐ resource 带 blob ⇒ 落盘写路径", async () => {
    const save = vi.fn().mockResolvedValue(ABS);
    const text = await contextTextOf(
      {
        content: [
          { type: "resource", resource: { uri: "ui://demo/file", mimeType: "application/pdf", blob: "JVBERi0=" } },
        ],
      },
      save,
    );
    expect(save).toHaveBeenCalledWith("JVBERi0=", "application/pdf");
    expect(text).toBe(`工作台资源 ui://demo/file：${ABS}`);
  });

  it("resource 只有 uri ⇒ 写 uri", async () => {
    const save = vi.fn();
    const text = await contextTextOf(
      { content: [{ type: "resource", resource: { uri: "ui://demo/only" } }] },
      save,
    );
    expect(save).not.toHaveBeenCalled();
    expect(text).toBe("工作台资源：ui://demo/only");
  });

  it("⭐ resource_link ⇒ 写 uri（+ name）", async () => {
    const save = vi.fn();
    const text = await contextTextOf(
      { content: [{ type: "resource_link", uri: "file:///tmp/report.pdf", name: "report.pdf" }] },
      save,
    );
    expect(save).not.toHaveBeenCalled();
    expect(text).toBe("工作台资源链接：file:///tmp/report.pdf（report.pdf）");
    const bare = await contextTextOf({ content: [{ type: "resource_link", uri: "https://x/y" }] }, save);
    expect(bare).toBe("工作台资源链接：https://x/y");
  });

  it("structuredContent 真读：JSON 进快照（声明了的就得真被消费）", async () => {
    const save = vi.fn();
    const text = await contextTextOf({ structuredContent: { view: "chart", range: "24h" } }, save);
    expect(save).not.toHaveBeenCalled();
    expect(JSON.parse(text)).toEqual({ view: "chart", range: "24h" });
  });

  it("⭐ 读不出内容（空 content / 不认识的块 / 空数据）⇒ 返回空串（调用方不得拿它覆盖旧快照）", async () => {
    const save = vi.fn();
    expect(await contextTextOf({ content: [] }, save)).toBe("");
    expect(await contextTextOf({ content: [{ type: "video", data: "x" }] }, save)).toBe("");
    expect(await contextTextOf({ content: [{ type: "text", text: "  " }] }, save)).toBe("");
    // base64 是空串 ⇒ 当没给（不落 0 字节文件、不写占位）
    expect(await contextTextOf({ content: [{ type: "image", data: "" }] }, save)).toBe("");
    expect(await contextTextOf({ content: [{ type: "audio", data: "" }] }, save)).toBe("");
    expect(save).not.toHaveBeenCalled();
  });

  it("落盘失败 ⇒ 写一句失败提示（仍然 emit）—— 不静默丢，也不假装成功", async () => {
    const logs: string[] = [];
    const save = vi.fn().mockRejectedValue(new Error("磁盘满了"));
    const text = await contextTextOf(
      { content: [{ type: "image", data: "QUJD", mimeType: "image/png" }] },
      save,
      (m) => logs.push(m),
    );
    expect(text).toContain("落盘失败");
    expect(text).not.toContain("QUJD");
    expect(logs.some((l) => l.includes("落盘失败"))).toBe(true);
  });

  it("⭐ 走 bridge：image ⇒ ipc 叫 saveWorkbenchBlob（带 mimeType），emit 的 text 是路径", async () => {
    h.call.mockReset();
    h.call.mockResolvedValueOnce(ABS);
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);
    await bridge.onupdatemodelcontext!(
      { content: [{ type: "image", data: "QUJD", mimeType: "image/png" }] },
      {} as never,
    );
    expect(h.call).toHaveBeenCalledWith("saveWorkbenchBlob", {
      dataBase64: "QUJD",
      mimeType: "image/png",
    });
    const ctx = events.filter((e): e is Extract<HostEvent, { type: "context" }> => e.type === "context");
    expect(ctx).toHaveLength(1);
    expect(ctx[0].text).toBe(`![工作台图片](${ABS})`);
  });

  it("⭐ 走 bridge：resource_link 也走通（不走 IPC 的块不该碰 ipc）", async () => {
    h.call.mockReset();
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);
    await bridge.onupdatemodelcontext!(
      { content: [{ type: "resource_link", uri: "ui://demo/x", name: "x" }] },
      {} as never,
    );
    expect(h.call).not.toHaveBeenCalled();
    const ctx = events.filter((e): e is Extract<HostEvent, { type: "context" }> => e.type === "context");
    expect(ctx.map((e) => e.text)).toEqual(["工作台资源链接：ui://demo/x（x）"]);
  });

  it("⭐ 走 bridge：读不出内容的那次上报**不 emit context**（旧快照不被空串抹掉）", async () => {
    h.call.mockReset();
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);
    await bridge.onupdatemodelcontext!({ content: [] }, {} as never);
    await bridge.onupdatemodelcontext!({ content: [{ type: "text", text: "   " }] }, {} as never);
    expect(events.filter((e) => e.type === "context")).toEqual([]);
    expect(
      events.some((e) => e.type === "log" && e.text.includes("保留旧快照")),
      "不覆盖也得留下痕迹（日志里能看见为什么）",
    ).toBe(true);
  });

  it("声明里六种 modality 都在（否则先看能力的 View 根本不会发）", () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    const caps = (
      bridge as unknown as {
        _hostCapabilities?: { updateModelContext?: Record<string, unknown> };
      }
    )._hostCapabilities;
    expect(caps?.updateModelContext).toBeTruthy();
    // 规范 SupportedContentBlockModalities 的全部六个键
    expect(Object.keys(caps!.updateModelContext!).sort()).toEqual(
      ["audio", "image", "resource", "resourceLink", "structuredContent", "text"].sort(),
    );
  });
});

/**
 * ⭐⭐ #1677：`hostCapabilities` 补 `message` / `logging` 两个声明。
 *
 * 两件事必须分开验（这是本单的全部要点）：
 *   ① 声明**在** —— 守规矩的 View（先查 `getHostCapabilities()?.message`）才会发；
 *   ② 声明里的每个 modality 都有**真实消费者** —— 没消费的别声明（假承诺）。
 */
describe("#1677 —— hostCapabilities：message / logging", () => {
  const conn: ServerConnection = { id: "demo", tools: [], toolVisibility: {}, uiTools: [] };
  const noStyles = {} as McpUiStyles;

  beforeEach(() => {
    h.call.mockReset();
    h.call.mockResolvedValue(undefined);
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  it("声明：logging 在，message 在且**只有 text**（onmessage 的 textOf 只取 text 块）", () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    const caps = bridge.getCapabilities();
    expect(caps.logging).toEqual({});
    expect(caps.message).toBeTruthy();
    expect(Object.keys(caps.message!)).toEqual(["text"]);
  });

  it("守规矩的 View：先查 getHostCapabilities().message → 有 ⇒ 发 → 进 message 事件", async () => {
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);
    if (bridge.getCapabilities().message) {
      await bridge.onmessage!(
        { role: "user", content: [{ type: "text", text: "Hello from debug app!" }] },
        {} as never,
      );
    }
    expect(events.filter((e) => e.type === "message")).toEqual([
      { type: "message", role: "user", text: "Hello from debug app!" },
    ]);
  });

  it("logging：拆开 level / logger / data，面板与宿主日志都写了", () => {
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);
    bridge.onloggingmessage!({ level: "warning", logger: "debug-app", data: { step: 3 } });
    const line = events.find(
      (e): e is Extract<HostEvent, { type: "log" }> => e.type === "log" && e.text.includes("View 日志"),
    );
    expect(line?.text).toContain("[warning] debug-app");
    expect(line?.text).toContain('{"step":3}');
    // 宿主日志：走 logWrite（前端日志的单一出口）
    expect(h.call).toHaveBeenCalledWith("logWrite", {
      level: "warn",
      msg: expect.stringContaining("View 日志"),
      fields: expect.objectContaining({
        viewLevel: "warning",
        viewLogger: "debug-app",
        data: '{"step":3}',
        truncated: false,
      }),
    });
    // 不进对话、不进模型上下文
    expect(events.filter((e) => e.type === "message" || e.type === "context")).toEqual([]);
  });

  it("data 超长被截断并注明原长（不可信 HTML 不能把一条日志变几十 KB）", () => {
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);
    const big = "x".repeat(VIEW_LOG_MAX_CHARS + 50);
    bridge.onloggingmessage!({ level: "info", data: big });
    const line = events.find(
      (e): e is Extract<HostEvent, { type: "log" }> => e.type === "log" && e.text.includes("View 日志"),
    );
    expect(line?.text).toContain(`截断，原 ${big.length} 字符`);
    expect(line!.text.length).toBeLessThan(VIEW_LOG_MAX_CHARS + 200);
  });

  it("限流：窗口内最多记 VIEW_LOG_PER_WINDOW 条，超出的只计数；翻篇后补一条「丢弃 N 条」", () => {
    vi.useFakeTimers();
    const events: HostEvent[] = [];
    const bridge = createBridge(conn, (e) => events.push(e), "1.0.0", "dock", noStyles);
    const logs = () =>
      events.filter((e): e is Extract<HostEvent, { type: "log" }> => e.type === "log").map((e) => e.text);
    for (let i = 0; i < VIEW_LOG_PER_WINDOW + 5; i++) {
      bridge.onloggingmessage!({ level: "info", data: i });
    }
    expect(logs().filter((t) => t.includes("View 日志 ["))).toHaveLength(VIEW_LOG_PER_WINDOW);
    expect(logs().some((t) => t.includes("丢弃"))).toBe(false);
    // 下一个窗口的第一条：先把上个窗口丢的 5 条汇总出来
    vi.advanceTimersByTime(VIEW_LOG_WINDOW_MS);
    bridge.onloggingmessage!({ level: "info", data: "next-window" });
    const after = logs();
    expect(after.some((t) => t.includes("丢弃了上个窗口的 5 条"))).toBe(true);
    expect(after.some((t) => t.includes("next-window"))).toBe(true);
    // 宿主日志里只有 20 条 view log，没有被洪水灌满
    expect(h.call.mock.calls.filter((c) => c[0] === "logWrite")).toHaveLength(VIEW_LOG_PER_WINDOW + 1);
  });

  it("level 非法 / 缺字段都不抛（不可信 View：类型可能不对）", () => {
    const bridge = createBridge(conn, () => {}, "1.0.0", "dock", noStyles);
    expect(() =>
      bridge.onloggingmessage!({ level: 123 as never, logger: null as never, data: undefined }),
    ).not.toThrow();
  });
});

describe("#1677 —— viewLogLevel 真值表（MCP 8 档 → 前端 logger 5 档）", () => {
  it("critical / alert / emergency → error；warning → warn；debug → debug；info / notice / 认不出 → info", () => {
    expect(viewLogLevel("emergency")).toBe("error");
    expect(viewLogLevel("alert")).toBe("error");
    expect(viewLogLevel("critical")).toBe("error");
    expect(viewLogLevel("error")).toBe("error");
    expect(viewLogLevel("warning")).toBe("warn");
    expect(viewLogLevel("debug")).toBe("debug");
    expect(viewLogLevel("info")).toBe("info");
    expect(viewLogLevel("notice")).toBe("info");
    expect(viewLogLevel(undefined)).toBe("info");
    expect(viewLogLevel("something-else")).toBe("info");
  });
});
