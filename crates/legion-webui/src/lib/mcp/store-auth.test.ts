/**
 * OAuth 授权的 store 层（#1058 阶段 3a-2）。
 *
 * ## 这里钉的四件事，全都是「两个出口会不一致」的形状
 *
 * | 判据 | 不做会怎样 |
 * |---|---|
 * | 拉不到状态时**不写 `idle`** | 拿「不知道」冒充「没登录过」⇒ 用户白跑一趟重新授权 |
 * | 开浏览器按 **URL** 去重，不按 id | 重新授权算出新地址，第二次就弹不出来了 |
 * | 重连是**边沿**触发 | 每秒轮询都重连 ⇒ 刷屏式重启 server |
 * | 断开之后**也要重连** | 界面说「未连接」，那条连接还握着旧 token 能用 |
 *
 * ## ⚠️ 红是谁给的
 *
 * 这些用例是**对着新实现**写的（旧实现里根本没有 auth）。所以「在旧代码上跑红」
 * 不适用 —— 红是**变异注入**给的，见 PR body。这是这个仓库对「新增能力」的
 * 既有口径（`store-polling.test.ts` 头部那段也是这么交代的）。
 */
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";

const h = vi.hoisted(() => ({
  /** 每个命令被调了几次、按调用顺序 */
  calls: [] as string[],
  /** `listMcpServers` 返回的内容 */
  installed: [] as unknown[],
  /** `mcpAuthStatus` 按 id 返回什么 */
  status: {} as Record<string, unknown>,
  /** 哪个命令要抛错 */
  throwing: new Set<string>(),
  /** `mcpRestartServer` 返回的那个 view（按 id） */
  restarted: {} as Record<string, unknown>,
  /** 每次 `openWithDefault` 收到的 path */
  opened: [] as string[],
  /** `mcpDisconnectAuth` 按 id 返回什么（撤销结果） */
  disconnected: {} as Record<string, unknown>,
  /** `mcpCancelAuth` 返回什么 */
  cancelOutcome: { kind: "cancelled" } as unknown,
}));

vi.mock("$lib/ipc", () => ({
  ipc: {
    call: async (cmd: string, args?: Record<string, unknown>) => {
      h.calls.push(cmd);
      if (h.throwing.has(cmd)) throw new Error(`${cmd} 炸了`);
      switch (cmd) {
        case "listMcpServers":
          return h.installed;
        case "mcpAuthStatus":
          return h.status[String(args?.id)] ?? { state: "idle" };
        case "mcpBeginAuth":
          return h.status[String(args?.id)] ?? { state: "idle" };
        case "mcpDisconnectAuth":
          return h.disconnected[String(args?.id)] ?? { removed: true, revocation: { kind: "revoked" } };
        case "mcpCancelAuth":
          return h.cancelOutcome;
        case "mcpRestartServer":
          return h.restarted[String(args?.id)] ?? { id: String(args?.id) };
        case "openWithDefault":
          h.opened.push(String(args?.path));
          return undefined;
        default:
          return [];
      }
    },
  },
}));

import { createMcpStore } from "./store.svelte";

/** 最小 server 夹具 —— 只造这一组用例关心的维度 */
function server(id: string, over: Record<string, unknown> = {}) {
  return {
    id,
    name: id,
    endpoint: "https://x/mcp",
    enabled: true,
    status: "ready",
    tools: [],
    uiResources: [],
    cost: null,
    capability: null,
    configPresent: true,
    ...over,
  };
}

/** 一个「tools/list 回 401」的 capability —— 界面「连接」按钮的依据 */
const NEEDS_AUTH = {
  fetched: false,
  needsAuth: true,
  declaresTools: true,
  loginEntry: "https://as.example.com/.well-known/oauth-protected-resource",
  error: "HTTP 401，需要登录",
};

const count = (cmd: string) => h.calls.filter((c) => c === cmd).length;

