import { describe, expect, it } from "vitest";
import { normalizeRegistryResponse, normalizeRegistryResponseDetailed } from "./normalize";
import type { HubEntry } from "./types";

/**
 * 归一化是**纯函数**，所以能完整单测 —— 这也是把它从界面里拿出来的理由。
 *
 * 测试用的 raw 是官方 registry 的**真实形状**（2026-11-10 实测 `GET /v0/servers`）：
 * `{ servers: [{ server: {...}, _meta: {...} }], metadata: {...} }`
 */

/** 造一条最小可用的 registry 记录（只写被测字段，其余靠默认） */
function rec(server: Record<string, unknown>, meta?: Record<string, unknown>) {
  return {
    server,
    ...(meta
      ? { _meta: { "io.modelcontextprotocol.registry/official": meta } }
      : {}),
  };
}

/** 断言「一定归一化成功」，顺带把 undefined 收窄掉 */
function one(raw: unknown, source = "test"): HubEntry {
  const entries = normalizeRegistryResponse(raw, source);
  expect(entries).toHaveLength(1);
  return entries[0]!;
}

describe("normalizeRegistryResponse — install 选择", () => {
  it("只有 remotes ⇒ kind: remote，streamable-http 映射成 http", () => {
    const e = one({
      servers: [
        rec({
          name: "ai.2kw/mcp-server",
          description: "EU-hosted AI platform",
          version: "6.3.0",
          remotes: [{ type: "streamable-http", url: "https://api.2kw.ai/mcp" }],
        }),
      ],
    });

    expect(e.install).toEqual({
      kind: "remote",
      url: "https://api.2kw.ai/mcp",
      transport: "http",
    });
  });

  it("sse 保留成 sse（不硬改成 http）", () => {
    const e = one({
      servers: [
        rec({
          name: "x/sse-one",
          description: "d",
          version: "1.0.0",
          remotes: [{ type: "sse", url: "https://x.example.com/sse" }],
        }),
      ],
    });

    expect(e.install).toEqual({
      kind: "remote",
      url: "https://x.example.com/sse",
      transport: "sse",
    });
  });

  it("只有 packages ⇒ kind: package（npm / pypi 都认）", () => {
    const npm = one({
      servers: [
        rec({
          name: "io.github.modelcontextprotocol/server-postgres",
          description: "d",
          version: "0.6.2",
          packages: [
            {
              registryType: "npm",
              identifier: "@modelcontextprotocol/server-postgres",
              transport: { type: "stdio" },
            },
          ],
        }),
      ],
    });
    expect(npm.install).toEqual({
      kind: "package",
      registryType: "npm",
      identifier: "@modelcontextprotocol/server-postgres",
      transport: "stdio",
    });

    const pypi = one({
      servers: [
        rec({
          name: "io.github.modelcontextprotocol/server-fetch",
          description: "d",
          version: "1",
          packages: [{ registryType: "pypi", identifier: "mcp-server-fetch" }],
        }),
      ],
    });
    expect(pypi.install).toEqual({
      kind: "package",
      registryType: "pypi",
      identifier: "mcp-server-fetch",
    });
  });

  it("package 的 runtimeHint / transport 透传（题词安装要的启动器线索）", () => {
    const e = one({
      servers: [
        rec({
          name: "com.sculta/sculta",
          description: "d",
          version: "1.0.0",
          packages: [
            {
              registryType: "npm",
              identifier: "sculta-3d sculta-mcp",
              transport: { type: "stdio" },
              runtimeHint: "npx",
            },
          ],
        }),
      ],
    });
    expect(e.install).toEqual({
      kind: "package",
      registryType: "npm",
      identifier: "sculta-3d sculta-mcp",
      transport: "stdio",
      runtimeHint: "npx",
    });
  });

  it("package 没写 runtimeHint / transport ⇒ 字段不出现（不编）", () => {
    const e = one({
      servers: [
        rec({
          name: "x/bare",
          description: "d",
          version: "1",
          packages: [{ registryType: "npm", identifier: "bare" }],
        }),
      ],
    });
    expect(e.install).toEqual({ kind: "package", registryType: "npm", identifier: "bare" });
    expect("runtimeHint" in e.install).toBe(false);
    expect("transport" in e.install).toBe(false);
    expect("runtimeArgs" in e.install).toBe(false);
    expect("args" in e.install).toBe(false);
  });

  it("⭐ package 的 runtimeArguments / packageArguments（sculta 真形状）⇒ runtimeArgs 与 args 分开、保序", () => {
    const e = one({
      servers: [
        rec({
          name: "com.sculta/sculta",
          description: "d",
          version: "1.0.0",
          packages: [
            {
              registryType: "npm",
              identifier: "sculta-3d",
              transport: { type: "stdio" },
              runtimeHint: "npx",
              runtimeArguments: [
                { type: "named", name: "-y" },
                { type: "named", name: "-p", value: "sculta-3d" },
              ],
              packageArguments: [{ type: "positional", value: "sculta-mcp" }],
            },
          ],
        }),
      ],
    });
    expect(e.install).toEqual({
      kind: "package",
      registryType: "npm",
      identifier: "sculta-3d",
      runtimeArgs: ["-y", "-p", "sculta-3d"],
      args: ["sculta-mcp"],
      runtimeHint: "npx",
      transport: "stdio",
    });
  });

  it("参数里的 variables 模板 / 未知类型 / 缺 name / 空串 ⇒ 跳过，不编", () => {
    const e = one({
      servers: [
        rec({
          name: "x/args-filter",
          description: "d",
          version: "1",
          packages: [
            {
              registryType: "npm",
              identifier: "x",
              runtimeArguments: [
                { type: "named", name: "--token", value: "abc", variables: { T: { isSecret: true } } },
                { type: "named", name: "--ok", value: "v" },
                { type: "positional", value: "", variables: { A: {} } },
                { type: "positional", value: "" },
                { type: "named", value: "no-name" },
                { type: "unknown", value: "z" },
                "not-an-object",
              ],
            },
          ],
        }),
      ],
    });
    expect(e.install).toEqual({
      kind: "package",
      registryType: "npm",
      identifier: "x",
      runtimeArgs: ["--ok", "v"],
    });
  });

  /**
   * ⭐ 这条钉的是「两者都有时怎么办」。实测 200 条里有 4 条两者都有 ——
   * 不是理论情况。
   */
  it("⭐ remotes 与 packages 都有 ⇒ 优先 remotes", () => {
    const e = one({
      servers: [
        rec({
          name: "both/thing",
          description: "d",
          version: "1.0.0",
          remotes: [{ type: "streamable-http", url: "https://both.example.com/mcp" }],
          packages: [{ registryType: "npm", identifier: "@both/thing" }],
        }),
      ],
    });

    expect(e.install.kind).toBe("remote");
  });

  it("多个 remotes ⇒ 取第一个能用的", () => {
    const e = one({
      servers: [
        rec({
          name: "multi/remote",
          description: "d",
          version: "1.0.0",
          remotes: [
            { type: "unknown-future-type", url: "https://a.example.com/mcp" },
            { type: "streamable-http", url: "https://b.example.com/mcp" },
          ],
        }),
      ],
    });

    expect(e.install).toEqual({
      kind: "remote",
      url: "https://b.example.com/mcp",
      transport: "http",
    });
  });

  it("没见过的 transport 类型 ⇒ 不猜、跳过这条", () => {
    const entries = normalizeRegistryResponse(
      {
        servers: [
          rec({
            name: "weird/transport",
            description: "d",
            version: "1",
            remotes: [{ type: "websocket", url: "wss://x/mcp" }],
          }),
        ],
      },
      "test",
    );
    expect(entries).toEqual([]);
  });
});

