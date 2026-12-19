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
  createBridge,
  feedPlan,
  feedTool,
  loopbackAlias,
  pushToolCall,
  requiredOf,
  resendLater,
  toolErrorOf,
  toolInfoOf,
  connectServer,
} from "./host";
import type { ServerConnection } from "./host";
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
  const conn: ServerConnection = { id: "demo", tools: [], uiTools: [] };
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
  const conn: ServerConnection = { id: "demo", tools: [], uiTools: [] };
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
  const conn: ServerConnection = { id: "demo", tools: [], uiTools: [] };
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
  const conn: ServerConnection = { id: "demo", tools: ["create_view"], uiTools: [] };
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
  const conn: ServerConnection = { id: "demo", tools: [], uiTools: [] };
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