beforeEach(() => {
  vi.useFakeTimers();
  h.calls.length = 0;
  h.opened.length = 0;
  h.installed = [];
  h.status = {};
  h.restarted = {};
  h.throwing = new Set();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("revealInstalled —— 装完带用户去看刚装的那条", () => {
  /**
   * ⭐ 这是「安装流程顺畅化」的界面侧判据：装成功之后对话框关掉、跳「已安装」、
   * 把那条展开。三件事缺一件用户都得自己再找一遍。
   * 反面（旧行为）：停在发现页 / 收起状态 ⇒ 用户看不到刚装的，更找不到「连接」。
   */
  it("切到已安装视图 + 展开指定 id + 触发一次重拉", async () => {
    const store = createMcpStore();
    h.installed = [server("sentry-mcp", { capability: NEEDS_AUTH })];

    store.setView("hub");
    h.calls.length = 0; // 清掉 setView 之前的调用，只量 revealInstalled 自己发的

    store.revealInstalled("sentry-mcp");
    await vi.advanceTimersByTimeAsync(0);

    expect(store.view).toBe("installed");
    expect(store.expandedId).toBe("sentry-mcp");
    expect(
      count("listMcpServers"),
      "setView('installed') 会重拉 —— 那是『刚写的那条要看得见』的前提"
    ).toBe(1);
  });
});

describe("startAuthPolling —— 只问该问的人", () => {
  it("一个要登录的 server：每秒问一次它的票", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    const before = count("mcpAuthStatus");
    await vi.advanceTimersByTimeAsync(3000);
    stop();

    // 3 秒 ≈ 3 拍（多一拍少一拍都行，但必须 > 1）
    expect(count("mcpAuthStatus") - before).toBeGreaterThanOrEqual(2);
  });

  /*
   * ⚠️ 这条是**成本判据**，也是「别把无关的东西也算进去」。
   *
   * 一个工具都取到了的 server 票在不在，界面不关心 —— 每秒多问它一次
   * 就是白读一次盘。更要紧的是：问多了将来一定会有人把「有票」当成
   * 「工具能用」，而那是两个轴。
   */
  it("不需要登录的 server：一次都不问（别白读盘）", async () => {
    const store = createMcpStore();
    h.installed = [
      server("ok", {
        capability: {
          fetched: true,
          needsAuth: false,
          declaresTools: true,
          loginEntry: null,
          error: null,
        },
        tools: [{ name: "t1" }],
      }),
    ];

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(3000);
    stop();

    expect(count("mcpAuthStatus")).toBe(0);
  });

  it("不在「已安装」视图时一拍都不问（面板还活着但用户在看别的）", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];

    /*
     * ⚠️⚠️ **必须先装一次列表再切走**（第一版没这两行，于是这条用例
     * 实际测的是「`installed` 是空的」—— 那是个**永远成立**的条件，
     * 把 `view !== "installed"` 那个守卫整行删掉也照样绿。
     * 判据能被坏实现满足 = 没断言。变异 M12 就是这么揪出来的。）
     *
     * `setView("hub")` 不会拉列表（只有 `"installed"` 才拉）⇒ 不先装的话
     * `authWatchIds()` 返回空，测不测都一样。
     */
    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);
    store.setView("hub");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(3000);
    stop();

    expect(count("mcpAuthStatus")).toBe(0);
  });
});