describe("normalizeRegistryResponse — env 映射", () => {
  const pkg = (environmentVariables: unknown) =>
    rec({
      name: "ai.2kw/mcp-server",
      description: "d",
      version: "6.3.0",
      packages: [{ registryType: "npm", identifier: "@2kw/ai-mcp-server", environmentVariables }],
    });

  /** ⭐⭐ 这条是**实测抓到的坑**：缺省 `isRequired` 是**可选**，不是必填 */
  it("⭐⭐ isRequired 缺省 ⇒ required === false（不是 true）", () => {
    const e = one({
      servers: [
        pkg([
          {
            description: "Override the API base URL for self-hosted deployments",
            name: "AI_2KW_BASE_URL",
          },
        ]),
      ],
    });

    expect(e.env).toHaveLength(1);
    expect(e.env[0]!.required).toBe(false);
  });

  it("isRequired: true ⇒ required === true", () => {
    const e = one({
      servers: [
        pkg([
          {
            description: "API key for the 2kw.ai platform",
            isRequired: true,
            isSecret: true,
            name: "AI_2KW_API_KEY",
          },
        ]),
      ],
    });

    expect(e.env[0]).toEqual({
      name: "AI_2KW_API_KEY",
      description: "API key for the 2kw.ai platform",
      required: true,
      secret: true,
      kind: "env",
    });
  });

  it("isSecret 缺省 ⇒ secret === false；类型不对 ⇒ 也只认真正的 true", () => {
    const e = one({
      servers: [
        pkg([
          { name: "A" },
          { name: "B", isSecret: "true" }, // 字符串，不是布尔
          { name: "C", isSecret: false },
        ]),
      ],
    });

    // ⚠️ 类型不对时选**保守那侧**这件事见代码注释：这里断言的是「不把字符串当 true」，
    // 而不是「secret 一定是安全策略」—— 真正的防护在 P2 写 toml 时，不在这一层。
    expect(e.env.map((v) => v.secret)).toEqual([false, false, false]);
    // 三条都没写 `isRequired` ⇒ 三条都必须是可选（防止只改一处就漏掉）
    expect(e.env.map((v) => v.required)).toEqual([false, false, false]);
  });

  /**
   * ⚠️ 这一条**修正了任务说明**：说明写「`environmentVariables` 只在 packages 里，
   * remotes 没有」。实测 200 条里有 25 条 remote 带 `headers`，其中
   * `ai.adside/adside` 的 `Authorization` 是 `isRequired: true` + `isSecret: true`。
   * 不处理 ⇒ 界面会说「不用填」，装完 401。
   */
  it("⭐ remotes[].headers 也要收，且 kind === 'header'（实测 25/200 有它）", () => {
    const e = one({
      servers: [
        rec({
          name: "ai.adside/adside",
          description: "d",
          version: "1.0.0",
          remotes: [
            {
              type: "streamable-http",
              url: "https://api.adside.ai/mcp",
              headers: [
                {
                  description: "Bearer sk_live_... API key from your Adside account",
                  isRequired: true,
                  isSecret: true,
                  name: "Authorization",
                },
              ],
            },
          ],
        }),
      ],
    });

    expect(e.env).toEqual([
      {
        name: "Authorization",
        description: "Bearer sk_live_... API key from your Adside account",
        required: true,
        secret: true,
        kind: "header",
      },
    ]);
  });

  it("env 与 header 同时存在 ⇒ 两条都留，靠 kind 区分", () => {
    const e = one({
      servers: [
        rec({
          name: "mixed/thing",
          description: "d",
          version: "1",
          packages: [
            {
              registryType: "npm",
              identifier: "@mixed/thing",
              environmentVariables: [{ name: "TOKEN", isRequired: true }],
            },
          ],
          remotes: [
            {
              type: "streamable-http",
              url: "https://mixed.example.com/mcp",
              headers: [{ name: "Authorization", isRequired: true, isSecret: true }],
            },
          ],
        }),
      ],
    });

    expect(e.env.map((v) => [v.name, v.kind])).toEqual([
      ["TOKEN", "env"],
      ["Authorization", "header"],
    ]);
    // 但 install 仍然优先 remote
    expect(e.install.kind).toBe("remote");
  });

  it("没有 env / header ⇒ env 是空数组（不是 undefined）", () => {
    const e = one({
      servers: [
        rec({
          name: "no/env",
          description: "d",
          version: "1",
          remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
        }),
      ],
    });
    expect(e.env).toEqual([]);
  });
});

