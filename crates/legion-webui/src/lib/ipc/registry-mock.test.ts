import { beforeEach, describe, expect, it } from "vitest";
import { createMockAdapter, mockHubCacheStore, mockRegistryStore } from "./mock-adapter";
import type { HubCacheInfo, RegistryInfo } from "./contract";

/**
 * ⭐ MCP 订阅源 / hub 缓存的 **mock 语义**（issue #355 P2）。
 *
 * ## 这个文件在验什么（不是"跑一遍看看")
 *
 * 三条**语义**判据，全都是「混成一个值就会骗人」的那类：
 *
 * | 判据 | 混了会怎样 |
 * |---|---|
 * | 「没配过」≠「配成空的」 | 用户删光源 ⇒ 每次刷新又冒出来 |
 * | 「没拉过」≠「拉到 0 条」 | 界面显示"这个源里 0 个可装的"，用户去删源 |
 * | `secretRef` 只有名字 | 真值落进 `registries.toml` ⇒ 贴 issue 就漏 |
 *
 * ⚠️ **这里验的是 mock 的行为**，不是 Rust 的行为 —— 真实的落盘语义由
 * `crates/legion-core/src/registries.rs` 的 13 条 + `mcp/hub_cache.rs` 的 10 条
 * 单测盯着。两边必须**说同一件事**，否则快通道和慢通道会各说各话。
 */
describe("MCP 订阅源（mock）", () => {
  /**
   * ⚠️ **每个用例自己造 adapter，但它和别的用例共用同一个模块级 store**
   * （`mockRegistryStore` 是模块单例）⇒ 必须显式复位，否则
   * 「配成空列表」那个用例会把后面每个用例的默认清单都清空。
   */
  beforeEach(() => mockRegistryStore.reset());

  it("没配过 ⇒ 给默认的两个源（含官方 registry 的 url）", async () => {
    const ipc = createMockAdapter();
    const list = await ipc.call("listMcpRegistries", {} as never);
    expect(list.map((r: RegistryInfo) => r.id)).toEqual(["builtin", "official"]);
    // ⚠️ 内置源没有 url（数据随包走），官方源有 —— 这条跟 Rust
    //    `Registry::builtin()` / `::official()` 必须一字不差
    expect(list[0].url).toBeNull();
    expect(list[1].url).toBe("https://registry.modelcontextprotocol.io/v0/servers");
    expect(list.every((r: RegistryInfo) => r.enabled)).toBe(true);
  });

  it("⭐ 配成空列表 ⇒ 原样尊重（不是又给默认）", async () => {
    const local = createMockAdapter();
    await local.call("saveMcpRegistries", { registries: [] } as never);
    const list = await local.call("listMcpRegistries", {} as never);
    expect(list).toEqual([]);
  });

  it("存了能读回来，且存的是**名字**不是值", async () => {
    const local = createMockAdapter();
    const saved: RegistryInfo[] = [
      {
        id: "corp",
        name: "公司内网",
        url: "https://registry.corp.internal/v0/servers",
        enabled: false,
        secretRef: "corp-registry", // ← 名字
        lastFetchedAt: 1_700_000_000,
        lastError: "HTTP 401 Unauthorized",
      },
    ];
    await local.call("saveMcpRegistries", { registries: saved } as never);
    expect(await local.call("listMcpRegistries", {} as never)).toEqual(saved);

    // 判据：`secretRef` 里只可能是 secrets 的文件名（`[A-Za-z0-9_-]`）。
    // 有人真把 token 塞这儿时，这条会红 —— 那正是它存在的意义。
    const ref = saved[0].secretRef!;
    expect(ref).toMatch(/^[A-Za-z0-9_-]+$/);
    expect(ref).not.toMatch(/^(sk-|ghp_|Bearer )/);
  });

  it("存进去的数组是拷贝 —— 调用方改它不影响 store", async () => {
    const local = createMockAdapter();
    const input: RegistryInfo[] = [
      { id: "a", name: "A", url: null, enabled: true },
    ];
    await local.call("saveMcpRegistries", { registries: input } as never);
    input[0].name = "被改了";
    const back = await local.call("listMcpRegistries", {} as never);
    expect(back[0].name).toBe("A");
  });
});

describe("hub 缓存（mock）", () => {
  /** ⚠️ 同样共用模块级 store —— 每个用例前清空，否则「一个源一份」会污染别人 */
  beforeEach(() => mockHubCacheStore._v.clear());

  it("⭐ 没拉过 ⇒ null（不是 []）", async () => {
    const ipc = createMockAdapter();
    const c = await ipc.call("getMcpHubCache", { sourceId: "official" } as never);
    expect(c).toBeNull();
  });

  it("⭐ 拉到 0 条 ⇒ 有值但 entries 为空（跟没拉过必须分得开）", async () => {
    const local = createMockAdapter();
    const empty: HubCacheInfo = { entries: [], fetchedAt: 1_700_000_001 };
    mockHubCacheStore.set("official", empty);

    const c = await local.call("getMcpHubCache", { sourceId: "official" } as never);
    expect(c).not.toBeNull();
    expect(c!.entries).toEqual([]);
    expect(c!.fetchedAt).toBe(1_700_000_001);

    // 反过来：另一个源仍然是"没拉过"
    expect(
      await local.call("getMcpHubCache", { sourceId: "corp" } as never),
    ).toBeNull();
  });

  it("一个源一份，互不覆盖", async () => {
    const local = createMockAdapter();
    mockHubCacheStore.set("a", { entries: [], fetchedAt: 1 });
    mockHubCacheStore.set("b", { entries: [], fetchedAt: 2 });
    expect(
      (await local.call("getMcpHubCache", { sourceId: "a" } as never))!.fetchedAt,
    ).toBe(1);
    expect(
      (await local.call("getMcpHubCache", { sourceId: "b" } as never))!.fetchedAt,
    ).toBe(2);
  });
});