describe("拿到授权地址 ⇒ 交给系统浏览器（按 URL 去重）", () => {
  const PENDING = {
    state: "pending",
    authUrl: "https://as.example.com/authorize?state=AA",
    expiresInSecs: 300,
  };

  it("首次拿到 pending ⇒ 开一次浏览器", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = PENDING;

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(1000);
    stop();

    expect(h.opened).toEqual([PENDING.authUrl]);
  });

  /*
   * ⚠️ 轮询每秒一拍，`pending` 会连着读到几十次。不去重的话
   * 就是每秒往用户屏幕上弹一个新标签页 —— 那不是「引导」，是骚扰。
   */
  it("同一个地址读十次，只开一次", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = PENDING;

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(10_000);
    stop();

    expect(h.opened.length).toBe(1);
  });

  /*
   * ⚠️ **按 URL 记，不按 id 记**。
   *
   * 重新授权会算出一段全新的 URL（新 `state`、新 `code_challenge`）。
   * 按 id 记的话第二次点了「重新授权」什么都不弹 —— 而用户正等着那个页面。
   */
  it("重新授权算出新地址 ⇒ 再开一次（按 URL 去重，不按 id）", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = PENDING;

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(1000);

    // 上一轮过期、用户点了「重新授权」⇒ 后端算出一段新的
    h.status["a"] = {
      state: "pending",
      authUrl: "https://as.example.com/authorize?state=BB",
      expiresInSecs: 300,
    };
    await vi.advanceTimersByTimeAsync(1000);
    stop();

    expect(h.opened).toEqual([
      PENDING.authUrl,
      "https://as.example.com/authorize?state=BB",
    ]);
  });

  it("开浏览器失败不算授权失败 —— 状态还是 pending，地址还在", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = PENDING;
    h.throwing.add("openWithDefault");

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(1000);
    stop();

    expect(store.authOf("a")).toEqual(PENDING);
  });
});

describe("票从无到有 ⇒ 重连一次（边沿，不是电平）", () => {
  const CONNECTED = { state: "connected", expiresAt: 1_800_000_000 };

  /*
   * ⚠️⚠️ 这条是整单最要紧的一条。
   *
   * 授权成功只是盘上多了一张票。此刻那条连接是**授权前**建的（手里没 token）
   * ⇒ 工具照样取不到。不重连的话，用户看到「已连接」+「取不到工具」——
   * 两个都对，合起来像坏了。
   */
  it("从 idle 变成 connected ⇒ 调一次 mcpRestartServer", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.restarted["a"] = server("a", {
      capability: { fetched: true, needsAuth: false, declaresTools: true, loginEntry: null, error: null },
      tools: [{ name: "t1" }],
    });

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(1000); // 这一拍还是 idle
    h.status["a"] = CONNECTED; // 用户在浏览器里点完了
    await vi.advanceTimersByTimeAsync(2000); // 后面还有两拍仍是 connected
    stop();

    expect(count("mcpRestartServer")).toBe(1);
  });

  /*
   * ⚠️ 电平触发（`next === connected` 就重连）等于**每秒重启一次 server**。
   * 那比不重连更糟：正在跑的调用全被打断。
   */
  it("一直是 connected ⇒ 一秒一次也不许反复重连", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = CONNECTED;

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(10_000);
    stop();

    // 第一拍是 idle→connected 那一次边沿，之后 9 拍都不许再调
    expect(count("mcpRestartServer")).toBe(1);
  });

  it("重连用 mcpRestartServer，不是 startMcpServer（那个对 Ready 短路）", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = CONNECTED;

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(2000);
    stop();

    expect(count("mcpRestartServer")).toBe(1);
    expect(count("startMcpServer")).toBe(0);
  });

  it("重连返回的那个 view 真的覆盖到列表里（工具出来了）", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = CONNECTED;
    h.restarted["a"] = server("a", {
      capability: { fetched: true, needsAuth: false, declaresTools: true, loginEntry: null, error: null },
      tools: [{ name: "t1" }, { name: "t2" }],
    });

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(2000);
    stop();

    const row = store.installed.find((s) => s.id === "a");
    expect(row?.tools.length).toBe(2);
    expect(row?.capability?.needsAuth).toBe(false);
  });
});

