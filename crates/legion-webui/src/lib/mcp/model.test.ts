import { describe, expect, it } from "vitest";

import type { HubEntry } from "./hub/types";
import type { CostBreakdown } from "./model";
import {
  ALL_INSTALLS,
  ALL_SOURCES,
  ALL_TAGS,
  authBadgeLabel,
  authExpiryKind,
  authVsCapabilityNote,
  canCancelAuth,
  canConnect,
  canDisconnectAuth,
  canRetryAuth,
  shouldShowAuthBlock,
  shouldReconnect,
  groupByOwner,
  breakdownPercent,
  costLevel,
  countByInstall,
  countBySource,
  dominantShare,
  filterByInstall,
  filterBySource,
  filterByTag,
  formatTokens,
  installKind,
  installKinds,
  isDgcTokenAuth,
  nextPageQuery,
  nextRegistryId,
  packageCommand,
  parseMcpJson,
  searchEntries,
  serverHeadline,
  shortNameFromRegistry,
  sourceIds,
  splitCommand,
  suggestCommand,
  tagOptions,
  totalEnabledCost,
  windowShare,
  CONTEXT_WINDOW,
} from "./model";

/* ── 夹具 ───────────────────────────────────────────────── */

function hubEntry(name: string, source: string, description = ""): HubEntry {
  return {
    name,
    author: "",
    description,
    version: "1.0.0",
    install: { kind: "remote", url: "https://example.com/mcp", transport: "http" },
    env: [],
    source,
  };
}

const ENTRIES: HubEntry[] = [
  hubEntry("com.github/github-mcp-server", "official", "GitHub repos, issues and PRs"),
  hubEntry("com.upstash/context7", "official", "Up-to-date library docs"),
  hubEntry("com.sentry/mcp", "official", "{}Sentry issues and errors"),
  hubEntry("gitea", "builtin", "Gitea repositories and issues"),
  hubEntry("tushare", "builtin", "{}A-share market data"),
];

/* ── 来源筛选 ───────────────────────────────────────────── */

describe("来源筛选", () => {
  it("sourceIds 按首次出现顺序去重", () => {
    expect(sourceIds(ENTRIES)).toEqual(["official", "builtin"]);
  });

  it("countBySource 数得对", () => {
    expect(countBySource(ENTRIES)).toEqual({ official: 3, builtin: 2 });
  });

  it(ALL_SOURCES + " 返回全部（不是空）", () => {
    // ⚠️ 这是易错点：把 "all" 当普通来源 id 去 filter 会得到空数组
    expect(filterBySource(ENTRIES, ALL_SOURCES)).toHaveLength(5);
  });

  it("具体来源只返回该来源的", () => {
    const got = filterBySource(ENTRIES, "builtin");
    expect(got).toHaveLength(2);
    expect(got.every((e) => e.source === "builtin")).toBe(true);
  });

  it("不存在的来源返回空数组（不是全部）", () => {
    expect(filterBySource(ENTRIES, "no-such-source")).toHaveLength(0);
  });
});

/* ── 搜索 ───────────────────────────────────────────────── */

describe("搜索", () => {
  it("空查询返回全部", () => {
    expect(searchEntries(ENTRIES, "")).toHaveLength(5);
    expect(searchEntries(ENTRIES, "   ")).toHaveLength(5);
  });

  it("大小写不敏感", () => {
    expect(searchEntries(ENTRIES, "GITHUB")).toHaveLength(1);
    expect(searchEntries(ENTRIES, "github")).toHaveLength(1);
  });

  it("匹配 description —— ⚠️ 是子串匹配，会连坐", () => {
    // "repos" 同时命中 "repos"（github）和 "repositories"（gitea）
    // ⇒ 2 条。这是**预期行为**，不是 bug：用户搜 repos 就该看到 repositories。
    expect(searchEntries(ENTRIES, "repos")).toHaveLength(2);
  });

  it("匹配 name", () => {
    expect(searchEntries(ENTRIES, "context7")).toHaveLength(1);
  });

  it("搜不到返回空", () => {
    expect(searchEntries(ENTRIES, "zzz-nothing")).toHaveLength(0);
  });
});

/* ── token 格式化 ───────────────────────────────────────── */

describe("formatTokens", () => {
  it("小于 1000 直接显示整数", () => {
    expect(formatTokens(0)).toBe("0");
    expect(formatTokens(154)).toBe("154");
    expect(formatTokens(999)).toBe("999");
  });

  it("⭐ 大于等于 1000 保留一位小数（不要抹成整数）", () => {
    // ⚠️ 真值：1.5k 和 2k 差 33%，抹成整数会骗人
    expect(formatTokens(1466)).toBe("1.5k");
    expect(formatTokens(88061)).toBe("88.1k");
    expect(formatTokens(100_000)).toBe("100.0k");
  });

  it("负数 / 非数返回破折号（不显示 0，那是撒谎）", () => {
    expect(formatTokens(-1)).toBe("—");
    expect(formatTokens(Number.NaN)).toBe("—");
  });
});

/* ── 成本分档 ───────────────────────────────────────────── */

describe("costLevel", () => {
  it("三档边界", () => {
    expect(costLevel(0)).toBe("low");
    expect(costLevel(4999)).toBe("low");
    expect(costLevel(5000)).toBe("mid");
    expect(costLevel(29999)).toBe("mid");
    expect(costLevel(30000)).toBe("high");
    expect(costLevel(88061)).toBe("high");
  });
});

/* ── 成本分解 ───────────────────────────────────────────── */

describe("breakdownPercent", () => {
  it("⭐ 四块加起来正好 100", () => {
    const bd: CostBreakdown = {
      name: 834,
      description: 19459,
      schema: 67768,
      jsonOverhead: 0,
    };
    const p = breakdownPercent(bd);
    const sum = p.name + p.description + p.schema + p.jsonOverhead;
    expect(sum).toBeCloseTo(100, 5);
  });

  it("⭐ JSON 结构开销被算进第四块（不是丢掉）", () => {
    // 真实比例：三块 1381，实际 1666 ⇒ 差额 285
    const bd: CostBreakdown = {
      name: 100,
      description: 300,
      schema: 981,
      jsonOverhead: 285,
    };
    const p = breakdownPercent(bd);
    expect(p.jsonOverhead).toBeGreaterThan(0);
    expect(p.schema).toBeGreaterThan(p.description);
    expect(p.schema).toBeGreaterThan(p.name);
  });

  it("全零不除零（返回全 0）", () => {
    const p = breakdownPercent({ name: 0, description: 0, schema: 0, jsonOverhead: 0 });
    expect(p.name).toBe(0);
    expect(Number.isNaN(p.name)).toBe(false);
  });
});

