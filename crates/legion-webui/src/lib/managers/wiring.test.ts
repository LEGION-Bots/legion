/**
 * ⭐ **#1366 的回归闸门** —— 「平台 managers 必须在 App 根上真的被装配一次」
 *
 * # 这个 bug 是什么（一句话）
 *
 * `managers.svelte.ts` 的注释写着「在 `App.svelte` 里调一次」、
 * `ManagersPanel` 的注释写着「由 `App.svelte` 在根上创建一次」——
 * **两处都在描述一个从没发生过的调用**。全仓 `initManagers` 零调用点。
 *
 * 症状不是崩，是**静默变空**：`TodoDrawer` 拉归属候选时 `getManagers()` 抛，
 * `catch` 吞成 `console.error` ⇒ `realAgentIds` 永远是 `[]` ⇒
 * 下拉只剩「未指派 / 我」两项，**选不到任何 agent**（用户 2026-12-04 截图报的）。
 *
 * # 这个文件守三层
 *
 * | 层 | 守什么 | 怎么守 |
 * |---|---|---|
 * | ① 判据 | 没 init 就取 ⇒ **报错而不是空壳** | 全新模块实例上真调 `getManagers()` |
 * | ② 装配 | 真 store + 真 managers ⇒ `agents.list()` 真能拿到 profiles | 只 mock IPC 边界（`listAgents`） |
 * | ③ 接线 | `App.svelte` 真的调了 `initManagers(wb)` | 扫源码 |
 *
 * ③ 是这单的**核心**：CI 全绿过很多轮，因为没有任何一格在问
 * 「这行初始化代码到底有没有被调用」。这类「纯前端装配漏了、单测全绿」的洞，
 * 只有扫源码这一层拦得住。
 *
 * # ⚠️ 折损（说清楚）
 *
 * 全仓 0 个 `.svelte.test.ts`、没有 testing-library / jsdom —— **渲染层没有测试基建**。
 * 所以这里验的是「装配通了、`list()` 能返回真 agent」，**不是**「下拉里肉眼看得见几个人」。
 * 真判据是打包后在面板上点开归属下拉，看得到 `@adai` / `@t1`。
 */

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 dock.test.ts）
import { readFileSync } from "node:fs";
import { ipc } from "$lib/ipc";
import type { DiscoveredAgent } from "$lib/ipc/contract";
import { createWorkbenchStore } from "$lib/workbench/store.svelte";
// ⚠️ `managers.svelte` 不静态 import：它是模块级单例，每个 case 要拿全新实例，
//    统一走 `await import("./managers.svelte")` + `vi.resetModules()`。

// ══════════════════════════════════════════════════════════════════
// ① 判据：没 init 就取 ⇒ 报错，不是空壳
// ══════════════════════════════════════════════════════════════════

describe("① `getManagers()` 未初始化时必须炸", () => {
  beforeEach(() => {
    // ⚠️ 必须 reset：`_managers` 是模块级单例，一个测试文件里只有一份。
    //    不 reset 的话「未初始化」这个前提在 ② 跑过之后就不成立了（零对零）。
    vi.resetModules();
  });

  it("全新模块实例上 `getManagers()` 抛错（空壳会让「有哪些 agent」静默变空）", async () => {
    const fresh = await import("./managers.svelte");
    expect(() => fresh.getManagers()).toThrow(/initManagers/);
  });
});

// ══════════════════════════════════════════════════════════════════
// ② 装配：真 store + 真 managers，只 mock IPC 边界
// ══════════════════════════════════════════════════════════════════

type Call = { name: string; args: unknown };