describe("拉不到状态 ≠ 没票", () => {
  /*
   * ⚠️ 这条是「静默失效」的典型：把「读不出来」写成 `idle`，
   * 界面就会说「这个 server 没登录过」—— 用户白跑一趟重新授权，
   * 而真相（文件坏了 / 权限不对 / IPC 挂了）一次都没被说出来。
   */
  it("mcpAuthStatus 抛错 ⇒ 不往 authStates 里写 idle", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.throwing.add("mcpAuthStatus");

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    const stop = store.startAuthPolling();
    await vi.advanceTimersByTimeAsync(2000);
    stop();

    expect(store.authOf("a")).toBe(null);
  });
});

describe("断开", () => {
  it("断开 = 删票 + 重连一次 + 重新读状态", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = { state: "connected", expiresAt: null };

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);
    await store.refreshAuth("a");
    expect(store.authOf("a")).toEqual({ state: "connected", expiresAt: null });

    // 断开之后盘上没票了
    h.status["a"] = { state: "idle" };
    /*
     * ⚠️ 这一步之前已经有过一次重连：`refreshAuth` 刚发现票在（idle→connected 那个边沿）。
     * 所以这里量的是**断开多出来的那一次**，不是总数 —— 量总数的话
     * 会把前面那条边沿算进来，从而在「断开不重连」的坏实现上也恰好是 1。
     */
    const beforeRestart = count("mcpRestartServer");
    await store.disconnectAuth("a");

    expect(count("mcpDisconnectAuth")).toBe(1);
    /*
     * ⚠️ 删票**不会**让那条已经连上的连接失效（它内存里还握着 token）。
     * 不重连的话：界面写着「未连接」，实际还能调 —— 下一次刷新一头雾水。
     */
    expect(count("mcpRestartServer")).toBe(beforeRestart + 1);
    expect(store.authOf("a")).toEqual({ state: "idle" });
  });

  /*
   * ⭐ **「对方那边撤了没」必须留下来。**
   *
   * 断开之后 `authOf` 已经是 `idle` —— 那个状态机里**没有位置**放这件事。
   * 不留的话，一个「本地删了、对方那边还挂着」的断开在界面上看起来
   * 跟「彻底断干净」一模一样，用户永远不会知道该去 provider 那边手动删。
   */
  it("断开把撤销结果留下来（对方没撤掉时要能说出来）", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = { state: "connected", expiresAt: null };
    h.disconnected["a"] = {
      removed: true,
      revocation: { kind: "notAttempted", detail: "这张票里没有撤销端点" },
    };

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);
    await store.refreshAuth("a");

    h.status["a"] = { state: "idle" };
    await store.disconnectAuth("a");

    expect(store.revocationOf("a")).toEqual({
      kind: "notAttempted",
      detail: "这张票里没有撤销端点",
    });
  });

  /* ⚠️ 反面控制：重新发起之后那句「上辈子」的消息必须消失。 */
  it("重新发起会清掉上一次断开的撤销消息", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = { state: "connected", expiresAt: null };

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);
    await store.refreshAuth("a");
    h.status["a"] = { state: "idle" };
    await store.disconnectAuth("a");
    expect(store.revocationOf("a")).not.toBe(null);

    h.status["a"] = { state: "starting" };
    await store.beginAuth("a");

    expect(store.revocationOf("a")).toBe(null);
  });
});

