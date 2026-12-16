import { describe, expect, it, vi } from "vitest";

import { OfficialRegistrySource } from "./official-source";

/**
 * 官方 registry 源的测试 —— **不碰真网络**（注入假 fetch）。
 *
 * ## ⚠️ 这里最重要的两组测试
 *
 * 1. **URL 必须带 `version=latest`** —— 实测：不带它，100 条里只有 59 个唯一 name，
 *    41% 是同一 server 的旧版本。分页拉取时最新版会藏在后面，用户看到旧版本且**不自愈**。
 * 2. **失败不能被吞成空数组** —— 那等于告诉用户「生态是空的」，
 *    而真实情况是「网没通」。
 */

/** 造一个假 Response */
function jsonResponse(body: unknown, init: { status?: number; statusText?: string } = {}) {
  const status = init.status ?? 200;
  return {
    ok: status >= 200 && status < 300,
    status,
    statusText: init.statusText ?? "OK",
    json: async () => body,
  } as unknown as Response;
}

/** 一页的最小合法响应 */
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

describe("OfficialRegistrySource", () => {
  it("⭐ 默认 URL 带 version=latest（不带的话 41% 是旧版本）", async () => {
    const seen: string[] = [];
    const src = new OfficialRegistrySource({
      fetchImpl: (async (url: string | URL | Request) => {
        seen.push(String(url));
        return jsonResponse(page(["a/b"]));
      }) as unknown as typeof fetch,
    });

    await src.fetch();

    expect(seen).toHaveLength(1);
    const u = new URL(seen[0]!);
    expect(u.searchParams.get("version")).toBe("latest");
    expect(u.searchParams.get("limit")).toBe("100");
  });

  it("cursor 会被带上（分页续拉）", async () => {
    const seen: string[] = [];
    const src = new OfficialRegistrySource({
      fetchImpl: (async (url: string | URL | Request) => {
        seen.push(String(url));
        return jsonResponse(page(["a/b"]));
      }) as unknown as typeof fetch,
    });

    await src.fetch({ cursor: "CURSOR-XYZ" });

    expect(new URL(seen[0]!).searchParams.get("cursor")).toBe("CURSOR-XYZ");
  });

  it("首次调用不带 cursor（别传空串，那会被当成一个真游标）", async () => {
    const seen: string[] = [];
    const src = new OfficialRegistrySource({
      fetchImpl: (async (url: string | URL | Request) => {
        seen.push(String(url));
        return jsonResponse(page(["a/b"]));
      }) as unknown as typeof fetch,
    });

    await src.fetch({ cursor: null });

    expect(new URL(seen[0]!).searchParams.has("cursor")).toBe(false);
  });

  /* ══════════════════════════════════════════════════════════
     ⭐ 服务端搜索（#473，2026-11-21 接上）
     ══════════════════════════════════════════════════════════ */

  it("⭐ serverSearch 声明为 true（源自己说，不是调用方猜）", () => {
    expect(new OfficialRegistrySource().serverSearch).toBe(true);
  });

  it("⭐ 搜索词进 `search` 参数", async () => {
    const seen: string[] = [];
    const src = new OfficialRegistrySource({
      fetchImpl: (async (url: string | URL | Request) => {
        seen.push(String(url));
        return jsonResponse(page(["a/b"]));
      }) as unknown as typeof fetch,
    });

    await src.fetch({ query: "postgres" });

    expect(new URL(seen[0]!).searchParams.get("search")).toBe("postgres");
  });

  it("空词 / 纯空白 / 省略 ⇒ **不写 search**（不把「不筛」写成「筛空值」）", async () => {
    const seen: string[] = [];
    const src = new OfficialRegistrySource({
      fetchImpl: (async (url: string | URL | Request) => {
        seen.push(String(url));
        return jsonResponse(page(["a/b"]));
      }) as unknown as typeof fetch,
    });

    await src.fetch({ query: "" });
    await src.fetch({ query: "   " });
    await src.fetch({});

    expect(seen).toHaveLength(3);
    for (const u of seen) {
      expect(new URL(u).searchParams.has("search")).toBe(false);
    }
  });

  it("搜索词前后空白会被 trim（输入框里带进来的空格不该影响命中）", async () => {
    const seen: string[] = [];
    const src = new OfficialRegistrySource({
      fetchImpl: (async (url: string | URL | Request) => {
        seen.push(String(url));
        return jsonResponse(page(["a/b"]));
      }) as unknown as typeof fetch,
    });

    await src.fetch({ query: "  postgres  " });

    expect(new URL(seen[0]!).searchParams.get("search")).toBe("postgres");
  });

  it("⭐⭐ 翻页**必须**同时带 cursor 和 search（cursor 不编码查询词）", async () => {
    const seen: string[] = [];
    const src = new OfficialRegistrySource({
      fetchImpl: (async (url: string | URL | Request) => {
        seen.push(String(url));
        return jsonResponse(page(["a/b"]));
      }) as unknown as typeof fetch,
    });

    await src.fetch({ cursor: "CURSOR-XYZ", query: "github" });

    const u = new URL(seen[0]!);
    // 少了任何一个都是静默错：不带 search ⇒ 第 2 页混进全量数据
    expect(u.searchParams.get("cursor")).toBe("CURSOR-XYZ");
    expect(u.searchParams.get("search")).toBe("github");
  });

  it("nextCursor 原样透出", async () => {
    const src = new OfficialRegistrySource({
      fetchImpl: (async () => jsonResponse(page(["a/b"], "NEXT-1"))) as unknown as typeof fetch,
    });
    const p = await src.fetch();
    expect(p.nextCursor).toBe("NEXT-1");
  });

  it("⭐ 没有 nextCursor ⇒ null（不是空串，也不是 undefined）", async () => {
    const src = new OfficialRegistrySource({
      fetchImpl: (async () => jsonResponse(page(["a/b"]))) as unknown as typeof fetch,
    });
    const p = await src.fetch();
    expect(p.nextCursor).toBeNull();
  });

  it("归一化走 P1 那个函数（author 从命名空间提取）", async () => {
    const src = new OfficialRegistrySource({
      fetchImpl: (async () => jsonResponse(page(["ai.adside/adside"]))) as unknown as typeof fetch,
    });
    const p = await src.fetch();
    expect(p.entries).toHaveLength(1);
    expect(p.entries[0]!.author).toBe("adside");
    expect(p.entries[0]!.source).toBe("official");
  });

  it("received 是归一化前的条数（跟 entries 可能不同）", async () => {
    // 造一条坏记录（没有 remotes/packages ⇒ 装不了 ⇒ 归一化跳过）
    const body = page(["good/one"]);
    (body as { servers: unknown[] }).servers.push({ server: { name: "bad/two" } });

    const src = new OfficialRegistrySource({
      fetchImpl: (async () => jsonResponse(body)) as unknown as typeof fetch,
    });
    const p = await src.fetch();

    expect(p.received).toBe(2);
    expect(p.entries).toHaveLength(1);
  });

  /* ── 失败路径 ───────────────────────────────────────── */

  it("⭐⭐ HTTP 错误要抛，不能吞成空数组", async () => {
    const src = new OfficialRegistrySource({
      fetchImpl: (async () =>
        jsonResponse({}, { status: 503, statusText: "Service Unavailable" })) as unknown as typeof fetch,
    });

    await expect(src.fetch()).rejects.toThrow(/503/);
  });

  it("网络错误要抛，且说人话", async () => {
    const src = new OfficialRegistrySource({
      fetchImpl: (async () => {
        throw new Error("fetch failed");
      }) as unknown as typeof fetch,
    });

    await expect(src.fetch()).rejects.toThrow(/连不上官方 MCP Registry/);
  });

  it("超时给的是「可能被挡住」而不是干巴巴的 failed", async () => {
    const src = new OfficialRegistrySource({
      fetchImpl: (async () => {
        throw new Error("TimeoutError: signal timed out");
      }) as unknown as typeof fetch,
    });

    await expect(src.fetch()).rejects.toThrow(/超时/);
  });

  it("坏响应（servers 不是数组）⇒ 空 entries，不抛", async () => {
    // ⚠️ 这是「源返回了合法 JSON 但形状不对」，跟「请求失败」不是一回事：
    // 前者说明源那边有问题，但连接是通的 ⇒ 当空页处理，不打断界面
    const src = new OfficialRegistrySource({
      fetchImpl: (async () => jsonResponse({ nope: true })) as unknown as typeof fetch,
    });
    const p = await src.fetch();
    expect(p.entries).toEqual([]);
    expect(p.nextCursor).toBeNull();
  });

  it("baseUrl 可覆盖（自建仓的入口）", async () => {
    const seen: string[] = [];
    const src = new OfficialRegistrySource({
      baseUrl: "https://mcp.example.cn/v0/servers",
      fetchImpl: (async (url: string | URL | Request) => {
        seen.push(String(url));
        return jsonResponse(page(["a/b"]));
      }) as unknown as typeof fetch,
    });

    await src.fetch();

    expect(seen[0]!.startsWith("https://mcp.example.cn/v0/servers")).toBe(true);
    // ⚠️ 换 baseUrl 也照样带 version=latest
    expect(new URL(seen[0]!).searchParams.get("version")).toBe("latest");
  });

  it("id 可替换（多源时 HubEntry.source 用订阅源的 id）", async () => {
    const src = new OfficialRegistrySource({
      id: "builtin",
      fetchImpl: (async () => jsonResponse(page(["a/b"]))) as unknown as typeof fetch,
    });
    const p = await src.fetch();
    expect(src.id).toBe("builtin");
    expect(p.entries[0]!.source).toBe("builtin");
  });

  it("⚠️ 空 baseUrl（构建期没注入地址）⇒ 直接报「没配置地址」，不当空源", async () => {
    let called = false;
    const src = new OfficialRegistrySource({
      name: "精选",
      baseUrl: "",
      fetchImpl: (async () => {
        called = true;
        return jsonResponse(page([]));
      }) as unknown as typeof fetch,
    });
    await expect(src.fetch()).rejects.toThrow(/没配置地址/);
    expect(called).toBe(false);
  });

  it("name 会出现在错误提示里（自定义源说清是哪个源连不上）", async () => {
    const src = new OfficialRegistrySource({
      name: "精选",
      fetchImpl: (async () => {
        throw new Error("fetch failed");
      }) as unknown as typeof fetch,
    });
    await expect(src.fetch()).rejects.toThrow(/连不上精选/);
  });
});