/** 模拟 `~/.legion/profiles/` 里有什么 */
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
    return null;
  }) as never);
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("② 真装配：`initManagers(wb)` 之后 `agents.list()` 拿得到真 profiles", () => {
  /**
   * ⚠️ 每个 case 都拿**全新模块实例**。
   *
   * `_managers ??=` 是模块级单例 —— 不 reset 的话第二个 case 拿到的是
   * **上一个 case 的 store**，于是「init 时还是空的」这个前提直接失效（实测踩过：
   * 「list() 此时应为空」拿到了第一个 case 的 adai/t1）。
   */
  const freshManagers = async () => {
    vi.resetModules();
    return await import("./managers.svelte");
  };

  it("扫到的每个 agent 都出现在 list() 里（id 一一对应）", async () => {
    disk = [mkProfile("adai", "阿呆"), mkProfile("t1", "阿证")];

    const wb = createWorkbenchStore();
    await wb.loadAgents();

    const m = await freshManagers();
    const rows = await m.initManagers(wb).agents.list();

    expect(rows.map((r) => r.instance.id)).toEqual(["adai", "t1"]);
    expect(rows.map((r) => r.instance.name)).toEqual(["阿呆", "阿证"]);
  });

  it("⭐ `labelOf(id)` 从真源 nickname 渲 `Nickname(ID)`（不是 list() 那条合并的 name）", async () => {
    // ⚠️ name 是 `nickname || id`（Rust 算好），nickname 是独立字段。
    //    故意让 t3 的 name == nickname（分不出），er 干脆没有 nickname ——
    //    labelOf 必须靠独立 nickname 字段，才能给出「小拓(t3)」和裸 id。
    disk = [
      { ...mkProfile("t3", "小拓"), nickname: "小拓" },
      mkProfile("er", "er"),
    ];

    const wb = createWorkbenchStore();
    await wb.loadAgents();
    const mgr = (await freshManagers()).initManagers(wb);

    expect(mgr.agents.labelOf("t3")).toBe("小拓(t3)");
    expect(mgr.agents.labelOf("er")).toBe("er");
    // roster 里没有的 agent（已删 / 还没扫到）⇒ 裸 id，不炸
    expect(mgr.agents.labelOf("ghost")).toBe("ghost");
  });

  it("⭐ `list()` 现读 store —— `loadAgents()` 之后再变，不用谁去「通知刷新」", async () => {
    // 先 init（此刻 profiles 还是空的）—— 这正是 App.svelte 里的真实顺序
    const wb = createWorkbenchStore();
    const m = await freshManagers();
    const mgr = m.initManagers(wb);

    expect(await mgr.agents.list()).toEqual([]);

    // 之后启动链才 `loadAgents()`（闭包，不是快照）
    disk = [mkProfile("t3", "小拓")];
    await wb.loadAgents();

    expect((await mgr.agents.list()).map((r) => r.instance.id)).toEqual(["t3"]);
  });

  it("`initManagers` 是幂等的 —— 第二次传别的 store 也**不长出第二个实例**", async () => {
    const m = await freshManagers();
    const wb1 = createWorkbenchStore();
    const wb2 = createWorkbenchStore();

    const first = m.initManagers(wb1);
    const second = m.initManagers(wb2);

    // 注释原文：「lazy 的话会自己造 store ⇒ 长出第二个 store 实例 —— 那正是本 issue 要治的病」
    expect(second).toBe(first);
    expect(m.getManagers()).toBe(first);
  });
});

// ══════════════════════════════════════════════════════════════════
// ③ 接线：App 根上真的调了（这段才是这单的核心）
// ══════════════════════════════════════════════════════════════════

describe("③ 源码接线（`App.svelte` / `TodoDrawer.svelte`）", () => {
  /**
   * ⚠️ 用 `import.meta.url` 相对定位，不用 `process.cwd()`：
   *    vitest 的 cwd 在不同 runner 上不一定是包根（CI 里跑过 == 踩过）。
   */
  const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

  /**
   * 剔注释 —— 否则「注释里写着 `initManagers(wb)`」会被当成真调用（假绿）。
   *
   * ⚠️ 这个仓的 JSDoc 很厚，本单**自己**在 App.svelte 里写了整段讲
   *    「这行从前一直是缺的」的注释，里面就有 `initManagers` 这个词。
   *    不剔注释 = 自己给自己造假绿。
   */
  const stripComments = (src: string) =>
    src
      .replace(/<!--[\s\S]*?-->/g, "")
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .split("\n")
      .map((l) => l.replace(/\/\/.*$/, ""))
      .join("\n");

  const APP = stripComments(read("../../App.svelte"));
  const DRAWER = stripComments(read("../todo/TodoDrawer.svelte"));

  it("⭐⭐ `App.svelte` 真的调了 `initManagers(wb)`（不是只在注释里提）", () => {
    expect(APP).toMatch(/\binitManagers\(\s*wb\s*\)/);
  });

  it("`initManagers` 是从 `$lib/managers/managers.svelte` 导入的", () => {
    expect(APP).toMatch(
      /import\s*\{\s*initManagers\s*\}\s*from\s*["']\$lib\/managers\/managers\.svelte["']/,
    );
  });

  it("调用点在 `const wb = createWorkbenchStore()` **之后**（store 不存在就没法装配）", () => {
    const make = APP.indexOf("createWorkbenchStore()");
    const init = APP.search(/\binitManagers\(\s*wb\s*\)/);
    expect(make).toBeGreaterThan(-1);
    expect(init).toBeGreaterThan(make);
  });

  it("⭐ 拉不到候选时，错误要**显示出来**，不许只 console.error 吞掉", () => {
    // 兜底（退回历史推导）保留，但必须置可见标志…
    //
    // ⚠️ **2026-12-07 拆分**：候选加载搬去了 `todo/agent-ids.svelte.ts`
    //    （抽屉的「归属」下拉和右键菜单的「派给」**共用一份**）。
    //    ⇒ 这条判据得跟着拆成两半：
    //      · 「置标志」那半边在**模块**里（`failed = true`）
    //      · 「渲染出来」那半边还在**抽屉**里（`$derived(agentIds.failed)` + 文案）
    //    ⚠️ 不拆的后果是判据假红 —— 而且很容易在这一步顺手把断言删了，那才是真丢东西。
    const IDS = stripComments(read("../todo/agent-ids.svelte.ts"));
    expect(IDS, "拉失败必须置 `failed = true`（模块里）").toMatch(/failed\s*=\s*true/);
    expect(DRAWER, "抽屉要把这个标志接出来").toMatch(
      /agentLoadFailed\s*=\s*\$derived\(agentIds\.failed\)/,
    );
    // …而且那个标志真的被渲染出来（光置标志不渲染 = 还是静默）
    expect(DRAWER).toMatch(/t\(\)\.todo\.drawer\.assigneeLoadFailed/);
  });
});