/* ── 总账 ───────────────────────────────────────────────── */

describe("totalEnabledCost", () => {
  const cost = (n: number) => ({ toolsTokensEst: n, perTool: [] });

  it("只算 enabled 的", () => {
    const servers = [
      { enabled: true, cost: cost(1000) },
      { enabled: false, cost: cost(5000) },
      { enabled: true, cost: cost(2000) },
    ];
    expect(totalEnabledCost(servers)).toBe(3000);
  });

  it("cost 为 null 的（停用）不计入", () => {
    const servers = [
      { enabled: true, cost: cost(1000) },
      { enabled: true, cost: null },
    ];
    expect(totalEnabledCost(servers)).toBe(1000);
  });

  it("全停用 ⇒ 0", () => {
    expect(totalEnabledCost([{ enabled: false, cost: cost(9000) }])).toBe(0);
  });
});

describe("dominantShare", () => {
  const cost = (n: number) => ({ toolsTokensEst: n, perTool: [] });

  it("一条独大时接近 100", () => {
    const servers = [
      { enabled: true, cost: cost(88061) },
      { enabled: true, cost: cost(1466) },
    ];
    expect(dominantShare(servers)).toBeGreaterThan(98);
  });

  it("⭐ 只有一条 server 时返回 100（不是 0）", () => {
    // ⚠️ 这时候「它占全部」是事实，返回 0 会让界面显示「占 0%」自相矛盾
    expect(dominantShare([{ enabled: true, cost: cost(500) }])).toBe(100);
  });

  it("没有启用的 ⇒ 0（不除零）", () => {
    expect(dominantShare([{ enabled: false, cost: cost(100) }])).toBe(0);
  });
});

describe("windowShare", () => {
  it("按 128k 窗口折算", () => {
    expect(windowShare(CONTEXT_WINDOW)).toBe(100);
    expect(windowShare(CONTEXT_WINDOW / 2)).toBeCloseTo(50, 5);
  });

  it("超过窗口也封顶 100（不显示 150%）", () => {
    expect(windowShare(CONTEXT_WINDOW * 2)).toBe(100);
  });

  it("0 ⇒ 0", () => {
    expect(windowShare(0)).toBe(0);
  });
});

/* ── 安装方式 ───────────────────────────────────────────── */

describe("installKind", () => {
  it("远程", () => {
    expect(installKind(hubEntry("a", "s"))).toBe("remote");
  });

  it("本地包按 registryType 分", () => {
    const pkg = (rt: string): HubEntry => ({
      name: "x",
      author: "",
      description: "",
      version: "1",
      install: { kind: "package", registryType: rt, identifier: "pkg" },
      env: [],
      source: "s",
    });
    expect(installKind(pkg("npm"))).toBe("npm");
    expect(installKind(pkg("pypi"))).toBe("pypi");
    expect(installKind(pkg("oci"))).toBe("oci");
    expect(installKind(pkg("something-else"))).toBe("package");
  });
});

/* ══════════════════════════════════════════════════════════
   安装形态筛选（发现页侧栏，#473 / 2026-11-21）
   ══════════════════════════════════════════════════════════ */

describe("安装形态筛选", () => {
  const pkgEntry = (name: string, rt: string): HubEntry => ({
    name,
    author: "",
    description: "",
    version: "1",
    install: { kind: "package", registryType: rt, identifier: name },
    env: [],
    source: "official",
  });

  /** 混合样本：3 remote + 2 npm + 1 pypi */
  const MIX: HubEntry[] = [
    hubEntry("a", "official"),
    pkgEntry("b", "npm"),
    hubEntry("c", "official"),
    pkgEntry("d", "npm"),
    pkgEntry("e", "pypi"),
    hubEntry("f", "official"),
  ];

  it("installKinds 按首次出现顺序去重", () => {
    expect(installKinds(MIX)).toEqual(["remote", "npm", "pypi"]);
  });

  it("⚠️ 没有出现过的形态不出现在结果里（不硬编码分类表）", () => {
    // 实测 npm 6 / pypi 0 / oci 0 —— 列上去就是三项「0」
    expect(installKinds(MIX)).not.toContain("oci");
  });

  it("countByInstall 数得对", () => {
    expect(countByInstall(MIX)).toEqual({ remote: 3, npm: 2, pypi: 1 });
  });

  it(ALL_INSTALLS + " 返回全部（不是空）", () => {
    // ⚠️ 跟 filterBySource 同一个易错点：把 "all" 当形态去 filter 会得到空数组
    expect(filterByInstall(MIX, ALL_INSTALLS)).toHaveLength(6);
  });

  it("具体形态只返回该形态的", () => {
    expect(filterByInstall(MIX, "remote").map((e) => e.name)).toEqual(["a", "c", "f"]);
    expect(filterByInstall(MIX, "npm").map((e) => e.name)).toEqual(["b", "d"]);
    expect(filterByInstall(MIX, "pypi").map((e) => e.name)).toEqual(["e"]);
  });

  it("空列表不崩", () => {
    expect(installKinds([])).toEqual([]);
    expect(countByInstall([])).toEqual({});
  });
});

/* ══════════════════════════════════════════════════════════
   ⭐ owner 分组（#473 / S3）
   ══════════════════════════════════════════════════════════ */

