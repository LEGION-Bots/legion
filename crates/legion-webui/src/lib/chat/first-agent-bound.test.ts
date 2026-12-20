/**
 * ⭐ **#886 的回归闸门** —— 「建完第一个 agent 后聊天那一路必须真的绑上」
 *
 * # 这个 bug 是什么（一句话）
 *
 * 「当前伙伴」有两个状态源，只有一个是全的：`wb.view.agent` 有人写，
 * `chat.agentId` 只有 `loadMessages()` 会写 —— 而创建 agent 两条调用路都没走。
 * 结果：界面看起来全对，用户打的字被 `console.error` 后静默丢弃。
 *
 * # 这个文件守三层
 *
 * | 层 | 守什么 | 怎么守 |
 * |---|---|---|
 * | ① 判据 | `agentToSyncChat()` 的真值表 | 纯函数单测（穷举边界） |
 * | ② 行为 | 建完 agent ⇒ 真能投递 | 真 store + 真 wire，只 mock IPC 边界 |
 * | ③ 接线 | 启动链早退**不许**再把事件层一起关掉 | 扫 `App.svelte` / `wire.ts` 源码 |
 *
 * ③ 是这次排查发现的**额外一层**：修之前 `if (!first) return` 后面挂着
 * `wireEvents()` / `chat.connect()` / `murmur.connect()` 三件事 —— 全新安装时
 * 一件都没装。所以即使补上 `chat.agentId`，**回复也收不到**（流没订阅）。
 * 只修 ①② 而不修 ③，用户会从「说了没反应」变成「说了有气泡、永远等不到回复」。
 *
 * # ⚠️ 折损（说清楚）
 *
 * `App.svelte` 的启动 IIFE 是组件内闭包，全仓没有组件测试基建
 * （100 个 `*.test.ts`、0 个 `.svelte.test.ts`、没有 testing-library）。
 * 所以 ② 里那个 `boot()` / `syncChat()` 是**照抄启动链的判定**（标注了原文行号），
 * 而**判据本身**（`agentToSyncChat`）是真实现 —— 不是抄的。
 * ③ 用源码扫描补上「抄的那两行跟真文件没走偏」这一层。
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 dock.test.ts）
import { readFileSync } from "node:fs";
import { ipc } from "$lib/ipc";
import type { DiscoveredAgent } from "$lib/ipc/contract";
import { createBus } from "$lib/events/bus";
import { wireEvents } from "$lib/events/wire";
import { createChatStore } from "./chatStore.svelte";
import { createWorkbenchStore } from "$lib/workbench/store.svelte";
import { agentToSyncChat } from "./follow-view-agent";

// ══════════════════════════════════════════════════════════════════
// ① 判据真值表（纯函数）
// ══════════════════════════════════════════════════════════════════

describe("① `agentToSyncChat()` 真值表", () => {
  it("界面有伙伴、聊天根本没绑（本 bug）→ 补上", () => {
    expect(agentToSyncChat("newbie", "")).toBe("newbie");
  });

  it("界面有伙伴、聊天绑在**别人**身上 → 改成它", () => {
    expect(agentToSyncChat("b", "a")).toBe("b");
  });

  it("已经一致 → 什么都不做（幂等；切人时会被调两次）", () => {
    expect(agentToSyncChat("a", "a")).toBeNull();
  });

  it("界面没有当前伙伴（空 profiles）→ 什么都不做，**且不回落成空串**", () => {
    expect(agentToSyncChat(undefined, "")).toBeNull();
    // ⚠️ 这条单列：回落成 "" 会让调用方以为「绑好了」，而实际上没有对象
    expect(agentToSyncChat(undefined, "")).not.toBe("");
  });

  it("界面空了、聊天还绑着旧的 → 不动（切走不该抹掉聊天状态）", () => {
    expect(agentToSyncChat(undefined, "a")).toBeNull();
  });
});

// ══════════════════════════════════════════════════════════════════
// ② 行为：真 store + 真 wire，只 mock IPC
// ══════════════════════════════════════════════════════════════════

type Call = { name: string; args: unknown };

/** 模拟 `~/.legion/profiles/` 里有什么 —— 全新安装就是空数组 */
let disk: DiscoveredAgent[] = [];
let calls: Call[] = [];

const mkProfile = (id: string, name = id): DiscoveredAgent =>
  ({ id, name, home: `/tmp/profiles/${id}` }) as DiscoveredAgent;

