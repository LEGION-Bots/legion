/**
 * ⭐ 多订阅源发现（issue #1573，2026-12-16）。
 *
 * ## 这里钉的是什么
 *
 * 订阅源列表以前只是「订阅」页展示用的配置，发现页硬编码 `OfficialRegistrySource()`。
 * 现在发现页**按订阅源列表**（`registries.toml`）实例化 source：
 *   - dgc 自营 registry（内置 `builtin`）和用户自加的源走同一条路
 *   - 多个启用的源并发拉、按 name 合并（`mergeEntries`）
 *   - 一个源挂了不吃掉其它源的条目，但要报错（不能吞）
 *   - 添加 / 删除自定义源走 `saveMcpRegistries`（整份覆盖），内置源不可删
 */
import { describe, expect, it, vi, beforeEach, afterEach } from "vitest";

type Reg = { id: string; name: string; url: string | null; enabled: boolean };

const h = vi.hoisted(() => ({
  registries: [] as Reg[],
  calls: [] as { cmd: string; args: unknown }[],
  saved: [] as Reg[][],
  urls: [] as string[],
}));

vi.mock("$lib/ipc", () => ({
  ipc: {
    call: async (cmd: string, args: unknown) => {
      h.calls.push({ cmd, args });
      if (cmd === "listMcpRegistries") return h.registries.map((r) => ({ ...r }));
      if (cmd === "saveMcpRegistries") {
        h.saved.push((args as { registries: Reg[] }).registries.map((r) => ({ ...r })));
        return;
      }
      return;
    },
  },
}));

import { createMcpStore } from "./store.svelte";
import { ALL_INSTALLS, ALL_SOURCES, ALL_TAGS } from "./model";

function page(names: string[], nextCursor?: string) {
  return {
    servers: names.map((name) => ({
      server: {
        name,
        description: "d-" + name,
        version: "1.0.0",
        remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
      },
      _meta: { "io.modelcontextprotocol.registry/official": { isLatest: true } },
    })),
    metadata: nextCursor ? { nextCursor } : {},
  };
}

function jsonResponse(body: unknown): Response {
  return {
    ok: true,
    status: 200,
    statusText: "OK",
    json: async () => body,
  } as unknown as Response;
}

/** URL → 假响应 / 抛错的映射（按 baseUrl 前缀匹配） */
const routes = new Map<string, () => unknown>();

