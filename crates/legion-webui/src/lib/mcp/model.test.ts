import { describe, expect, it } from "vitest";

import type { HubEntry } from "./hub/types";
import type { CostBreakdown } from "./model";
import {
  ALL_INSTALLS,
  ALL_SOURCES,
  groupByOwner,
  breakdownPercent,
  costLevel,
  countByInstall,
  countBySource,
  dominantShare,
  filterByInstall,
  filterBySource,
  formatTokens,
  installKind,
  installKinds,
  nextPageQuery,
  parseMcpJson,
  searchEntries,
  serverHeadline,
  shortNameFromRegistry,
  sourceIds,
  splitCommand,
  suggestCommand,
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

  it("⭐⭐ configPresent 为 false 的不出现在分组里（内置的）", () => {
    // 这条守的就是煊那句：「stopwatch / demo 属于内置的，不需要被用户知道」
    const groups = groupByOwner([
      v("gitea", null),
      v("stopwatch", null, false),
      v("demo", null, false),
    ]);
    const ids = groups.flatMap((g) => g.servers.map((s) => s.id));
    expect(ids).toEqual(["gitea"]);
    expect(ids).not.toContain("stopwatch");
    expect(ids).not.toContain("demo");
  });

  it("全都被过滤掉时返回空数组（不是返回一组空的）", () => {
    expect(groupByOwner([v("stopwatch", null, false)])).toEqual([]);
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