describe("normalizeRegistryResponse — 坏数据不抛、逐条跳过", () => {
  it("raw 不是对象 ⇒ []", () => {
    for (const bad of [null, undefined, 42, "oops", [], true]) {
      expect(() => normalizeRegistryResponse(bad, "t")).not.toThrow();
      expect(normalizeRegistryResponse(bad, "t")).toEqual([]);
    }
  });

  it("servers 不是数组 ⇒ []", () => {
    for (const bad of [{}, { servers: null }, { servers: {} }, { servers: "x" }]) {
      expect(normalizeRegistryResponse(bad, "t")).toEqual([]);
    }
  });

  /** ⭐ 一条坏的不许连累好的 —— 否则用户会以为「库里没东西」 */
  it("⭐ 单条字段缺失 ⇒ 跳过那一条，其余照常返回", () => {
    const raw = {
      servers: [
        rec({ description: "no name", version: "1", remotes: [{ type: "streamable-http", url: "https://x/mcp" }] }),
        rec({ name: "no/install", description: "d", version: "1" }),
        rec({ name: "no/description", version: "1", remotes: [{ type: "streamable-http", url: "https://y/mcp" }] }),
        { notAServer: true },
        "not an object",
        null,
        // ← 这条是好的
        rec({ name: "ok/one", description: "d", version: "1", remotes: [{ type: "streamable-http", url: "https://z/mcp" }] }),
      ],
    };

    const { entries, stats } = normalizeRegistryResponseDetailed(raw, "test");

    // ⚠️ `no/description` **被保留**（description 只是文案，缺了给空串）——
    // 一个能装的 server 不该因为作者没写描述就从列表里消失。
    // 被跳过的是「没法装 / 没法去重」那几条：没有 name（去重键）、
    // 既无 remotes 也无可用 packages（不知道该怎么装）、根本不是对象。
    expect(entries.map((e) => e.name)).toEqual(["no/description", "ok/one"]);
    expect(stats).toEqual({ received: 7, accepted: 2, skipped: 5 });
  });

  it("environmentVariables 不是数组 ⇒ 当成没 env，不抛", () => {
    for (const bad of [null, {}, "TOKEN", 7]) {
      const e = one({
        servers: [
          rec({
            name: "bad/env",
            description: "d",
            version: "1",
            packages: [{ registryType: "npm", identifier: "@bad/env", environmentVariables: bad }],
          }),
        ],
      });
      expect(e.env).toEqual([]);
    }
  });

  it("env 条目缺 name ⇒ 只跳过那一条 env，其余保留", () => {
    const e = one({
      servers: [
        rec({
          name: "partial/env",
          description: "d",
          version: "1",
          packages: [
            {
              registryType: "npm",
              identifier: "@partial/env",
              environmentVariables: [{ description: "no name" }, { name: "KEEP_ME" }],
            },
          ],
        }),
      ],
    });
    expect(e.env.map((v) => v.name)).toEqual(["KEEP_ME"]);
  });

  it("空字符串字段视同缺失（version 缺失给 'unknown'，不编造 0.0.0）", () => {
    const e = one({
      servers: [
        rec({
          name: "empty/strings",
          title: "   ",
          description: "",
          version: "",
          remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
        }),
      ],
    });

    expect(e.version).toBe("unknown");
    expect(e.description).toBe("");
    expect(e.title).toBeUndefined();
  });
});

