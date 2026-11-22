/**
 * 联网开关 store 的单测（#855）。
 *
 * ## 测什么 / 不测什么
 *
 * | 测 | 不测 |
 * |---|---|
 * | 默认关、load 读回、set/toggle 的内存态 | 真 IPC 读写（vitest 里没有 Tauri） |
 * | **写失败时内存值仍然生效**（用户点了就该看到变化） | `preferences.json` 的往返（Rust 侧有测试） |
 * | **读失败时按【关】处理**（保守方向） | 真 dgc 请求（那是 `websearch_tool` 的事） |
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
  });

  it("load 从存储读回 true", async () => {
    const store = createStore(memoryStorage(true));
    await store.load();
    expect(store.value).toBe(true);
    expect(store.ready).toBe(true);
  });

  it("没设过 ⇒ 关，且 ready 也为 true（区分「还没读」和「读了是关」）", async () => {
    const store = createStore(memoryStorage(false));
    await store.load();
    expect(store.value).toBe(false);
    expect(store.ready).toBe(true);
  });

  it("set 立刻改内存，并落盘", async () => {
    const storage = memoryStorage();
    const store = createStore(storage);
    store.set(true);
    expect(store.value).toBe(true);
    // 落盘是 fire-and-forget ⇒ 等一个 microtask
    await Promise.resolve();
    expect(await storage.load()).toBe(true);
  });

  it("toggle 翻转", async () => {
    const store = createStore(memoryStorage());
    store.toggle();
    expect(store.value).toBe(true);
    store.toggle();
    expect(store.value).toBe(false);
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

    await store.load();

    expect(store.value).toBe(false);
    expect(store.ready).toBe(true);
    spy.mockRestore();
  });
});
