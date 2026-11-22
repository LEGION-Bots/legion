/**
 * 联网开关 store 的单测（#855）。
 *
 * ## 测什么 / 不测什么
 *
 * | 测 | 不测 |
 * |---|---|
 * | 默认关、load 读回、set/toggle 的内存态 | 真 IPC 读写（vitest 里没有 Tauri） |
 * | **per-agent 分桶**（A 开不影响 B、切 agent 重读） | `preferences.json` 的往返（Rust 侧有测试） |
 * | **写失败时内存值仍然生效**（用户点了就该看到变化） | 真 dgc 请求（那是 `websearch_tool` 的事） |
 * | **读失败时按【关】处理**（保守方向） | |
 *
 * ⚠️ 「写失败仍然生效」这一条不是宽容，是**判据**：
 * 用户点一下按钮必须立刻看到变化 —— 磁盘问题不该让按钮看起来没反应。
 * 但失败**必须留日志**（见 store 里那段注释），这里只验不抛。
 */

import { describe, expect, it, vi } from "vitest";
import { createStore, memoryStorage, type WebSearchStorage } from "./websearch.svelte";

describe("websearch store", () => {
  it("默认是关（开局不花钱）", () => {
    const store = createStore(memoryStorage());
    expect(store.value).toBe(false);
    expect(store.ready).toBe(false);
    expect(store.agent).toBe(null);
  });

  it("load 从存储读回 true", async () => {
    const store = createStore(memoryStorage({ t2: true }));
    await store.load("t2");
    expect(store.value).toBe(true);
    expect(store.ready).toBe(true);
    expect(store.agent).toBe("t2");
  });

  it("没设过 ⇒ 关，且 ready 也为 true（区分「还没读」和「读了是关」）", async () => {
    const store = createStore(memoryStorage());
    await store.load("t2");
    expect(store.value).toBe(false);
    expect(store.ready).toBe(true);
  });

  // ⭐⭐ 这个 store 从「全局 bool」改成「per-agent」的**存在理由**
  describe("per-agent 分桶", () => {
    it("A 开着不影响 B（切过去要重读）", async () => {
      const store = createStore(memoryStorage({ a: true, b: false }));

      await store.load("a");
      expect(store.value, "a 开着").toBe(true);

      await store.load("b");
      expect(store.value, "⚠️ b **不该**因为 a 开着就跟着显示开").toBe(false);
    });

    it("切 agent 之后写的是**新 agent** 那一格", async () => {
      const storage = memoryStorage({ a: true, b: false });
      const store = createStore(storage);

      await store.load("a");
      store.set(false); // 关掉 a
      await Promise.resolve();

      await store.load("b");
      store.set(true); // 打开 b
      await Promise.resolve();

      expect(await storage.load("a")).toBe(false);
      expect(await storage.load("b")).toBe(true);
    });

    it("没有 agent ⇒ 关（不是「保持上一个 agent 的值」）", async () => {
      const store = createStore(memoryStorage({ a: true }));
      await store.load("a");
      expect(store.value).toBe(true);

      await store.load(null);
      expect(store.value, "张冠李戴比「显示关」糟得多").toBe(false);
      expect(store.agent).toBe(null);
    });

    it("同一个 agent 重复 load 不重读（否则会把刚写入的值盖回文件里的旧值）", async () => {
      let loads = 0;
      const storage: WebSearchStorage = {
        load: async () => {
          loads++;
          return false;
        },
        save: async () => {},
      };
      const store = createStore(storage);

      await store.load("a");
      await store.load("a");
      await store.load("a");
      expect(loads, "三次同 id 只该真读一次").toBe(1);
    });
  });

  it("set 立刻改内存，并落盘到当前 agent 那一格", async () => {
    const storage = memoryStorage();
    const store = createStore(storage);
    await store.load("t2");

    store.set(true);
    expect(store.value).toBe(true);

    // 落盘是 fire-and-forget ⇒ 等一个 microtask
    await Promise.resolve();
    expect(await storage.load("t2")).toBe(true);
  });

  it("toggle 翻转", async () => {
    const store = createStore(memoryStorage());
    await store.load("t2");
    store.toggle();
    expect(store.value).toBe(true);
    store.toggle();
    expect(store.value).toBe(false);
  });

  it("没有 agent 时 set：内存生效但留一条日志（不静默吞）", async () => {
    const save = vi.fn(async () => {});
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    const store = createStore({ load: async () => false, save });

    store.set(true);
    expect(store.value).toBe(true);
    expect(save, "没有 agent 就不该拿别人的 id 去写").not.toHaveBeenCalled();
    expect(spy, "「点了没存上」必须留痕迹").toHaveBeenCalled();

    spy.mockRestore();
  });

  it("写失败：内存值仍然生效，但不吞掉错误（有 console.error）", async () => {
    const boom: WebSearchStorage = {
      load: async () => false,
      save: async () => {
        throw new Error("写盘失败");
      },
    };
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    const store = createStore(boom);
    await store.load("t2");

    store.set(true);
    expect(store.value).toBe(true);

    // 让 fire-and-forget 的 catch 跑完
    await Promise.resolve();
    await Promise.resolve();

    expect(spy).toHaveBeenCalled();
    spy.mockRestore();
  });

  it("读失败：按【关】处理，且不阻塞 ready", async () => {
    const boom: WebSearchStorage = {
      load: async () => {
        throw new Error("读不了");
      },
      save: async () => {},
    };
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    const store = createStore(boom);

    await store.load("t2");

    expect(store.value).toBe(false);
    expect(store.ready).toBe(true);
    spy.mockRestore();
  });
});
