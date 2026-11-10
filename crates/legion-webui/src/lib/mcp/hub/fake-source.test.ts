import { describe, expect, it } from "vitest";
import { FakeHubSource } from "./fake-source";
import type { HubEntry } from "./types";

/**
 * 假数据源要验两件事：
 *
 * 1. **形状对**（`HubEntry` 的每个字段都在、类型都对）—— 它是 P3 界面的唯一数据，
 *    形状错的话界面会「照着错形状写」，等 P4 接真源才发现。
 * 2. **覆盖齐**（P3 要画的每一种形态都至少有一条）—— 否则界面会漏做某个分支。
 *
 * ⚠️ 这里**不验具体文案**（描述是英文、内容会变）。验的是**结构**。
 */

/** 与 `types.ts` 并行的**运行期**守卫 —— 类型只在编译期存在，假数据要真跑一遍 */
function assertEntryShape(e: HubEntry) {
  expect(typeof e.name).toBe("string");
  expect(e.name.length).toBeGreaterThan(0);
  expect(typeof e.description).toBe("string");
  expect(typeof e.version).toBe("string");
  expect(typeof e.source).toBe("string");
  expect(Array.isArray(e.env)).toBe(true);

  if (e.title !== undefined) expect(typeof e.title).toBe("string");
  if (e.isLatest !== undefined) expect(typeof e.isLatest).toBe("boolean");

  if (e.install.kind === "remote") {
    expect(typeof e.install.url).toBe("string");
    expect(e.install.url).toMatch(/^https?:\/\//);
    expect(["http", "sse"]).toContain(e.install.transport);
  } else {
    expect(e.install.kind).toBe("package");
    expect(typeof e.install.registryType).toBe("string");
    expect(typeof e.install.identifier).toBe("string");
    if (e.install.args !== undefined) expect(Array.isArray(e.install.args)).toBe(true);
  }

  for (const v of e.env) {
    expect(typeof v.name).toBe("string");
    expect(v.name.length).toBeGreaterThan(0);
    expect(typeof v.required).toBe("boolean");
    expect(typeof v.secret).toBe("boolean");
    expect(["env", "header"]).toContain(v.kind);
    if (v.description !== undefined) expect(typeof v.description).toBe("string");
  }
}

/**
 * 把 `fetch()` 的 `HubPage` 摊平成 entries。
 *
 * ⚠️ 加这个 helper 而不是把每个断言都改成 `.entries` ——
 * 测试要读的是「内容对不对」，不是「分页形状」。
 * 分页形状另有专门的 describe 去验。
 */
async function load(src: FakeHubSource) {
  return (await src.fetch()).entries;
}

describe("FakeHubSource", () => {
  it("返回 12 条，且每条形状都对", async () => {
    const entries = await load(new FakeHubSource());

    expect(entries).toHaveLength(12);
    for (const e of entries) assertEntryShape(e);
  });

  it("name 唯一（去重键不能撞）", async () => {
    const names = (await load(new FakeHubSource())).map((e) => e.name);
    expect(new Set(names).size).toBe(names.length);
  });

  it("source 都等于这个源的 id", async () => {
    const src = new FakeHubSource("builtin");
    for (const e of await load(src)) expect(e.source).toBe("builtin");

    const custom = new FakeHubSource("my-registry");
    for (const e of await load(custom)) expect(e.source).toBe("my-registry");
  });

  /**
   * ⭐ 覆盖矩阵 —— P3 界面每一种形态都要有样本，否则那个分支永远不会被画到。
   * 每一条断言都对应设计稿里的一种卡片 / 安装卡形态。
   */
  it("⭐ 覆盖齐 P3 要画的每种形态", async () => {
    const entries = await load(new FakeHubSource());

    // ① 远程 · 无 env（OAuth 那类：Sentry / Linear / Notion）
    expect(
      entries.some((e) => e.install.kind === "remote" && e.env.length === 0),
    ).toBe(true);

    // ② 远程 · header 可选 + secret（Context7 / Apex 那种 isRequired 缺省）
    expect(
      entries.some(
        (e) =>
          e.install.kind === "remote" &&
          e.env.some((v) => v.kind === "header" && !v.required && v.secret),
      ),
    ).toBe(true);

    // ③ 远程 · header 必填 + secret（GitHub / Gitea / Adside）
    expect(
      entries.some(
        (e) =>
          e.install.kind === "remote" &&
          e.env.some((v) => v.kind === "header" && v.required && v.secret),
      ),
    ).toBe(true);

    // ④ 本地包 · 无 env（Filesystem / Playwright）
    expect(
      entries.some((e) => e.install.kind === "package" && e.env.length === 0),
    ).toBe(true);

    // ⑤ 本地包 · env 必填 + secret（Postgres）
    expect(
      entries.some(
        (e) =>
          e.install.kind === "package" &&
          e.env.some((v) => v.kind === "env" && v.required && v.secret),
      ),
    ).toBe(true);

    // ⑥ 包管理器两种都要有（npm / pypi）—— 界面文案「npx」vs「uvx」靠它分支
    const registryTypes = new Set(
      entries.flatMap((e) => (e.install.kind === "package" ? [e.install.registryType] : [])),
    );
    expect(registryTypes).toEqual(new Set(["npm", "pypi"]));
  });

  /** ⚠️ 返回的是拷贝：界面就地改不能污染夹具，否则「数据看起来就是这样」是假的 */
  it("fetch 返回拷贝，改它不影响下一次", async () => {
    const src = new FakeHubSource();
    const first = (await src.fetch()).entries;
    first[0]!.name = "MUTATED";
    first[0]!.env.push({ name: "INJECTED", required: true, secret: false, kind: "env" });

    const second = (await src.fetch()).entries;
    expect(second[0]!.name).not.toBe("MUTATED");
    expect(second[0]!.env.some((v) => v.name === "INJECTED")).toBe(false);
  });

  /** 实现的是 `HubSource` —— 换真源时调用方一行不用改 */
  it("满足 HubSource 接口（有 id、fetch 返回 Promise）", async () => {
    const src = new FakeHubSource();
    expect(typeof src.id).toBe("string");
    const p = src.fetch();
    expect(p).toBeInstanceOf(Promise);
    await p;
  });
});