describe("groupByOwner", () => {
  type View = Parameters<typeof groupByOwner>[0][number];

  /** 造一条最小的 view —— 只填这个函数真的会看的字段 */
  const v = (id: string, owner: string | null, present = true): View =>
    ({
      id,
      name: id,
      owner: owner ?? undefined,
      enabled: true,
      status: "stopped",
      tools: [],
      uiResources: [],
      cost: null,
      configPresent: present,
      endpoint: "",
    }) as View;

  it("公共（owner 为 null）排在最前", () => {
    const groups = groupByOwner([v("t2.gitea", "t2"), v("gitea", null)]);
    expect(groups[0].owner).toBeNull();
    expect(groups[0].servers.map((s) => s.id)).toEqual(["gitea"]);
  });

  it("其余按 owner 名字母序（不按工具数、不按成本）", () => {
    const groups = groupByOwner([
      v("t3.gitea", "t3"),
      v("adai.gitea", "adai"),
      v("t1.gitea", "t1"),
    ]);
    expect(groups.map((g) => g.owner)).toEqual(["adai", "t1", "t3"]);
  });

  it("同一个 owner 的多条归到一组，组内保持原顺序", () => {
    const groups = groupByOwner([
      v("t1.alpha", "t1"),
      v("t1.beta", "t1"),
      v("gitea", null),
    ]);
    const t1 = groups.find((g) => g.owner === "t1")!;
    expect(t1.servers.map((s) => s.id)).toEqual(["t1.alpha", "t1.beta"]);
  });

  it("⭐⭐ configPresent 为 false 的不出现在分组里", () => {
    // 这条守的就是煊那句：「没有落盘配置的，无法开关，也不需要被用户知道」
    const groups = groupByOwner([
      v("gitea", null),
      v("ghost", null, false),
      v("phantom", null, false),
    ]);
    const ids = groups.flatMap((g) => g.servers.map((s) => s.id));
    expect(ids).toEqual(["gitea"]);
    expect(ids).not.toContain("ghost");
    expect(ids).not.toContain("phantom");
  });

  it("全都被过滤掉时返回空数组（不是返回一组空的）", () => {
    expect(groupByOwner([v("ghost", null, false)])).toEqual([]);
  });

  it("空输入 ⇒ 空输出", () => {
    expect(groupByOwner([])).toEqual([]);
  });

  it("过滤后某组没了就不出现那个组", () => {
    // t2 唯一那条是内置的 ⇒ 整个 t2 组不该出现
    const groups = groupByOwner([v("gitea", null), v("t2.x", "t2", false)]);
    expect(groups.map((g) => g.owner)).toEqual([null]);
  });
});

/* ══════════════════════════════════════════════════════════
   ⭐ 翻页请求（#473 搜索接服务端，2026-11-21）
   ══════════════════════════════════════════════════════════ */

describe("nextPageQuery", () => {
  it("没有 cursor ⇒ 不翻页（null，不是「翻一个空页」）", () => {
    expect(nextPageQuery(null, "github", "github")).toBeNull();
  });

  it("⭐⭐ 翻页**必须**带着产生当前列表的那个词", () => {
    // 漏了 query：第 2 页起混进全量数据，界面完全看不出来
    expect(nextPageQuery("C1", "github", "github")).toEqual({ cursor: "C1", query: "github" });
  });

  it("浏览态（没搜索）翻页也带着空词 —— 空串 = 不筛，不是「别带」", () => {
    expect(nextPageQuery("C1", "", "")).toEqual({ cursor: "C1", query: "" });
  });

  it("⭐⭐ 输入框改了词、新结果还没回来 ⇒ 不许翻页", () => {
    expect(nextPageQuery("C1", "github", "postgres")).toBeNull();
  });

  it("输入框多打了空格不算改词（trim 之后再比）", () => {
    expect(nextPageQuery("C1", "github", "  github  ")).toEqual({ cursor: "C1", query: "github" });
  });

  it("清空搜索框（列表还是旧词的结果）⇒ 不许翻页", () => {
    expect(nextPageQuery("C1", "github", "")).toBeNull();
  });
});

/* ══════════════════════════════════════════════════════════════
 * 安装表单（#798）
 * ══════════════════════════════════════════════════════════════ */

describe("splitCommand —— 命令分词", () => {
  it("最常见的形态：npx -y <包名>", () => {
    expect(splitCommand("npx -y @modelcontextprotocol/server-github")).toEqual({
      ok: true,
      command: "npx",
      args: ["-y", "@modelcontextprotocol/server-github"],
    });
  });

  it("多个连续空格不产生空参数", () => {
    expect(splitCommand("npx   -y    foo")).toEqual({
      ok: true,
      command: "npx",
      args: ["-y", "foo"],
    });
  });

  it("⭐⭐ 引号里的空格不切 —— 切错了就是另一个包", () => {
    expect(splitCommand('npx -y "@scope/pkg" --flag "a b"')).toEqual({
      ok: true,
      command: "npx",
      args: ["-y", "@scope/pkg", "--flag", "a b"],
    });
  });

  it("单引号同理", () => {
    expect(splitCommand("run 'a b' c")).toEqual({
      ok: true,
      command: "run",
      args: ["a b", "c"],
    });
  });

  it("token 中间的引号也能用（--flag=\"a b\"）", () => {
    expect(splitCommand('foo --flag="a b"')).toEqual({
      ok: true,
      command: "foo",
      args: ["--flag=a b"],
    });
  });

  it("不同种引号互不干扰：单引号里的双引号是普通字符", () => {
    expect(splitCommand(`foo 'a"b'`)).toEqual({
      ok: true,
      command: "foo",
      args: ['a"b'],
    });
  });

  it("空引号是一个真空参数（不是「没有这个参数」）", () => {
    expect(splitCommand('foo "" bar')).toEqual({
      ok: true,
      command: "foo",
      args: ["", "bar"],
    });
  });

  it("引号没闭合 ⇒ 报 unclosed（不是「静默当成没有引号」）", () => {
    expect(splitCommand('npx "unclosed')).toEqual({ ok: false, reason: "unclosed" });
  });

  it("空 / 全空白 ⇒ 报 empty", () => {
    expect(splitCommand("")).toEqual({ ok: false, reason: "empty" });
    expect(splitCommand("   \t ")).toEqual({ ok: false, reason: "empty" });
  });
});

describe("shortNameFromRegistry —— 从反向 DNS 派生短名", () => {
  it("取 / 右边", () => {
    expect(shortNameFromRegistry("ai.1325/mcp")).toBe("mcp");
    expect(shortNameFromRegistry("ai.adside/adside")).toBe("adside");
  });

  it("⭐⭐ 点必须被清掉 —— 短名里的点是归属分隔符，Rust 侧会拦", () => {
    const got = shortNameFromRegistry("acme/foo.bar");
    expect(got).not.toContain(".");
    expect(got).toBe("foo-bar");
  });

  it("拿不到就回 mcp（不抛错 —— 名字用户可以改）", () => {
    expect(shortNameFromRegistry("")).toBe("mcp");
    expect(shortNameFromRegistry("///")).toBe("mcp");
  });

  it("保住下划线和连字符", () => {
    expect(shortNameFromRegistry("x/my-mcp_2")).toBe("my-mcp_2");
  });
});