beforeEach(() => {
  disk = [];
  calls = [];
  vi.spyOn(ipc, "call").mockImplementation((async (name: string, args: unknown) => {
    calls.push({ name, args });
    if (name === "listAgents") {
      return { root: "/tmp/profiles", agents: disk.map((a) => ({ ...a })) };
    }
    if (name === "createAgent") {
      const a = args as { id: string; nickname?: string };
      disk = [...disk, mkProfile(a.id, a.nickname || a.id)];
      return { ok: true };
    }
    if (name === "agentGetRecentTurns") return [];
    if (name === "agentSubmitMessage") return { ok: true };
    if (name === "setActiveAgent") return null;
    return null;
  }) as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

const submitted = () => calls.filter((c) => c.name === "agentSubmitMessage");
const fetchedTurns = () => calls.filter((c) => c.name === "agentGetRecentTurns");

function makeApp() {
  const wb = createWorkbenchStore();
  const chat = createChatStore();
  const bus = createBus();

  // `App.svelte:357` —— `loadMessages()` 的第一行，也是本 bug 的落点
  const loadMessages = async (agentId: string) => {
    chat.setAgent(agentId);
    await ipc.call("agentGetRecentTurns", { agentId });
  };

  const unwire = wireEvents({
    bus,
    chat,
    wb,
    say: () => {},
    runtimes: {
      close: () => {},
      releaseAgent: () => {},
      setHostEventHandler: () => {},
    },
    setWorkbenchContext: () => {},
  });

  /**
   * 模拟 `App.svelte` 那个 `$effect` 跑一次。
   *
   * ⚠️ 判据用的是**真实现** `agentToSyncChat`（不是这里重写的），
   *    所以这条测的是「判据 + 真 store」的组合。
   */
  const syncChat = () => {
    const target = agentToSyncChat(wb.view.agent?.id, chat.agentId);
    if (target) void loadMessages(target);
    return target;
  };

  return { wb, chat, bus, loadMessages, syncChat, unwire };
}

/**
 * 照抄 `App.svelte:410-505` 的启动链（与 agent 有关的部分）。
 *
 * 返回 `earlyReturned` 表示走了「一个 agent 都没有」那条 early return。
 */
async function boot(app: ReturnType<typeof makeApp>) {
  await app.wb.loadAgents(); // :416

  const first = app.wb.view.agent; // :458
  if (!first) return { earlyReturned: true as const }; // :459-462

  app.chat.setAgent(first.id); // :463
  await app.loadMessages(app.wb.view.agent!.id); // :502-504
  return { earlyReturned: false as const };
}

/** 照抄 `PartnersSection.doCreate()` 里跟列表有关的那两行（`:680` / `:716`） */
async function createAgent(app: ReturnType<typeof makeApp>, id: string, nickname: string) {
  await ipc.call("createAgent", { id, nickname });
  await app.wb.loadAgents();
}

describe("② 全新安装 → 建第一个 agent（BUG 本体）", () => {
  it("启动早退后，跟随器把 `chat.agentId` 补上", async () => {
    const app = makeApp();
    const r = await boot(app);
    expect(r.earlyReturned).toBe(true);
    expect(app.chat.agentId).toBe("");

    await createAgent(app, "newbie", "小新");
    // 界面这一侧本来就是对的（loadAgents 的自动选中）
    expect(app.wb.view.agent?.id).toBe("newbie");

    // ⭐ 跟随器补上 —— 修之前这里恒为 ""
    app.syncChat();
    expect(app.chat.agentId).toBe("newbie");
  });

  it("⭐⭐ **用户打的那句话真的发出去了**（本 bug 的直接反证）", async () => {
    const app = makeApp();
    await boot(app);
    await createAgent(app, "newbie", "小新");
    app.syncChat();

    app.chat.send("你好？");

    // 修之前：0 次（消息被 console.error 丢掉）
    // = 服务端「当天 0 次 /llm-gw/、0 次 chat/completions」在前端这一侧的形状
    expect(submitted()).toHaveLength(1);
    expect(submitted()[0].args).toMatchObject({ agentId: "newbie", text: "你好？" });
  });

  it("跟随器是幂等的：重复跑不会重复拉库", async () => {
    const app = makeApp();
    await boot(app);
    await createAgent(app, "newbie", "小新");
    app.syncChat();

    const before = fetchedTurns().length;
    expect(app.syncChat()).toBeNull(); // 第二次：判据说「什么都不用做」
    await Promise.resolve(); // 放掉可能的微任务
    expect(fetchedTurns().length).toBe(before);
  });

  it("建**第二**个 agent 不会把聊天抢过去（`view` 不变就不动）", async () => {
    const app = makeApp();
    await boot(app);
    await createAgent(app, "first", "第一个");
    app.syncChat();
    expect(app.chat.agentId).toBe("first");

    await createAgent(app, "second", "第二个");
    // loadAgents 发现「当前选中的还在」⇒ 不会改 activeAgentId
    expect(app.wb.view.agent?.id).toBe("first");
    app.syncChat();
    expect(app.chat.agentId).toBe("first");
  });
});

describe("② 回归：已有 agent 的老路径不变", () => {
  it("启动时就有一个 agent ⇒ 照旧绑上", async () => {
    disk = [mkProfile("old", "老朋友")];
    const app = makeApp();
    const r = await boot(app);

    expect(r.earlyReturned).toBe(false);
    expect(app.chat.agentId).toBe("old");
    app.chat.send("hi");
    expect(submitted()).toHaveLength(1);
  });

  it("⭐ 点侧栏切人：**聊天跟着切**（现在由跟随器负责）", async () => {
    disk = [mkProfile("a", "A"), mkProfile("b", "B")];
    const app = makeApp();
    await boot(app);
    expect(app.chat.agentId).toBe("a");

    // 用户点侧栏里的 b —— `App.svelte:773` 发的就是这个事件
    app.bus.emit({ type: "agent/select", agentId: "b" });
    // wire 只改 view；聊天那一路由跟随器补
    expect(app.wb.view.agent?.id).toBe("b");
    app.syncChat();

    expect(app.chat.agentId).toBe("b");
    app.chat.send("跟 b 说话");
    expect(submitted()[0].args).toMatchObject({ agentId: "b" });
  });

  it("点**当前**那个：什么都不发生（不重复拉库、不重复释放）", async () => {
    disk = [mkProfile("a", "A")];
    const app = makeApp();
    await boot(app);
    const before = fetchedTurns().length;

    app.bus.emit({ type: "agent/select", agentId: "a" });
    expect(app.syncChat()).toBeNull();
    await Promise.resolve();

    expect(app.chat.agentId).toBe("a");
    expect(fetchedTurns().length).toBe(before);
  });
});

// ══════════════════════════════════════════════════════════════════
// ③ 接线闸门：启动链早退不许把事件层一起关掉
// ══════════════════════════════════════════════════════════════════

/**
 * 扫源码断言（不需要跑起来，CI 就红）。
 *
 * 为什么非要有这一层：`App.svelte` 的启动链没法在 vitest 里跑（没有组件测试基建），
 * 上面 ② 里那个 `boot()` 是照抄的。抄的东西会跟真文件走偏 —— 这一层就是防走偏的。
 */
describe("③ 接线闸门（扫源码，不需要运行）", () => {
  /*
   * ⚠️ 用 `import.meta.url` 相对定位，不用 `process.cwd()`：
   *    vitest 的 cwd 在不同 runner 上不一定是包根（CI 里跑过 == 踩过）。
   */
  const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

  /**
   * 把注释剔掉 —— 否则注释里提到这些名字会假绿/假红。
   *
   * ⚠️ 必须**块注释也剔**：这个仓的 JSDoc 很厚，`wire.ts` 里就有
   *    "这里原来还有 `loadMessages`" 这种叙述句。只剔 `//` 会把它们当代码。
   *    （第一版就是这么报的假红 —— 判据本身没量。）
   */
  const stripComments = (src: string) =>
    src
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .split("\n")
      .map((l) => l.replace(/\/\/.*$/, ""))
      .join("\n");

  it("⭐⭐ `wireEvents()` / `chat.connect()` / `murmur.connect()` 都在 `if (!first)` **之前**", () => {
    const src = stripComments(read("../../App.svelte"));

    const earlyIdx = src.indexOf("if (!first) {");
    expect(earlyIdx, "找不到 `if (!first)` —— 启动链被改过？").toBeGreaterThan(-1);

    const wireIdx = src.indexOf("wireEvents({");
    const chatConnIdx = src.indexOf("chat.connect()");
    const murmurConnIdx = src.indexOf("murmur.connect()");

    for (const [name, idx] of [
      ["wireEvents()", wireIdx],
      ["chat.connect()", chatConnIdx],
      ["murmur.connect()", murmurConnIdx],
    ] as const) {
      expect(idx, `找不到 ${name}`).toBeGreaterThan(-1);
      expect(
        idx,
        `${name} 在 \`if (!first) return\` 之后 —— 全新安装（0 个 agent）时它不会跑（#886 的三重故障）`,
      ).toBeLessThan(earlyIdx);
    }
  });

  it("⭐ early return 分支里必须置 `bootFinished = true`", () => {
    const src = stripComments(read("../../App.svelte"));
    const earlyIdx = src.indexOf("if (!first) {");
    const retIdx = src.indexOf("return;", earlyIdx);
    const branch = src.slice(earlyIdx, retIdx);

    expect(
      branch.includes("bootFinished = true"),
      "early return 前没开放行 —— 用户建完 agent 后跟随器永远不会工作",
    ).toBe(true);
  });

  it("跟随器确实存在，且依赖里没有 `chat.agentId`（防止自己触发自己）", () => {
    const src = stripComments(read("../../App.svelte"));
    expect(src).toContain("agentToSyncChat(");
    // 关键：读 chat.agentId 必须在 untrack 里
    expect(src).toMatch(/untrack\(\(\) => chat\.agentId\)/);
  });

  it("⭐ `wire.ts` 里**不许**再有 `loadMessages` 调用（切会话只有一个入口）", () => {
    const src = stripComments(read("../events/wire.ts"));
    expect(
      src.includes("loadMessages"),
      "wire.ts 又调 loadMessages 了 —— 两条路径必然有一条漏（#886 就是这么漏的）",
    ).toBe(false);
  });
});