describe("normalizeRegistryResponse — isLatest 三态", () => {
  const withMeta = (isLatest: unknown) =>
    rec(
      {
        name: "meta/thing",
        description: "d",
        version: "1",
        remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
      },
      { isLatest },
    );

  it("true / false 原样带出", () => {
    expect(one({ servers: [withMeta(true)] }).isLatest).toBe(true);
    expect(one({ servers: [withMeta(false)] }).isLatest).toBe(false);
  });

  /** ⚠️ 未知 ≠ 旧：自定义 registry 不提供这个字段，不能当 false 处理 */
  it("⭐ 源不提供 _meta ⇒ undefined（不是 false）", () => {
    const e = one({
      servers: [
        {
          server: {
            name: "no/meta",
            description: "d",
            version: "1",
            remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
          },
        },
      ],
    });
    expect(e.isLatest).toBeUndefined();
  });

  it("_meta 里类型不对 ⇒ undefined，不抛", () => {
    expect(one({ servers: [withMeta("yes")] }).isLatest).toBeUndefined();
    expect(one({ servers: [withMeta(1)] }).isLatest).toBeUndefined();
  });
});

/**
 * ⭐ **图标**（#473，2026-11-21）。
 *
 * 判据不是「有图标就显示」，而是**每一级降级都测到**：
 * registry 自带 → GitHub 头像 → 都没有（undefined，界面掉回色块）。
 *
 * 实测依据（`/v0/servers?limit=100`）：31 条有 registry icons，
 * 24 条只能靠 GitHub，45 条两个都没有 ⇒ 55% 有真 logo。
 */
