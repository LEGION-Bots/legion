import { describe, expect, it } from "vitest";
import { normalizeRegistryResponse } from "./normalize";

/**
 * ⭐ **真值锚点**：这里贴的是官方 registry 的**逐字原始记录**
 * （2026-11-10 实测 `GET /v0/servers?limit=100` 里的 `ai.2kw/mcp-server`，
 * 一字未改，含它故意省略的字段）。
 *
 * ## 为什么要有这个文件，而不是全靠手写合成数据
 *
 * 合成数据是**我以为是那样的形状**；真数据是**它就是那样**。
 * 两者差的地方，正是「我理解错了 registry」的地方 —— 这一层只有真数据能抓住。
 *
 * 这条记录特别值钱，因为它同时钉住三件事：
 * 1. `isSecret: true` + `isRequired: true` 的**必填 secret**（`AI_2KW_API_KEY`）
 * 2. **`isRequired` 整个不写**的可选项（`AI_2KW_BASE_URL`）—— 那个坑就长在这
 * 3. `isRequired` / `isSecret` **都不写**的纯可选（`AI_2KW_MEMORY`）
 *
 * ⚠️ 它是「当时的快照」，registry 里的数据会变 —— 这没关系：
 * 这里验的是**我们的解析**对不对，不是 registry 里现在有什么。
 */

/** 逐字抄自真实响应（只去掉了 `$schema` / `websiteUrl` 这类我们不读的字段） */
const REAL_RECORD = {
  server: {
    name: "ai.2kw/mcp-server",
    description:
      "EU-hosted AI platform: OpenAI-compatible LLM gateway, document extraction, transcription, agents.",
    title: "2kw.ai",
    version: "6.3.0",
    packages: [
      {
        registryType: "npm",
        registryBaseUrl: "https://registry.npmjs.org",
        identifier: "@2kw/ai-mcp-server",
        version: "6.3.0",
        transport: { type: "stdio" },
        environmentVariables: [
          {
            description: "API key for the 2kw.ai platform",
            isRequired: true,
            isSecret: true,
            name: "AI_2KW_API_KEY",
          },
          {
            description: "Override the API base URL for self-hosted deployments",
            name: "AI_2KW_BASE_URL",
          },
          {
            description: "true opts agent runs into agent memory (X-Backbone-Memory: enabled)",
            name: "AI_2KW_MEMORY",
          },
        ],
      },
    ],
  },
  _meta: {
    "io.modelcontextprotocol.registry/official": {
      status: "active",
      isLatest: false,
    },
  },
};

describe("真数据回归（官方 registry 原始记录）", () => {
  const entries = normalizeRegistryResponse({ servers: [REAL_RECORD] }, "official");

  it("一条都不许丢", () => {
    expect(entries).toHaveLength(1);
  });

  it("顶层字段原样带出", () => {
    const e = entries[0]!;
    expect(e.name).toBe("ai.2kw/mcp-server");
    expect(e.title).toBe("2kw.ai");
    expect(e.version).toBe("6.3.0");
    expect(e.source).toBe("official");
    expect(e.isLatest).toBe(false);
    expect(e.description).toContain("EU-hosted AI platform");
  });

  it("install 是 npm package（这条没有 remotes）", () => {
    expect(entries[0]!.install).toEqual({
      kind: "package",
      registryType: "npm",
      identifier: "@2kw/ai-mcp-server",
      transport: "stdio",
    });
  });

  /** ⭐⭐ 三条 env 的 required 必须正好是 [true, false, false] —— 这条是真值断言 */
  it("⭐⭐ 三条环境变量的 required 分别是 必填/可选/可选", () => {
    expect(entries[0]!.env.map((v) => v.name)).toEqual([
      "AI_2KW_API_KEY",
      "AI_2KW_BASE_URL",
      "AI_2KW_MEMORY",
    ]);
    expect(entries[0]!.env.map((v) => v.required)).toEqual([true, false, false]);
    expect(entries[0]!.env.map((v) => v.secret)).toEqual([true, false, false]);
    // 都是环境变量，不是 header（这条没有 remotes）
    expect(entries[0]!.env.map((v) => v.kind)).toEqual(["env", "env", "env"]);
  });

  it("description 逐字保留（是 server 作者写的「怎么拿」，给用户看）", () => {
    expect(entries[0]!.env[1]!.description).toBe(
      "Override the API base URL for self-hosted deployments",
    );
  });
});
