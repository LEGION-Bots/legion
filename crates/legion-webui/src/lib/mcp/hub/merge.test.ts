import { describe, expect, it } from "vitest";
import { mergeEntries, mergeEntriesDetailed } from "./merge";
import type { HubEntry } from "./types";

/** 造一条最小的 HubEntry，只写被测字段 */
function entry(
  name: string,
  opts: { source?: string; isLatest?: boolean; version?: string } = {},
): HubEntry {
  return {
    name,
    author: "",
    description: `d-${name}`,
    version: opts.version ?? "1.0.0",
    install: { kind: "remote", url: `https://${name}.example.com/mcp`, transport: "http" },
    env: [],
    source: opts.source ?? "src-a",
    ...(opts.isLatest === undefined ? {} : { isLatest: opts.isLatest }),
  };
}

describe("mergeEntries — 去重", () => {
  it("同名两条 ⇒ 只留一条", () => {
    const out = mergeEntries([
      [entry("a/b", { source: "s1" })],
      [entry("a/b", { source: "s2" })],
    ]);

    expect(out).toHaveLength(1);
    expect(out[0]!.name).toBe("a/b");
  });

  it("不同名不互相影响，顺序按首次出现", () => {
    const out = mergeEntries([
      [entry("z/last", { source: "s1" }), entry("a/first", { source: "s1" })],
      [entry("m/mid", { source: "s2" })],
    ]);

    expect(out.map((e) => e.name)).toEqual(["z/last", "a/first", "m/mid"]);
  });

  it("空输入 ⇒ []", () => {
    expect(mergeEntries([])).toEqual([]);
    expect(mergeEntries([[], []])).toEqual([]);
  });
});

describe("mergeEntries — isLatest 择优", () => {
  /** ⭐ 真实场景：官方 registry 一个 name 有 3~4 个版本，只有一条 isLatest=true */
  it("⭐ 后出现的 isLatest=true 顶掉先出现的 false", () => {
    const old = entry("x/y", { source: "s1", isLatest: false, version: "1.0.0" });
    const latest = entry("x/y", { source: "s1", isLatest: true, version: "2.0.0" });

    const out = mergeEntries([[old], [latest]]);

    expect(out).toHaveLength(1);
    expect(out[0]!.version).toBe("2.0.0");
    expect(out[0]!.isLatest).toBe(true);
  });

  it("先出现的 true 不会被后出现的 false 顶掉", () => {
    const latest = entry("x/y", { source: "s1", isLatest: true, version: "2.0.0" });
    const old = entry("x/y", { source: "s2", isLatest: false, version: "1.0.0" });

    const out = mergeEntries([[latest], [old]]);

    expect(out[0]!.version).toBe("2.0.0");
  });

  /**
   * ⭐ 实测抓到的真事（2026-11-10，官方 registry 前 100 条）：
   * `ai.adako/ads` 有 **3 个版本、全部 `isLatest: false`** —— 一条最新标记都没有。
   * ⇒ **不能假设「每个 name 恰好一条 isLatest=true」**，否则取「latest」会取空。
   * 这里的兜底是「先出现的胜」，且明确记成冲突（用户能看到有别的版本）。
   */
  it("⭐ 全是 false（registry 没标任何最新）⇒ 先出现的胜，不丢条目", () => {
    const v1 = entry("ai.adako/ads", { source: "official", isLatest: false, version: "0.2.0" });
    const v2 = entry("ai.adako/ads", { source: "official", isLatest: false, version: "0.2.1" });
    const v3 = entry("ai.adako/ads", { source: "official", isLatest: false, version: "0.3.0" });

    const { entries, conflicts } = mergeEntriesDetailed([[v1], [v2], [v3]]);

    expect(entries).toHaveLength(1);
    expect(entries[0]!.version).toBe("0.2.0");
    expect(conflicts).toEqual([
      { name: "ai.adako/ads", kept: "official", dropped: ["official", "official"], reason: "duplicate" },
    ]);
  });

  it("两条都是 true（不同源各自的最新）⇒ 先出现的胜，并记为冲突", () => {
    const a = entry("x/y", { source: "s1", isLatest: true, version: "1.0.0" });
    const b = entry("x/y", { source: "s2", isLatest: true, version: "9.9.9" });

    const { entries, conflicts } = mergeEntriesDetailed([[a], [b]]);

    expect(entries[0]!.source).toBe("s1");
    expect(conflicts).toEqual([
      { name: "x/y", kept: "s1", dropped: ["s2"], reason: "duplicate" },
    ]);
  });

  /**
   * ⚠️ 这条钉的是「未知 ≠ 旧」：自定义 registry 不提供 `isLatest`（`undefined`），
   * 不能因为「另一条明确写了 false」就把它判负 —— 那会让所有自定义源的条目
   * 在跟官方源撞名时**永远输**。
   */
  it("⭐ undefined 不输给 false（未知 ≠ 旧）", () => {
    const unknown = entry("x/y", { source: "custom", version: "1.0.0" });
    const knownOld = entry("x/y", { source: "official", isLatest: false, version: "0.1.0" });

    const out = mergeEntries([[unknown], [knownOld]]);

    expect(out).toHaveLength(1);
    expect(out[0]!.source).toBe("custom");
  });

  it("但 true 仍然能顶掉 undefined", () => {
    const unknown = entry("x/y", { source: "custom", version: "1.0.0" });
    const latest = entry("x/y", { source: "official", isLatest: true, version: "2.0.0" });

    const out = mergeEntries([[unknown], [latest]]);

    expect(out[0]!.source).toBe("official");
  });
});

describe("mergeEntries — 冲突要交出去，不能静默覆盖", () => {
  it("冲突里记清 kept / dropped / reason", () => {
    const { entries, conflicts } = mergeEntriesDetailed([
      [entry("a/b", { source: "s1", isLatest: false }), entry("c/d", { source: "s1" })],
      [
        entry("a/b", { source: "s2", isLatest: true }),
        entry("a/b", { source: "s3", isLatest: false }),
      ],
    ]);

    expect(entries.map((e) => `${e.name}@${e.source}`)).toEqual(["a/b@s2", "c/d@s1"]);
    expect(conflicts).toEqual([
      { name: "a/b", kept: "s2", dropped: ["s1", "s3"], reason: "superseded" },
    ]);
  });

  it("没有撞名时 conflicts 为空数组（不是 undefined）", () => {
    const { conflicts } = mergeEntriesDetailed([[entry("a/b")], [entry("c/d", { source: "s2" })]]);
    expect(conflicts).toEqual([]);
  });

  it("合并没有改到输入（纯函数）", () => {
    const g1 = [entry("a/b", { source: "s1" })];
    const g2 = [entry("a/b", { source: "s2" })];
    mergeEntriesDetailed([g1, g2]);

    expect(g1).toHaveLength(1);
    expect(g2).toHaveLength(1);
    expect(g1[0]!.source).toBe("s1");
  });

  it("mergeEntries 是 detailed 的 entries 投影", () => {
    const groups = [[entry("a/b", { source: "s1" })], [entry("a/b", { source: "s2" })]];
    expect(mergeEntries(groups)).toEqual(mergeEntriesDetailed(groups).entries);
  });
});