describe("cancelAuth", () => {
  /*
   * ⚠️ **这条守的是「界面别自己编状态」。**
   *
   * `authStates` 的写入只有一个出口（`refreshAuth`）—— 快通道实测那次
   * 「已连接但工具是空的」就是因为在 `beginAuth` 里多开了一个出口。
   * 取消如果手写一句 `authStates[id] = {state:"idle"}`，同样的形状会再来一次：
   * 后端其实没停（端口还占着），而界面已经假装回到了「要登录」。
   */
  it("取消 = 调后端 + 重新读状态，读不到时**不许**手写一个 idle", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = { state: "pending", authUrl: "https://as/authorize?x=1", expiresInSecs: 120 };

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);
    await store.refreshAuth("a");
    expect(store.authOf("a")?.state).toBe("pending");

    /*
     * ⚠️ 关键在「读不到」这一步。
     *
     * 手写 `authStates[id] = {state:"idle"}` 在**能读到时**是无害的
     * （下一拍就被 `refreshAuth` 覆盖），所以一条只看「最终状态」的用例
     * 抓不住它 —— 我第一版就是这么写的，变异打上去照样绿。
     *
     * 让它露头的是**读不到**：那一刻 `refreshAuth` 保持原值（不拿「不知道」
     * 冒充「没登录」），而手写那一行已经把界面翻成了「要登录」。
     * 于是后端还在等回调、界面说没有在跑的 —— 用户点了「连接」，
     * 后端幂等地返回同一个 pending，他会以为按钮坏了。
     */
    h.throwing.add("mcpAuthStatus");
    await store.cancelAuth("a");

    expect(count("mcpCancelAuth")).toBe(1);
    expect(store.authOf("a")?.state).toBe("pending");
  });

  /* ⚠️ `internal` 不许静默吞掉 —— 那是我们自己的 bug，用户该看见。 */
  it("取消撞上后端状态坏了 ⇒ 报出来，不当成「本来就没在跑」", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.cancelOutcome = { kind: "internal", detail: "状态表被毒化了" };

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    await store.cancelAuth("a");

    expect(store.authError).toContain("状态表被毒化了");
  });
});

describe("beginAuth", () => {
  /*
   * ⚠️ 「发起失败」与「授权断在哪一步」是两件事。
   *
   * 后者有 `stage` + `retryable`，界面能给出「断在换票，重新授权」。
   * 前者是**我们调不动后端**（注册表里没这个 id / 拿不到登录入口）——
   * 它没有「在哪里断」可言，编一个 `failed` 出来会让界面长出一个
   * 点了永远一样的「重新授权」按钮。
   */
  it("发起失败 ⇒ 只记一条可显示的错误，不编一个 failed 状态", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.throwing.add("mcpBeginAuth");

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    await store.beginAuth("a");

    expect(store.authOf("a")).toBe(null);
    expect(store.authError).toContain("mcpBeginAuth 炸了");
  });

  it("发起成功 ⇒ 状态进 authStates，并当场读一次（地址快的话直接能弹）", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = { state: "starting" };

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    await store.beginAuth("a");

    expect(count("mcpBeginAuth")).toBe(1);
    expect(store.authOf("a")).toEqual({ state: "starting" });
  });

  /*
   * ⚠️⚠️ **这条是快通道实测抓到的真 bug。**
   *
   * 第一版 `beginAuth` 把 `mcpBeginAuth` 的返回值直接写进 `authStates`，
   * 然后才调 `refreshAuth` —— 于是 `refreshAuth` 里 `prev` 已经是
   * `connected`，边沿被抹掉，`shouldReconnect` 返回 false，**重连不发生**。
   *
   * 真机症状（快通道复现）：点了「连接」→ 界面写「已连接」→ 工具仍然一个都没有。
   * 两个都对，合起来像坏了。
   *
   * ⚠️ 上面那条用例（`starting`）恰好绕过了它 —— 那正是「判据能被坏实现满足」
   * 的另一种形态：**挑了个没覆盖边沿的场景**。所以这条必须单独存在。
   */
  it("begin 直接返回 connected ⇒ 照样触发重连（边沿不能被 begin 的返回值吃掉）", async () => {
    const store = createMcpStore();
    h.installed = [server("a", { capability: NEEDS_AUTH })];
    h.status["a"] = { state: "connected", expiresAt: null };
    h.restarted["a"] = server("a", {
      capability: { fetched: true, needsAuth: false, declaresTools: true, loginEntry: null, error: null },
      tools: [{ name: "t1" }],
    });

    store.setView("installed");
    await vi.advanceTimersByTimeAsync(0);

    await store.beginAuth("a");

    expect(count("mcpRestartServer")).toBe(1);
    expect(store.installed.find((s) => s.id === "a")?.tools.length).toBe(1);
  });
});