describe("normalizeRegistryResponse — 图标", () => {
  /** 一个必装得上的最小 server（`remotes` 不能省，否则整条被跳过） */
  const ico = (extra: Record<string, unknown>, name = "ai.foo/bar") =>
    rec({
      name,
      description: "d",
      version: "1.0.0",
      remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
      ...extra,
    });

  it("registry 自带 icons ⇒ 用它那张", () => {
    const e = one({
      servers: [
        ico({
          icons: [{ src: "https://mizan.ac/icon-512.png", mimeType: "image/png" }],
        }),
      ],
    });
    expect(e.icon).toBe("https://mizan.ac/icon-512.png");
  });

  /**
   * ⚠️ 这条是**安全**判据，不是功能判据。
   *
   * registry 是开放投稿，`data:` / `javascript:` / `http:` 进 `<img src>`
   * 就是注入面（或者至少是混合内容）。解析层必须挡，不能指望渲染层记得查。
   */
  it("⭐ 非 https 的 src 一律不认（data: / http: / javascript:）", () => {
    for (const bad of [
      "data:image/png;base64,AAAA",
      "http://mizan.ac/icon.png",
      "javascript:alert(1)",
    ]) {
      const e = one({ servers: [ico({ icons: [{ src: bad }] })] });
      // 挡掉之后应该走到「没有图标」，而不是把这串原样塞给 <img>
      expect(e.icon).toBeUndefined();
    }
  });

  it("icons 里第一个是 http、第二个是 https ⇒ 跳过第一个用第二个", () => {
    const e = one({
      servers: [
        ico({
          icons: [
            { src: "http://insecure.example/i.png" },
            { src: "https://secure.example/i.png" },
          ],
        }),
      ],
    });
    expect(e.icon).toBe("https://secure.example/i.png");
  });

  it("没有 icons，但 repository 是 github.com ⇒ 拼组织头像", () => {
    const e = one({
      servers: [
        ico({ repository: { url: "https://github.com/upstash/context7" } }),
      ],
    });
    expect(e.icon).toBe("https://github.com/upstash.png?size=96");
  });

  it("没有 icons，但名字是 io.github.{owner} ⇒ 一样能拼出来", () => {
    const e = one({
      servers: [ico({}, "io.github.ChromeDevTools/chrome-devtools-mcp")],
    });
    expect(e.icon).toBe("https://github.com/ChromeDevTools.png?size=96");
  });

  /** repository 优先于名字前缀 —— 名字里的 owner 可能是搬运号，repo 才是真作者 */
  it("repository 和 io.github 前缀都有 ⇒ 用 repository 的 owner", () => {
    const e = one({
      servers: [
        ico(
          { repository: { url: "https://github.com/real-owner/x" } },
          "io.github.mirror-account/x",
        ),
      ],
    });
    expect(e.icon).toBe("https://github.com/real-owner.png?size=96");
  });

  /** ⚠️ 只认 github.com —— 不接「任意网站 favicon」那一级（隐私，见 types.ts） */
  it("repository 在 gitlab ⇒ 不拼头像，返回 undefined", () => {
    const e = one({
      servers: [ico({ repository: { url: "https://gitlab.com/foo/bar" } })],
    });
    expect(e.icon).toBeUndefined();
  });

  it("什么线索都没有 ⇒ undefined（不编一个）", () => {
    const e = one({ servers: [ico({})] });
    expect(e.icon).toBeUndefined();
  });

  /**
   * ⚠️ owner 是从**外部字符串**里提出来的，拼进 URL 之前必须验形状。
   * 脏数据（带空格 / 斜杠 / 百分号）如果直接拼，就是构造任意 URL 的口子。
   */
  it("⭐ owner 形状非法 ⇒ 不拼 URL", () => {
    const e = one({
      servers: [
        ico({ repository: { url: "https://github.com/ evil /x" } }),
      ],
    });
    expect(e.icon).toBeUndefined();
  });
});

