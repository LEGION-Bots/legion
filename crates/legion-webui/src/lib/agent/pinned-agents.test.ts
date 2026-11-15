import { describe, expect, it } from "vitest";
import {
  PINNED_KEY,
  createPinnedAgentsStore,
  memoryPinnedStorage,
  orderAgents,
  parsePinnedAgents,
} from "./pinned-agents.svelte";

/**
 * 伙伴置顶（issue #527）。
 *
 * ⚠️ 这套测试里最重要的反而不是「置顶能不能排上去」——
 * 那个一眼就能在界面上看出来。真正会静默坏的是**回归基线**：
 * 一个都不置顶时行为必须跟现在完全一致。那种错没人会报 bug，
 * 只会有天有人觉得「这个列表怎么怪怪的」。
 */

const A = { id: "adai", name: "阿呆" };
const B = { id: "er", name: "er" };
const C = { id: "rush", name: "RUSH·暗河" };
const ALL = [A, B, C];

describe("orderAgents", () => {
  it("一个都不置顶 ⇒ 原样返回（连数组引用都不换）", () => {
    const out = orderAgents(ALL, []);
    // ⚠️ 引用相等是刻意钉的：多复制一次数组虽然结果一样，
    //    但会让 Svelte 的 $derived 每一次都扇出新的 key 集合。
    expect(out).toBe(ALL);
  });

  it("置顶的在最前，且按用户给的顺序 —— 不是字母序", () => {
    expect(orderAgents(ALL, ["rush", "adai"]).map((a) => a.id)).toEqual(["rush", "adai", "er"]);
    // 反过来就是一串不同的顺序 —— 证明它没有偷偷再按 id 排一遍
    expect(orderAgents(ALL, ["adai", "rush"]).map((a) => a.id)).toEqual(["adai", "rush", "er"]);
  });

  it("其余项保持传进来的顺序（字母序由 Rust 侧负责，这里不重排）", () => {
    // ⚠️ 故意传一个**不是字典序**的数组：如果这里自己又 sort 一遍，
    //    「顺序只有一个来源」这条判据就破了。
    const weird = [C, A, B];
    expect(orderAgents(weird, ["er"]).map((a) => a.id)).toEqual(["er", "rush", "adai"]);
  });

  it("悬空 id（agent 已不在）跳过，但不影响其它项", () => {
    expect(orderAgents(ALL, ["ghost", "rush"]).map((a) => a.id)).toEqual(["rush", "adai", "er"]);
  });

  it("全部置顶 ⇒ 顺序完全由用户定，字母序不参与", () => {
    expect(orderAgents(ALL, ["rush", "er", "adai"]).map((a) => a.id)).toEqual([
      "rush",
      "er",
      "adai",
    ]);
  });

  it("置顶列表里有重复 id 也不会画两遍", () => {
    // parsePinnedAgents 会去重，但 orderAgents 自己也得扛 ——
    // 它是个导出函数，别人可能直接塞脏数据进来
    const out = orderAgents(ALL, ["rush", "rush"]);
    expect(out.map((a) => a.id)).toEqual(["rush", "adai", "er"]);
  });

  it("空列表不炸", () => {
    expect(orderAgents([], ["rush"])).toEqual([]);
  });
});

describe("parsePinnedAgents", () => {
  it("正常数组原样读出（保留顺序）", () => {
    expect(parsePinnedAgents({ [PINNED_KEY]: ["b", "a"] })).toEqual(["b", "a"]);
  });

  it("文件不存在 / 没有这个键 ⇒ 空数组", () => {
    expect(parsePinnedAgents(null)).toEqual([]);
    expect(parsePinnedAgents({})).toEqual([]);
  });

  it("不是数组 ⇒ 空数组（不抛错）", () => {
    expect(parsePinnedAgents({ [PINNED_KEY]: "rush" })).toEqual([]);
    expect(parsePinnedAgents({ [PINNED_KEY]: { 0: "rush" } })).toEqual([]);
    expect(parsePinnedAgents({ [PINNED_KEY]: 42 })).toEqual([]);
  });

  it("脏元素逐个跳过，好的留下", () => {
    expect(parsePinnedAgents({ [PINNED_KEY]: ["rush", 42, null, "", "  ", "adai"] })).toEqual([
      "rush",
      "adai",
    ]);
  });

  it("去重（重复会让 each 的 key 撞车直接抛错）", () => {
    expect(parsePinnedAgents({ [PINNED_KEY]: ["rush", "rush", "adai"] })).toEqual(["rush", "adai"]);
  });

  it("顺手 trim —— 手改文件时多敲个空格不该让置顶悄悄失效", () => {
    expect(parsePinnedAgents({ [PINNED_KEY]: [" rush "] })).toEqual(["rush"]);
  });
});

describe("store", () => {
  it("toggle 新钉**追加到末尾**（煊 2026-11-15 定稿）", async () => {
    const store = createPinnedAgentsStore(memoryPinnedStorage());
    await store.load();

    store.toggle("rush");
    store.toggle("adai");
    // ⚠️ 不是 unshift —— 追加，判据见 pinned-agents.ts 里 toggle 的注释
    expect(store.value).toEqual(["rush", "adai"]);
  });

  it("再 toggle 一次 = 取消，且不打乱别人的顺序", async () => {
    const store = createPinnedAgentsStore(memoryPinnedStorage());
    await store.load();

    store.toggle("rush");
    store.toggle("adai");
    store.toggle("rush");
    expect(store.value).toEqual(["adai"]);
  });

  it("从文件载入已有置顶", async () => {
    const store = createPinnedAgentsStore(memoryPinnedStorage({ [PINNED_KEY]: ["er"] }));
    await store.load();
    expect(store.value).toEqual(["er"]);
    expect(store.isPinned("er")).toBe(true);
    expect(store.isPinned("rush")).toBe(false);
  });

  it("文件坏掉 ⇒ 当作一个都没置顶，仍然 ready（不阻塞启动）", async () => {
    const store = createPinnedAgentsStore({
      load: async () => {
        throw new Error("盘坏了");
      },
      save: async () => {},
    });
    await store.load();
    expect(store.value).toEqual([]);
    expect(store.ready).toBe(true);
  });

  it("落盘写的是 pinnedAgents 这一份补丁（不是整份，其余字段由 storage 合并保住）", async () => {
    const writes: unknown[] = [];
    const store = createPinnedAgentsStore({
      load: async () => ({ submitMode: "send" }),
      save: async (patch) => {
        writes.push(patch);
      },
    });
    await store.load();
    store.toggle("rush");

    expect(writes).toEqual([{ [PINNED_KEY]: ["rush"] }]);
  });
});