beforeEach(() => {
  h.registries = [];
  h.calls.length = 0;
  h.saved.length = 0;
  h.urls.length = 0;
  routes.clear();
  vi.stubGlobal("fetch", async (url: string | URL | Request) => {
    const s = String(url);
    h.urls.push(s);
    for (const [prefix, fn] of routes) {
      if (s.startsWith(prefix)) return fn();
    }
    throw new Error("fetch failed: " + s);
  });
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

const SRC_A = "https://a.example.com/v0/servers";
const SRC_B = "https://b.example.com/v0/servers";

describe("loadHub 按订阅源列表取数", () => {
  it("两个启用源 ⇒ 合并条目，source 记各自的 id", async () => {
    h.registries = [
      { id: "builtin", name: "精选", url: SRC_A, enabled: true },
      { id: "custom-1", name: "公司内网", url: SRC_B, enabled: true },
    ];
    routes.set(SRC_A, () => jsonResponse(page(["a/one"])));
    routes.set(SRC_B, () => jsonResponse(page(["b/two"])));

    const store = createMcpStore();
    await store.loadHub();

    expect(store.hubEntries.map((e) => e.name).sort()).toEqual(["a/one", "b/two"]);
    const byName = Object.fromEntries(store.hubEntries.map((e) => [e.name, e.source]));
    expect(byName["a/one"]).toBe("builtin");
    expect(byName["b/two"]).toBe("custom-1");
    expect(store.hubError).toBeNull();
  });

  it("⭐ 内置源 url 为 null ⇒ 用构建期注入的 VITE_DGC_MCP_REGISTRY_URL 拼 baseUrl", async () => {
    // ⚠️ 地址不入源码：用测试专用占位值验「env 进得来」
    const injected = "https://dgc-registry.test/v0.1/servers";
    vi.stubEnv("VITE_DGC_MCP_REGISTRY_URL", injected);
    h.registries = [{ id: "builtin", name: "精选", url: null, enabled: true }];
    routes.set(injected, () => jsonResponse(page(["cn.digitego/web-search"])));

    const store = createMcpStore();
    await store.loadHub();

    expect(h.urls.some((u) => u.startsWith(injected))).toBe(true);
    expect(store.hubEntries.map((e) => e.name)).toEqual(["cn.digitego/web-search"]);
    expect(store.hubError).toBeNull();
  });

  it("⚠️ 没注入 VITE_DGC_MCP_REGISTRY_URL ⇒ 内置源报「没配置地址」，不静默当空源", async () => {
    vi.stubEnv("VITE_DGC_MCP_REGISTRY_URL", "");
    h.registries = [{ id: "builtin", name: "精选", url: null, enabled: true }];

    const store = createMcpStore();
    await store.loadHub();

    expect(store.hubEntries).toEqual([]);
    expect(store.hubError).toContain("没配置地址");
    // 没地址就不该发请求
    expect(h.urls).toEqual([]);
  });

  it("关掉的源不拉；只剩一个源时只出那个源的条目", async () => {
    h.registries = [
      { id: "builtin", name: "精选", url: SRC_A, enabled: true },
      { id: "custom-1", name: "关了", url: SRC_B, enabled: false },
    ];
    routes.set(SRC_A, () => jsonResponse(page(["a/one"])));
    routes.set(SRC_B, () => jsonResponse(page(["b/two"])));

    const store = createMcpStore();
    await store.loadHub();

    expect(store.hubEntries.map((e) => e.name)).toEqual(["a/one"]);
  });

  it("⭐ 一个源挂了，另一个的条目照样上屏 + 报错（不静默吞）", async () => {
    h.registries = [
      { id: "builtin", name: "精选", url: SRC_A, enabled: true },
      { id: "custom-1", name: "坏的", url: SRC_B, enabled: true },
    ];
    routes.set(SRC_A, () => jsonResponse(page(["a/one"])));
    // SRC_B 没配 ⇒ fetch 抛错

    const store = createMcpStore();
    await store.loadHub();

    expect(store.hubEntries.map((e) => e.name)).toEqual(["a/one"]);
    expect(store.hubError).toContain("坏的");
  });

  it("⭐ 全部源都挂了 ⇒ 错误报出，但不清掉上一次的条目（同词刷新失败）", async () => {
    h.registries = [{ id: "builtin", name: "精选", url: SRC_A, enabled: true }];
    routes.set(SRC_A, () => jsonResponse(page(["a/one"])));

    const store = createMcpStore();
    await store.loadHub();
    expect(store.hubEntries.map((e) => e.name)).toEqual(["a/one"]);

    // 同一个词再刷新，这回源挂了
    routes.set(SRC_A, () => {
      throw new Error("fetch failed");
    });
    await store.loadHub();

    expect(store.hubError).toContain("连不上精选");
    expect(store.hubEntries.map((e) => e.name)).toEqual(["a/one"]);
  });

  it("⭐ 同词再 loadHub（= 每次切到「连接器」都会调）⇒ 重新打网络、能拿到新上架的", async () => {
    h.registries = [{ id: "builtin", name: "精选", url: SRC_A, enabled: true }];
    routes.set(SRC_A, () => jsonResponse(page(["a/one"])));

    const store = createMcpStore();
    await store.loadHub();
    expect(store.hubEntries.map((e) => e.name)).toEqual(["a/one"]);

    // registry 上架了一个新的 server，用户切回「连接器」⇒ loadHub 再调一次
    routes.set(SRC_A, () => jsonResponse(page(["a/one", "b/new"])));
    await store.loadHub();

    expect(store.hubEntries.map((e) => e.name).sort()).toEqual(["a/one", "b/new"]);
    expect(h.urls.filter((u) => u.startsWith(SRC_A)).length).toBe(2);
  });

  it("搜索词进 URL（服务端搜索）", async () => {
    h.registries = [{ id: "builtin", name: "精选", url: SRC_A, enabled: true }];
    routes.set(SRC_A, () => jsonResponse(page(["a/one"])));
    const store = createMcpStore();
    await store.loadRegistries();

    store.setSearch("白板");
    // setSearch 有 300ms 防抖 —— 等它自己触发 loadHub
    await new Promise((r) => setTimeout(r, 400));

    expect(h.urls.some((u) => new URL(u).searchParams.get("search") === "白板")).toBe(true);
  });

  it("添加自定义源：走 saveMcpRegistries 整份写，id = custom-1", async () => {
    h.registries = [{ id: "builtin", name: "精选", url: SRC_A, enabled: true }];
    routes.set(SRC_A, () => jsonResponse(page(["a/one"])));
    const store = createMcpStore();
    await store.loadRegistries();

    await store.addRegistry("  公司内网 ", " https://registry.corp.internal/v0/servers ");

    expect(h.saved).toHaveLength(1);
    const saved = h.saved[0];
    expect(saved).toHaveLength(2);
    expect(saved[1]).toMatchObject({
      id: "custom-1",
      name: "公司内网",
      url: "https://registry.corp.internal/v0/servers",
      enabled: true,
    });
  });

  it("删除自定义源：从 saveMcpRegistries 的列表里去掉它；内置源删不了", async () => {
    h.registries = [
      { id: "builtin", name: "精选", url: SRC_A, enabled: true },
      { id: "custom-1", name: "公司内网", url: SRC_B, enabled: true },
    ];
    const store = createMcpStore();
    await store.loadRegistries();

    await store.removeRegistry("custom-1");
    expect(h.saved).toHaveLength(1);
    expect(h.saved[0].map((r) => r.id)).toEqual(["builtin"]);

    await expect(store.removeRegistry("builtin")).rejects.toThrow();
    // 内置源那次没有触发 save
    expect(h.saved).toHaveLength(1);
  });

  it("customRegistries 排除 builtin（用户看不到内置源）", async () => {
    h.registries = [
      { id: "builtin", name: "精选", url: null, enabled: true },
      { id: "custom-1", name: "公司内网", url: SRC_B, enabled: true },
    ];
    const store = createMcpStore();
    await store.loadRegistries();
    expect(store.customRegistries.map((r) => r.id)).toEqual(["custom-1"]);
    expect(store.registries.map((r) => r.id)).toEqual(["builtin", "custom-1"]);
  });
});

describe("发现页「来源」筛选（煊 2026-12-17 方案 B：竖栏 → 搜索框下的一排 chip）", () => {
  it("默认筛选 = 全部（sourceOptions 把内置源排第一）", async () => {
    h.registries = [
      { id: "custom-1", name: "公司内网", url: SRC_B, enabled: true },
      { id: "builtin", name: "精选", url: null, enabled: true },
    ];
    const store = createMcpStore();
    await store.loadRegistries();

    expect(store.sourceFilter).toBe(ALL_SOURCES);
    expect(store.sourceOptions.map((r) => r.id)).toEqual(["builtin", "custom-1"]);
  });

  it("⭐ 只有内置源时 sourceOptions 仍有它（不因 hub 条目为空就没了）", async () => {
    h.registries = [{ id: "builtin", name: "精选", url: null, enabled: true }];
    const store = createMcpStore();
    await store.loadRegistries();
    expect(store.sourceOptions.map((r) => r.id)).toEqual(["builtin"]);
    // hub 还没加载 / 拉失败 ⇒ hubEntries 为空，侧栏依旧有「默认」
    expect(store.hubEntries).toEqual([]);
  });

  it("关掉的源不进 sourceOptions", async () => {
    h.registries = [
      { id: "builtin", name: "精选", url: null, enabled: true },
      { id: "custom-1", name: "公司内网", url: SRC_B, enabled: false },
    ];
    const store = createMcpStore();
    await store.loadRegistries();
    expect(store.sourceOptions.map((r) => r.id)).toEqual(["builtin"]);
  });

  it("删掉当前正在筛选的自定义源 ⇒ 筛选回到「全部」（不是某个具体源）", async () => {
    h.registries = [
      { id: "builtin", name: "精选", url: SRC_A, enabled: true },
      { id: "custom-1", name: "公司内网", url: SRC_B, enabled: true },
    ];
    const store = createMcpStore();
    await store.loadRegistries();
    store.setSourceFilter("custom-1");
    await store.removeRegistry("custom-1");
    expect(store.sourceFilter).toBe(ALL_SOURCES);
  });
});

/** 一个只有 npm 包（没有 remotes）的 registry 页 —— 用在「安装方式」筛那条 */
function npmPage(names: string[]) {
  return {
    servers: names.map((name) => ({
      server: {
        name,
        description: "d-" + name,
        version: "1.0.0",
        packages: [{ registryType: "npm", identifier: name }],
      },
      _meta: { "io.modelcontextprotocol.registry/official": { isLatest: true } },
    })),
    metadata: {},
  };
}

describe("hubVisible —— 来源 + 安装方式 两条 filter 的合成结果", () => {
  it("默认两条都是全部；筛来源 / 筛形态各剩自己的（内容头「发现 · N 个」跟网格吃同一个数）", async () => {
    h.registries = [
      { id: "builtin", name: "精选", url: SRC_A, enabled: true },
      { id: "custom-1", name: "公司内网", url: SRC_B, enabled: true },
    ];
    routes.set(SRC_A, () => jsonResponse(page(["a/one"])));
    routes.set(SRC_B, () => jsonResponse(npmPage(["b/two"])));

    const store = createMcpStore();
    await store.loadHub();

    // 默认全部：两个源的条目都在
    expect(store.hubVisible.map((e) => e.name).sort()).toEqual(["a/one", "b/two"]);

    // 筛来源 ⇒ 只剩那个源
    store.setSourceFilter("custom-1");
    expect(store.hubVisible.map((e) => e.name)).toEqual(["b/two"]);

    // 来源回全部 + 筛形态 ⇒ 只剩 npm 的
    store.setSourceFilter(ALL_SOURCES);
    store.setInstallFilter("npm");
    expect(store.hubVisible.map((e) => e.name)).toEqual(["b/two"]);

    // 两条都卡 ⇒ 交集
    store.setSourceFilter("builtin");
    expect(store.hubVisible).toEqual([]);

    // 回到全开
    store.setSourceFilter(ALL_SOURCES);
    store.setInstallFilter(ALL_INSTALLS);
    expect(store.hubVisible.map((e) => e.name).sort()).toEqual(["a/one", "b/two"]);
  });
});

describe("hubVisible —— 标签筛选（_meta cn.digitego/registry.tags）", () => {
  function taggedPage(entries: { name: string; tags?: string[] }[]) {
    return {
      servers: entries.map((x) => ({
        server: {
          name: x.name,
          description: "d-" + x.name,
          version: "1.0.0",
          remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
        },
        _meta: {
          "io.modelcontextprotocol.registry/official": { isLatest: true },
          "cn.digitego/registry": {
            auth: "none",
            ...(x.tags ? { tags: x.tags } : {}),
          },
        },
      })),
      metadata: {},
    };
  }

  it("筛标签只剩带该标签的；没打标签的不匹配；换数据后死筛选回全部", async () => {
    h.registries = [{ id: "builtin", name: "精选", url: SRC_A, enabled: true }];
    routes.set(SRC_A, () =>
      jsonResponse(
        taggedPage([
          { name: "a/one", tags: ["文档", "搜索"] },
          { name: "b/two", tags: ["搜索"] },
          { name: "c/three" },
        ]),
      ),
    );

    const store = createMcpStore();
    await store.loadHub();
    expect(store.hubVisible.map((e) => e.name).sort()).toEqual(["a/one", "b/two", "c/three"]);

    store.setTagFilter("搜索");
    expect(store.hubVisible.map((e) => e.name).sort()).toEqual(["a/one", "b/two"]);

    store.setTagFilter(ALL_TAGS);
    expect(store.hubVisible.map((e) => e.name).sort()).toEqual(["a/one", "b/two", "c/three"]);

    // 换一批数据（新词 / 源变了）：当前选的标签不在新数据里 ⇒ 重置回「全部」
    store.setTagFilter("文档");
    routes.set(SRC_A, () =>
      jsonResponse(taggedPage([{ name: "c/three" }])),
    );
    await store.loadHub();
    expect(store.tagFilter).toBe(ALL_TAGS);
    expect(store.hubVisible.map((e) => e.name)).toEqual(["c/three"]);
  });
});