/**
 * ⭐ **`io.github.{owner}` 的作者名要剥两段**（2026-11-21 修）。
 *
 * 剥一段会得到 `github.ChromeDevTools` —— 界面上显示成「github.」开头的
 * 作者名，**看着像个真名字**，比不显示更糟。
 * 而 `io.github.*` 是 registry 里最大的一撮，不是边角情况。
 */
describe("normalizeRegistryResponse — 作者名", () => {
  const au = (name: string) =>
    one({
      servers: [
        rec({
          name,
          description: "d",
          version: "1",
          remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
        }),
      ],
    }).author;

  it("io.github.{owner} ⇒ owner（剥两段）", () => {
    expect(au("io.github.ChromeDevTools/chrome-devtools-mcp")).toBe("ChromeDevTools");
  });

  it("单段命名空间照旧（`ai.adside/adside` ⇒ adside）", () => {
    expect(au("ai.adside/adside")).toBe("adside");
  });

  it("多段命名空间剥掉第一段（`ac.inference.sh/mcp` ⇒ inference.sh）", () => {
    expect(au("ac.inference.sh/mcp")).toBe("inference.sh");
  });
});

/**
 * ⭐ 产品页的两个链接字段（app store 改造第一片，2026-12-12）。
 *
 * registry 原始响应里有 `repository.url` 和 `websiteUrl`，但归一化以前
 * 只拿 `repository.url` 拼图标就丢了 —— 产品页要显示「源码 / 主页」
 * 两个链接（并做 iframe 预览），必须把它们留在 HubEntry 上。
 *
 * 安全：跟 icon 同一条纪律 —— 只认 `https://`。开放投稿的 registry 里
 * `javascript:` / `data:` 一旦进 href / iframe src 就是注入面，
 * 在解析层挡死，不指望渲染层记得检查。
 */
describe("normalizeRegistryResponse — 产品页链接", () => {
  function links(server: Record<string, unknown>) {
    return one({
      servers: [
        rec({
          name: "ai.demo/server",
          description: "d",
          version: "1",
          remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
          ...server,
        }),
      ],
    });
  }

  it("repository.url ⇒ repositoryUrl，websiteUrl ⇒ homeUrl", () => {
    const e = links({
      repository: { url: "https://github.com/demo/server" },
      websiteUrl: "https://demo.example.com",
    });
    expect(e.repositoryUrl).toBe("https://github.com/demo/server");
    expect(e.homeUrl).toBe("https://demo.example.com");
  });

  it("两个字段都缺 ⇒ undefined（不编一个）", () => {
    const e = links({});
    expect(e.repositoryUrl).toBeUndefined();
    expect(e.homeUrl).toBeUndefined();
  });

  it("非 https 一律挡掉（javascript: / http:）", () => {
    const e = links({
      repository: { url: "javascript:alert(1)" },
      websiteUrl: "http://demo.example.com",
    });
    expect(e.repositoryUrl).toBeUndefined();
    expect(e.homeUrl).toBeUndefined();
  });

  it("类型不对（repository 不是对象 / url 不是字符串）⇒ 不炸、当成没有", () => {
    const e = links({
      repository: "https://github.com/demo/server",
      websiteUrl: 123,
    });
    expect(e.repositoryUrl).toBeUndefined();
    expect(e.homeUrl).toBeUndefined();
  });
});