describe("suggestCommand —— registry 不给命令，这行是我们拼的", () => {
  it("npm ⇒ npx -y（实测 registry 里 package 型 6/6 条全是 npm）", () => {
    expect(suggestCommand("npm", "@extremely-agency/mcp")).toBe("npx -y @extremely-agency/mcp");
  });

  it("pypi ⇒ uvx", () => {
    expect(suggestCommand("pypi", "some-mcp")).toBe("uvx some-mcp");
  });

  it("不认识的类型 ⇒ 只给 identifier（**别编一个不存在的运行器**）", () => {
    expect(suggestCommand("oci", "ghcr.io/x/y")).toBe("ghcr.io/x/y");
  });
});

describe("packageCommand —— 有 runtimeHint / runtimeArguments 时的启动命令（唯一拼法）", () => {
  it("⭐ sculta 真形状：npx + runtimeArgs(-y -p sculta-3d) + packageArguments(sculta-mcp)", () => {
    expect(
      packageCommand({
        registryType: "npm",
        identifier: "sculta-3d",
        runtimeHint: "npx",
        runtimeArgs: ["-y", "-p", "sculta-3d"],
        args: ["sculta-mcp"],
      }),
    ).toBe("npx -y -p sculta-3d sculta-mcp");
    // 阴性对照：全切回 token，跑得起来的就是这串
    const split = splitCommand("npx -y -p sculta-3d sculta-mcp");
    expect(split).toEqual({
      ok: true,
      command: "npx",
      args: ["-y", "-p", "sculta-3d", "sculta-mcp"],
    });
  });

  it("⭐ runtimeArgs 已有 -y 不重复补；没写时 npx 补一个（老行为）", () => {
    expect(
      packageCommand({
        registryType: "npm",
        identifier: "pkg",
        runtimeHint: "npx",
        runtimeArgs: ["--yes", "-p", "pkg"],
      }),
    ).toBe("npx --yes -p pkg");
    expect(
      packageCommand({
        registryType: "npm",
        identifier: "pkg",
        runtimeHint: "npx",
        runtimeArgs: ["-p", "pkg"],
      }),
    ).toBe("npx -y -p pkg");
  });

  it("没 runtimeHint 但有 runtimeArgs ⇒ 按 registryType 默认启动器拼", () => {
    expect(
      packageCommand({
        registryType: "npm",
        identifier: "pkg",
        runtimeArgs: ["-p", "pkg"],
        args: ["bin"],
      }),
    ).toBe("npx -y -p pkg bin");
    expect(
      packageCommand({
        registryType: "pypi",
        identifier: "pkg",
        runtimeArgs: ["--from", "pkg==1.0"],
        args: ["srv"],
      }),
    ).toBe("uvx --from pkg==1.0 srv");
    expect(
      packageCommand({ registryType: "oci", identifier: "img", runtimeArgs: ["--x"] }),
    ).toBe("img --x");
  });

  it("无 runtimeHint / runtimeArgs ⇒ 跟 suggestCommand 一致（单一拼法）", () => {
    expect(packageCommand({ registryType: "npm", identifier: "a" })).toBe(
      suggestCommand("npm", "a"),
    );
    expect(packageCommand({ registryType: "npm", identifier: "a", args: ["--stdio"] })).toBe(
      "npx -y a --stdio",
    );
  });

  it("参数带空格 ⇒ 加引号，切回来还是一个 token", () => {
    const cmd = packageCommand({
      registryType: "npm",
      identifier: "pkg",
      runtimeHint: "npx",
      runtimeArgs: ["--flag=two words"],
    });
    expect(cmd).toBe('npx -y "--flag=two words"');
    const split = splitCommand(cmd);
    expect(split.ok && split.args).toEqual(["-y", "--flag=two words"]);
  });
});
/* ── 粘贴 JSON → 表单草稿（#808 阶段 2）─────────────���────────── */

describe("parseMcpJson", () => {
  it("标准 mcpServers + command ⇒ stdio，参数带回原样", () => {
    const r = parseMcpJson(
      '{"mcpServers":{"everything":{"command":"npx","args":["-y","@modelcontextprotocol/server-everything"]}}}',
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.draft.kind).toBe("stdio");
    expect(r.draft.short).toBe("everything");
    expect(r.draft.cmdLine).toBe(
      "npx -y @modelcontextprotocol/server-everything",
    );
    // ⭐ 拼出来的这句必须能被 splitCommand 切回原样，否则预览就是在骗人
    const back = splitCommand(r.draft.cmdLine);
    expect(back.ok && back.args).toEqual([
      "-y",
      "@modelcontextprotocol/server-everything",
    ]);
  });

  it("⭐ 参数带空格 ⇒ 加引号，切回来还是一个参数", () => {
    const r = parseMcpJson(
      '{"mcpServers":{"x":{"command":"run","args":["--flag","a b"]}}}',
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    const back = splitCommand(r.draft.cmdLine);
    expect(back.ok && back.args).toEqual(["--flag", "a b"]);
  });

  it("参数里含双引号 ⇒ 用单引号包（splitCommand 不认反斜杠转义）", () => {
    const r = parseMcpJson(
      '{"mcpServers":{"x":{"command":"run","args":["say \\"hi\\""]}}}',
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    const back = splitCommand(r.draft.cmdLine);
    expect(back.ok && back.args).toEqual(['say "hi"']);
  });

  it("url ⇒ http，headers 名字收进来、值留空", () => {
    const r = parseMcpJson(
      '{"mcpServers":{"remote":{"url":"https://x.test/mcp","headers":{"Authorization":"Bearer t"}}}}',
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.draft.kind).toBe("http");
    expect(r.draft.url).toBe("https://x.test/mcp");
    expect(r.draft.rows).toEqual([{ k: "Authorization", v: "Bearer t" }]);
  });

  it("env 的数字值转字符串（README 里真有 PORT:3000 这种）", () => {
    const r = parseMcpJson(
      '{"mcpServers":{"x":{"command":"run","env":{"PORT":3000}}}}',
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.draft.rows).toEqual([{ k: "PORT", v: "3000" }]);
  });

  it("没有 mcpServers 外壳的单个对象也认", () => {
    const r = parseMcpJson('{"mine":{"command":"/usr/local/bin/mine"}}');
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.draft.short).toBe("mine");
    expect(r.draft.cmdLine).toBe("/usr/local/bin/mine");
  });

  it("registry 原始条目（remotes）⇒ http，短名剥掉命名空间", () => {
    const r = parseMcpJson(
      '{"name":"ai.adside/adside","title":"Adside","remotes":[{"type":"streamable-http","url":"https://a.test/mcp","headers":[{"name":"Authorization","isRequired":true}]}]}',
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.draft.kind).toBe("http");
    expect(r.draft.url).toBe("https://a.test/mcp");
    expect(r.draft.short).toBe("adside");
    expect(r.draft.rows).toEqual([{ k: "Authorization", v: "" }]);
  });

  it("registry 原始条目（packages）⇒ stdio，命令用 suggestCommand 拼", () => {
    const r = parseMcpJson(
      '{"name":"ac.x/y","packages":[{"registryType":"npm","identifier":"@x/y","environmentVariables":[{"name":"KEY","isRequired":true}]}]}',
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.draft.kind).toBe("stdio");
    expect(r.draft.cmdLine).toBe("npx -y @x/y");
    expect(r.draft.rows).toEqual([{ k: "KEY", v: "" }]);
  });

  it("⭐ registry 原始条目（packages + runtimeArguments）⇒ 启动命令带上 runtimeArgs", () => {
    const r = parseMcpJson(
      JSON.stringify({
        name: "com.sculta/sculta",
        title: "Sculta",
        packages: [
          {
            registryType: "npm",
            identifier: "sculta-3d",
            runtimeHint: "npx",
            runtimeArguments: [
              { type: "named", name: "-y" },
              { type: "named", name: "-p", value: "sculta-3d" },
            ],
            packageArguments: [{ type: "positional", value: "sculta-mcp" }],
          },
        ],
      }),
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.draft.kind).toBe("stdio");
    expect(r.draft.cmdLine).toBe("npx -y -p sculta-3d sculta-mcp");
    expect(r.draft.short).toBe("sculta");
  });

  it("⭐ 多条 mcpServers ⇒ 取第一条，并用 note 说出来（不静默）", () => {
    const r = parseMcpJson(
      '{"mcpServers":{"a":{"command":"run-a"},"b":{"command":"run-b"}}}',
    );
    expect(r.ok).toBe(true);
    if (!r.ok) return;
    expect(r.draft.short).toBe("a");
    // ⚠️ 只回结构化信息，**不回文案** —— 文案归 i18n（check:i18n 会红）
    expect(r.extra).toEqual({ used: "a", total: 2 });
  });

  it("单条时 extra 为 null（不无话找话）", () => {
    const r = parseMcpJson('{"mcpServers":{"a":{"command":"run"}}}');
    expect(r.ok && r.extra).toBeNull();
  });

  it("sse 单独报——不是格式错，是我们不支持", () => {
    const r = parseMcpJson(
      '{"mcpServers":{"x":{"type":"sse","url":"https://x.test/sse"}}}',
    );
    expect(r).toEqual({ ok: false, reason: "sse" });
  });

  it("registry 条目只有 sse remote ⇒ 同样报 sse", () => {
    const r = parseMcpJson(
      '{"name":"a/b","remotes":[{"type":"sse","url":"https://x.test/sse"}]}',
    );
    expect(r).toEqual({ ok: false, reason: "sse" });
  });

  it("空 / 语法错 / 形状不对，三种分得开（错误话不一样）", () => {
    expect(parseMcpJson("   ")).toEqual({ ok: false, reason: "empty" });
    expect(parseMcpJson("{oops")).toEqual({ ok: false, reason: "syntax" });
    expect(parseMcpJson("[1,2,3]")).toEqual({ ok: false, reason: "shape" });
    expect(parseMcpJson('{"a":1}')).toEqual({ ok: false, reason: "shape" });
  });
});

/* ══════════════════════════════════════════════════════════
   serverHeadline —— #1058 阶段 0.6
   ══════════════════════════════════════════════════════════ */

describe("serverHeadline", () => {
  /** 造一条 serverHeadline 真的会看的字段 */
  const s = (
    over: Partial<Parameters<typeof serverHeadline>[0]> = {}
  ): Parameters<typeof serverHeadline>[0] => ({
    enabled: true,
    status: "ready",
    tools: [],
    capability: null,
    ...over,
  });

  /** 一个「tools/list 回 401」的 capability —— 这是本 issue 的主角 */
  const needsAuth = {
    fetched: false,
    needsAuth: true,
    declaresTools: true,
    loginEntry: "https://as.example.com/.well-known/oauth-protected-resource",
    error: "HTTP 401，需要登录",
  };

  /**
   * ⚠️ **这是回归判据本身。**
   *
   * 修复前：`tools.length === 0` 且 `status === "ready"` ⇒ 界面说「0 个工具」，
   * 绿点。要登录这件事在界面上**一个字都没有**。
   */
  it("要登录 ⇒ 说「要登录」+ 给入口，不许说成「0 个工具」", () => {
    const h = serverHeadline(s({ capability: needsAuth }));
    expect(h.kind).toBe("needsAuth");
    if (h.kind === "needsAuth") {
      expect(h.loginEntry).toBe(
        "https://as.example.com/.well-known/oauth-protected-resource"
      );
    }
  });

  it("取不到但非登录 ⇒ unavailable，原因带出来（也不许说 0 个）", () => {
    const h = serverHeadline(
      s({
        capability: {
          fetched: false,
          needsAuth: false,
          declaresTools: false,
          loginEntry: null,
          error: "超时：等 30s 没回包",
        },
      })
    );
    expect(h.kind).toBe("unavailable");
    if (h.kind === "unavailable") expect(h.reason).toContain("超时");
  });

  it("真取到了 0 个、它也没自报 ⇒ 正常的「0 个工具」", () => {
    const h = serverHeadline(
      s({
        capability: {
          fetched: true,
          needsAuth: false,
          declaresTools: false,
          loginEntry: null,
          error: null,
        },
      })
    );
    expect(h).toEqual({ kind: "tools", count: 0, suspicious: false });
  });

  it("它说自己有工具却一个没给 ⇒ 标可疑（但不是错误）", () => {
    const h = serverHeadline(
      s({
        capability: {
          fetched: true,
          needsAuth: false,
          declaresTools: true,
          loginEntry: null,
          error: null,
        },
      })
    );
    expect(h).toEqual({ kind: "tools", count: 0, suspicious: true });
  });

  it("人关掉的优先于「要登录」—— 否则一个关着的东西会被催去登录", () => {
    const h = serverHeadline(s({ enabled: false, capability: needsAuth }));
    expect(h.kind).toBe("disabled");
  });

  it("没起 / 挂了 走各自的分支，不说成「取不到」（那时根本没有 capability）", () => {
    expect(serverHeadline(s({ status: "stopped" })).kind).toBe("stopped");
    expect(serverHeadline(s({ status: "failed" })).kind).toBe("failed");
  });

  it("老后端不发 capability ⇒ 降级成数工具数，不许说成「取不到」", () => {
    const h = serverHeadline(
      s({ capability: undefined, tools: [{ name: "a" } as never] })
    );
    expect(h).toEqual({ kind: "tools", count: 1, suspicious: false });
  });
});

/* ═══════════════════════════════════════════════════════════════════════
 * OAuth 授权四态（#1058 阶段 3a-2）
 *
 * ## 这一组在钉什么
 *
 * 授权在界面上有**两个轴**：`capability`（对方这次给不给工具）和
 * `auth`（票在我们盘上有没有）。四支后端状态 × 六种 headline 组合起来
 * 是 24 种，界面最容易犯的错是「拿一个顶替另一个」：
 *
 * - 「已连接」被当成「工具能用了」 ⇒ 票过期了人还在一头雾水
 * - 「0 个工具」被当成「不用登录」 ⇒ 那正是 #1058 的起点
 *
 * ⇒ 逻辑全在 `model.ts` 的纯函数里，组件只渲染。
 * ═══════════════════════════════════════════════════════════════════════ */

describe("canConnect —— 「连接」按钮出不出现（判据只有一个来源）", () => {
  const needsAuth = {
    fetched: false,
    needsAuth: true,
    declaresTools: true,
    loginEntry: "https://as.example.com/.well-known/oauth-protected-resource",
    error: "HTTP 401，需要登录",
  };

  const row = (over: Record<string, unknown> = {}) =>
    ({
      id: "s",
      name: "s",
      endpoint: "https://x/mcp",
      enabled: true,
      status: "ready",
      tools: [],
      uiResources: [],
      cost: null,
      capability: null,
      configPresent: true,
      ...over,
    }) as never;

  it("要登录 ⇒ 给按钮（这是唯一的入口）", () => {
    expect(canConnect(row({ capability: needsAuth }))).toBe(true);
  });

  /*
   * ⚠️ 这条是负控，也是最重要的那条。
   *
   * 「0 个工具」有两个答案：它真没工具 / 它要登录。`fetched: true` +
   * `tools: []` 是**前者**，绝不能在界面上长出「连接」按钮 ——
   * 那会让用户对着一个不需要登录的 server 白点一趟。
   */
  it("取到了但一个工具都没有 ⇒ 不给按钮（0 个工具 ≠ 要登录）", () => {
    const cap = {
      fetched: true,
      needsAuth: false,
      declaresTools: false,
      loginEntry: null,
      error: null,
    };
    expect(canConnect(row({ capability: cap }))).toBe(false);
  });

  it("人关掉的 / 没起 ⇒ 不给按钮", () => {
    expect(canConnect(row({ enabled: false, capability: needsAuth }))).toBe(false);
    expect(canConnect(row({ status: "stopped", capability: needsAuth }))).toBe(false);
  });

  /*
   * ⭐⭐ **`failed` + needsAuth ⇒ 给按钮**（2026-11-29 真机 Sentry 撞的）
   *
   * ## 这是一条**改过**的判据，说清为什么
   *
   * 它以前是这一条：
   *
   * ```js
   * expect(canConnect(row({ status: "failed", capability: needsAuth }))).toBe(false);
   * ```
   *
   * 那时它**恒真** —— 后端 `McpServerStatus::Failed` 只剩一句人话字符串，
   * `capability` 永远是 `null`，所以「failed + needsAuth」这个组合
   * **在真实数据里不存在**。它守的是一个永远不会发生的情况。
   *
   * 而真机上它发生得很频繁：Sentry 的 401 落在 **`initialize`**（不是
   * `tools/list`），所以它 status = `failed`、capability = `needsAuth`。
   *
   * ⇒ 旧断言一改成「后端把类型留住」之后，就会把一个**该给按钮**的场景
   *    判成「不给」—— 那不是它想守的东西，是它没预料到的东西。
   *
   * ⚠️ 下面那条负控仍在：`failed` 但**没有**登录挑战（连接被拒 / 协议错）
   *    一律不给按钮 —— 那是旧断言真正的本意。
   */
  it("挂了但确实要登录（initialize 就 401）⇒ 给按钮", () => {
    expect(canConnect(row({ status: "failed", capability: needsAuth }))).toBe(true);
  });

  it("挂了但**不是**登录问题 ⇒ 不给按钮（重登治不了它）", () => {
    const notAuth = {
      fetched: false,
      needsAuth: false,
      declaresTools: false,
      loginEntry: null,
      error: "connection refused",
    };
    expect(canConnect(row({ status: "failed", capability: notAuth }))).toBe(false);
    // ⚠️ 连 capability 都没有的 failed（老后端 / 没探测过）也不给
    expect(canConnect(row({ status: "failed", capability: null }))).toBe(false);
  });

  it("取不到但非登录（超时 / 5xx）⇒ 不给按钮（重登治不了它）", () => {
    const cap = {
      fetched: false,
      needsAuth: false,
      declaresTools: false,
      loginEntry: null,
      error: "超时：等 30s 没回包",
    };
    expect(canConnect(row({ capability: cap }))).toBe(false);
  });
});

describe("shouldShowAuthBlock —— 整块出不出现", () => {
  /** 最小 server 夹具 —— 只要 `shouldShowAuthBlock` 实际读的那几个字段 */
  type SrvArg = Parameters<typeof shouldShowAuthBlock>[0];
  const srv = (capability: unknown, over: Record<string, unknown> = {}) =>
    ({ enabled: true, status: "ready", tools: [], capability, ...over }) as unknown as SrvArg;

  const NEEDS = {
    fetched: false,
    needsAuth: true,
    declaresTools: true,
    loginEntry: "https://as.example.com/.well-known/oauth-protected-resource",
  };
  const NO_NEED = { fetched: true, needsAuth: false, declaresTools: true, loginEntry: null };

  /*
   * ⚠️⚠️ 这几条守的是**一个真的写错过的东西**。
   *
   * 第一版组件里写的是 `canConnect(s) || (auth && auth.state !== "idle")`。
   * 点完「断开」之后：重连把 `capability` 刷成 `fetched:true / needsAuth:false`，
   * `auth` 又已经是 `idle` ⇒ 两个条件同时不成立 ⇒ 整块消失。
   * 于是「对方那边可能还挂着这个应用」那句**一次都显示不出来** ——
   * 而当时所有单元测试都是绿的（它们测的是纯函数，不是「块在不在」）。
   */
  it("断开之后（idle + 有撤销消息）⇒ 还得显示", () => {
    expect(
      shouldShowAuthBlock(
        srv(NO_NEED),
        { state: "idle" },
        { kind: "notAttempted", detail: "对方没提供撤销端点" }
      )
    ).toBe(true);
  });

  it("要登录 ⇒ 显示（给入口）", () => {
    expect(shouldShowAuthBlock(srv(NEEDS), null, null)).toBe(true);
  });

  it("票在 / 在飞 / 失败 ⇒ 显示", () => {
    const s = srv(NEEDS);
    expect(shouldShowAuthBlock(s, { state: "connected", expiresAt: null }, null)).toBe(true);
    expect(shouldShowAuthBlock(s, { state: "starting" }, null)).toBe(true);
    expect(
      shouldShowAuthBlock(s, { state: "failed", stage: "store", message: "x", retryable: true }, null)
    ).toBe(true);
  });

  /* 反面控制：什么都不成立时**不许**留一块空壳。 */
  it("不需要登录 + idle + 没撤销消息 ⇒ 不显示", () => {
    expect(
      shouldShowAuthBlock(
        srv(NO_NEED),
        { state: "idle" },
        null
      )
    ).toBe(false);
    expect(
      shouldShowAuthBlock(
        srv(NO_NEED),
        null,
        null
      )
    ).toBe(false);
  });
});

describe("canCancelAuth —— 只有真有一条在飞的授权时才有「取消」", () => {
  it("starting / pending ⇒ 给「取消」", () => {
    expect(canCancelAuth({ state: "starting" })).toBe(true);
    expect(
      canCancelAuth({ state: "pending", authUrl: "https://as/a?x=1", expiresInSecs: 120 })
    ).toBe(true);
  });

  /*
   * ⚠️ **没有在飞的授权时不许给按钮。**
   *
   * `connected` 时给一个「取消」，用户点下去只会得到一句
   * 「本来就没有在跑的」—— 而他会怀疑是自己点错了。
   */
  it("idle / connected / failed / null ⇒ 不给", () => {
    expect(canCancelAuth({ state: "idle" })).toBe(false);
    expect(canCancelAuth({ state: "connected", expiresAt: null })).toBe(false);
    expect(
      canCancelAuth({ state: "failed", stage: "waiting", message: "人没点完", retryable: true })
    ).toBe(false);
    expect(canCancelAuth(null)).toBe(false);
    expect(canCancelAuth(undefined)).toBe(false);
  });
});

describe("canRetryAuth / canDisconnectAuth —— 按钮只出现在它真能起作用的时候", () => {
  it("失败但可重试 ⇒ 给「重新授权」", () => {
    expect(
      canRetryAuth({ state: "failed", stage: "waiting", message: "人没点完", retryable: true })
    ).toBe(true);
  });

  /*
   * ⚠️ 不可重试时**不给按钮**：再点一百次也是一样的结果。
   * 给一个注定失败的按钮，比不给更坏 —— 人会以为「是我点得不对」。
   */
  it("失败且不可重试（对方文档不对 / 我们内部坏了）⇒ 不给按钮", () => {
    expect(
      canRetryAuth({ state: "failed", stage: "discovery", message: "文档不对", retryable: false })
    ).toBe(false);
  });

  it("没失败（空 / 在飞 / 已连接）⇒ 不给重试按钮", () => {
    expect(canRetryAuth(null)).toBe(false);
    expect(canRetryAuth({ state: "idle" })).toBe(false);
    expect(canRetryAuth({ state: "starting" })).toBe(false);
    expect(canRetryAuth({ state: "connected", expiresAt: null })).toBe(false);
  });

  it("只有 connected 才给「断开」", () => {
    expect(canDisconnectAuth({ state: "connected", expiresAt: null })).toBe(true);
    expect(canDisconnectAuth({ state: "idle" })).toBe(false);
    expect(canDisconnectAuth({ state: "pending", authUrl: "u", expiresInSecs: 9 })).toBe(false);
    expect(canDisconnectAuth(null)).toBe(false);
  });
});

describe("shouldReconnect —— 拿到票之后要不要重连一次", () => {
  /*
   * ⚠️ **为什么需要这条**：`store` 里拿到票 ≠ 已经连上的那条连接会换票。
   * 那条连接的 transport 是**授权前**建的（手里没 token），
   * 所以工具还是取不到。界面必须在「刚变成 connected」那一次重连，
   * 否则用户看到的是「已连接」+「取不到工具」—— 两个都对，但合起来像坏了。
   *
   * 判据：**边沿触发**（上一次不是 connected，这一次是），不是电平触发 ——
   * 电平触发会在每秒轮询里反复重连，那是刷屏式的重启。
   */
  it("从未连接变成已连接 ⇒ 重连一次", () => {
    expect(shouldReconnect(null, { state: "connected", expiresAt: null })).toBe(true);
    expect(shouldReconnect({ state: "idle" }, { state: "connected", expiresAt: null })).toBe(true);
    expect(
      shouldReconnect({ state: "pending", authUrl: "u", expiresInSecs: 9 }, { state: "connected", expiresAt: null })
    ).toBe(true);
  });

  it("已经是已连接、又读到已连接 ⇒ 不重连（每秒轮询不许刷屏重启）", () => {
    expect(
      shouldReconnect({ state: "connected", expiresAt: null }, { state: "connected", expiresAt: 123 })
    ).toBe(false);
  });

  it("断开 / 在飞 / 失败 ⇒ 不重连", () => {
    expect(shouldReconnect({ state: "connected", expiresAt: null }, { state: "idle" })).toBe(false);
    expect(shouldReconnect(null, { state: "starting" })).toBe(false);
    expect(shouldReconnect(null, { state: "failed", stage: "bind", message: "x", retryable: true })).toBe(false);
  });
});

describe("authExpiryKind —— 票还剩多久（不知道就说不知道）", () => {
  /*
   * ⚠️ `expiresAt: null` 是**对方没给 `expires_in`**，不是「永不过期」。
   * 说成「永久有效」是编事实 —— 最贵的谎。
   */
  it("对方没给有效期 ⇒ unknown，不许说成永不过期", () => {
    expect(authExpiryKind(null, 1000)).toBe("unknown");
  });

  it("已经过了 ⇒ expired（界面不许只写「已连接」）", () => {
    expect(authExpiryKind(999, 1000)).toBe("expired");
    expect(authExpiryKind(1000, 1000)).toBe("expired");
  });

  it("5 分钟内到期 ⇒ soon", () => {
    expect(authExpiryKind(1001, 1000)).toBe("soon");
    expect(authExpiryKind(1299, 1000)).toBe("soon");
  });

  it("还早 ⇒ ok", () => {
    expect(authExpiryKind(1300, 1000)).toBe("ok");
  });
});

describe("authVsCapabilityNote —— 票有了，对方还认吗", () => {
  /*
   * ⚠️ 这是本组最要紧的一条：`connected` **不等于**工具就能用了。
   *
   * 真会发生的场景：用户在别处撤了授权、或者票过期了而对方不看 expires_in
   * ⇒ 我们盘上还有一张票，对方照样 401。界面若只说「已连接」，
   * 用户找不到任何线索说明为什么工具是空的。
   */
  it("票在、对方还是 401 ⇒ expired（必须说出来）", () => {
    expect(
      authVsCapabilityNote({ state: "connected", expiresAt: null }, {
        fetched: false,
        needsAuth: true,
        declaresTools: true,
        loginEntry: "https://as.example.com/prm",
        error: "HTTP 401",
      })
    ).toBe("expired");
  });

  it("票在、工具也取到了 ⇒ ok", () => {
    expect(
      authVsCapabilityNote({ state: "connected", expiresAt: null }, {
        fetched: true,
        needsAuth: false,
        declaresTools: true,
        loginEntry: null,
        error: null,
      })
    ).toBe("ok");
  });

  it("没探测过（capability 缺失）⇒ null，不猜", () => {
    expect(authVsCapabilityNote({ state: "connected", expiresAt: null }, null)).toBe(null);
    expect(authVsCapabilityNote({ state: "connected", expiresAt: null }, undefined)).toBe(null);
  });

  it("还没连上 ⇒ null（这时「票在不在」还没意义）", () => {
    expect(authVsCapabilityNote({ state: "idle" }, { fetched: false, needsAuth: true, declaresTools: true, loginEntry: "x", error: "401" })).toBe(null);
  });
});

describe("nextRegistryId", () => {
  it("空列表从 custom-1 开始", () => {
    expect(nextRegistryId([])).toBe("custom-1");
  });

  it("跳过已占用的编号（取最小未用的）", () => {
    expect(nextRegistryId([{ id: "builtin" }, { id: "custom-1" }])).toBe("custom-2");
    expect(nextRegistryId([{ id: "custom-1" }, { id: "custom-3" }])).toBe("custom-2");
  });

  it("生成的 id 是 ASCII、文件名安全（Rust validate_id 只收字母数字 - _ .）", () => {
    const id = nextRegistryId([{ id: "builtin" }]);
    expect(id).toMatch(/^[A-Za-z0-9._-]+$/);
    expect(id.startsWith(".")).toBe(false);
  });
});

/* ══════════════════════════════════════════════════════════
   ⭐ 标签筛选（dgc registry 的 `_meta["cn.digitego/registry"].tags`）
   ══════════════════════════════════════════════════════════ */

describe("标签筛选", () => {
  const TAGGED: HubEntry[] = [
    { ...hubEntry("a", "builtin"), tags: ["文档", "搜索"] },
    { ...hubEntry("b", "builtin"), tags: ["搜索"] },
    { ...hubEntry("c", "builtin"), tags: ["搜索"] },
    hubEntry("d", "official"), // 没打标签（官方源常态）
  ];

  it("tagOptions 只含真的有的标签，按条数从多到少", () => {
    expect(tagOptions(TAGGED)).toEqual([
      { tag: "搜索", count: 3 },
      { tag: "文档", count: 1 },
    ]);
    expect(tagOptions([])).toEqual([]);
  });

  it(ALL_TAGS + " 返回全部；具体标签只返回带该标签的", () => {
    expect(filterByTag(TAGGED, ALL_TAGS)).toHaveLength(4);
    expect(filterByTag(TAGGED, "搜索").map((e) => e.name)).toEqual(["a", "b", "c"]);
    expect(filterByTag(TAGGED, "文档").map((e) => e.name)).toEqual(["a"]);
  });

  it("⭐ 阴性对照：没打标签的条目在具体 tag 下不匹配（不被当空标签）", () => {
    expect(filterByTag(TAGGED, "搜索").map((e) => e.name)).not.toContain("d");
    expect(filterByTag(TAGGED, "不存在的标签")).toEqual([]);
  });

  it("ALL_TAGS 不是 \"all\"（标签值可能真是 all）", () => {
    expect(ALL_TAGS).not.toBe("all");
    const withAll = [{ ...hubEntry("x", "builtin"), tags: ["all"] }];
    expect(filterByTag(withAll, "all").map((e) => e.name)).toEqual(["x"]);
    expect(filterByTag(withAll, ALL_TAGS)).toHaveLength(1);
  });
});

describe("authBadgeLabel", () => {
  const L = { authOAuth: "O!", authDgcToken: "D!", authApiKey: "K!", authNone: "N!" };

  it("四个已知枚举按字面映射（OAuth 是大写）", () => {
    expect(authBadgeLabel("OAuth", L)).toBe("O!");
    expect(authBadgeLabel("dgc-token", L)).toBe("D!");
    expect(authBadgeLabel("api-key", L)).toBe("K!");
    expect(authBadgeLabel("none", L)).toBe("N!");
  });

  it("小写 oauth 不算 OAuth（按字面比，不 toLowerCase）⇒ 照原文", () => {
    expect(authBadgeLabel("oauth", L)).toBe("oauth");
  });

  it("未知值照原文显示；没声明 ⇒ undefined", () => {
    expect(authBadgeLabel("saml", L)).toBe("saml");
    expect(authBadgeLabel(undefined, L)).toBeUndefined();
    expect(authBadgeLabel("", L)).toBeUndefined();
  });
});

describe("isDgcTokenAuth（#1657）—— 只有字面 dgc-token 算", () => {
  it("字面 dgc-token ⇒ true", () => {
    expect(isDgcTokenAuth("dgc-token")).toBe(true);
  });

  it("大小写变体 / 其它 enum / 空 ⇒ false（不模糊匹配）", () => {
    expect(isDgcTokenAuth("OAuth")).toBe(false);
    expect(isDgcTokenAuth("DGC-Token")).toBe(false);
    expect(isDgcTokenAuth("api-key")).toBe(false);
    expect(isDgcTokenAuth("")).toBe(false);
    expect(isDgcTokenAuth(undefined)).toBe(false);
  });
});