/**
 * dgc 自营 registry 的 `_meta["cn.digitego/registry"]` —— auth（展示）与 tags（筛选）。
 * 数据形状来自 legion#1602 / digitego-cloud PR #78（2026-12-17）。
 */
describe("normalizeRegistryResponse — dgc _meta（auth / tags）", () => {
  function withExt(ext: unknown): HubEntry {
    return one({
      servers: [
        {
          server: {
            name: "com.excalidraw/excalidraw",
            description: "d",
            version: "0.3.2",
            remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
          },
          _meta: { "cn.digitego/registry": ext },
        },
      ],
    });
  }

  it("读到 auth（大小写原样保留）与 tags；无关键（price）忽略", () => {
    const e = withExt({ auth: "OAuth", price: "free", tags: ["文档", "搜索"] });
    expect(e.auth).toBe("OAuth");
    expect(e.tags).toEqual(["文档", "搜索"]);
  });

  it("未知 auth 值照原文保留（不丢条、不崩）", () => {
    expect(withExt({ auth: "saml", price: "free" }).auth).toBe("saml");
  });

  it("auth 不是字符串 / 空白 ⇒ undefined", () => {
    expect(withExt({ auth: 123 }).auth).toBeUndefined();
    expect(withExt({ auth: "   " }).auth).toBeUndefined();
    expect(withExt({}).auth).toBeUndefined();
  });

  it("tags：trim → 小写 → 去重，非字符串丢掉", () => {
    expect(withExt({ tags: ["  AI ", "ai", "", 123, null, "文档"] }).tags).toEqual([
      "ai",
      "文档",
    ]);
  });

  it("⭐ 没有 tags 键 / 空数组 ⇒ undefined（没打标不是空标签）", () => {
    expect(withExt({ auth: "none" }).tags).toBeUndefined();
    expect(withExt({ auth: "none", tags: [] }).tags).toBeUndefined();
  });

  it("tags 不是数组 / 超过 8 个 / 单个超 20 字 ⇒ 丢掉越界的", () => {
    expect(withExt({ tags: "文档" }).tags).toBeUndefined();
    const many = Array.from({ length: 12 }, (_, i) => "t" + i);
    expect(withExt({ tags: many }).tags).toEqual([
      "t0",
      "t1",
      "t2",
      "t3",
      "t4",
      "t5",
      "t6",
      "t7",
    ]);
    expect(withExt({ tags: ["x".repeat(21), "ok"] }).tags).toEqual(["ok"]);
  });

  it("没有 cn.digitego/registry（官方源 / 第三方源）⇒ 两个字段都是 undefined", () => {
    const e = one({
      servers: [
        rec(
          {
            name: "ai.demo/server",
            description: "d",
            version: "1",
            remotes: [{ type: "streamable-http", url: "https://x/mcp" }],
          },
          { isLatest: true },
        ),
      ],
    });
    expect(e.auth).toBeUndefined();
    expect(e.tags).toBeUndefined();
  });

  it("_meta 里 cn.digitego/registry 类型不对 ⇒ 当没有，不抛", () => {
    for (const bad of [null, "x", [], 1]) {
      const e = withExt(bad);
      expect(e.auth).toBeUndefined();
      expect(e.tags).toBeUndefined();
    }
  });
});
