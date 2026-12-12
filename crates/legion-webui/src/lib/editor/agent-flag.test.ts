/**
 * 付费能力开关工厂的单测（#867 从 `websearch.test.ts` 抽出来并扩充）。
 *
 * ## 测什么 / 不测什么
 *
 * | 测 | 不测 |
 * |---|---|
 * | 默认开（2026-12-12 翻转）、load 读回、set/toggle 的内存态 | 真 IPC 读写（vitest 里没有 Tauri） |
 * | **per-agent 分桶**（A 开不影响 B、切 agent 重读） | `preferences.json` 的磁盘往返（Rust 侧有测试） |
 * | **写失败时内存值仍然生效**（用户点了就该看到变化） | 真 dgc 请求（那是 `datapro_tool` 的事） |
 * | **读失败时按【关】处理**（保守方向） | |
 * | ⭐⭐ **写一个能力不抹另一个**（`prefFileStorage` 那层） | |
 * | ⭐ **两个能力的单例互不串**（`getAgentFlagStore` 按 key 分） | |
 *
 * ⚠️ 「写失败仍然生效」这一条不是宽容，是**判据**：
 * 用户点一下按钮必须立刻看到变化 —— 磁盘问题不该让按钮看起来没反应。
 * 但失败**必须留日志**（见 store 里那段注释），这里只验不抛。
 */

import { describe, expect, it, vi } from "vitest";
import {
  createAgentFlagStore,
  getAgentFlagStore,
  memoryPrefFile,
  memoryStorage,
  prefFileStorage,
  resetAgentFlagSingletons,
  type AgentFlagStorage,
} from "./agent-flag.svelte";

describe("agent-flag store", () => {
  it("默认是开（2026-12-12 翻转，首帧即显示开）", () => {
    const store = createAgentFlagStore(memoryStorage());
    expect(store.value).toBe(true);
    expect(store.ready).toBe(false);
    expect(store.agent).toBe(null);
  });

  it("load 从存储读回 true", async () => {
    const store = createAgentFlagStore(memoryStorage({ t2: true }));
    await store.load("t2");
    expect(store.value).toBe(true);
    expect(store.ready).toBe(true);
    expect(store.agent).toBe("t2");
  });

  it("没设过 ⇒ 开，且 ready 也为 true（从没表态 ⇒ 默认开）", async () => {
    const store = createAgentFlagStore(memoryStorage());
    await store.load("t2");
    expect(store.value).toBe(true);
    expect(store.ready).toBe(true);
  });

  // ⭐⭐ 这个 store 从「全局 bool」改成「per-agent」的**存在理由**
  describe("per-agent 分桶", () => {
    it("A 开着不影响 B（切过去要重读）", async () => {
      const store = createAgentFlagStore(memoryStorage({ a: true, b: false }));

      await store.load("a");
      expect(store.value, "a 开着").toBe(true);

      await store.load("b");
      expect(store.value, "⚠️ b **不该**因为 a 开着就跟着显示开").toBe(false);
    });

    it("切 agent 之后写的是**新 agent** 那一格", async () => {
      const storage = memoryStorage({ a: true, b: false });
      const store = createAgentFlagStore(storage);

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
      const store = createAgentFlagStore(memoryStorage({ a: true }));
      await store.load("a");
      expect(store.value).toBe(true);

      await store.load(null);
      expect(store.value, "张冠李戴比「显示关」糟得多").toBe(false);
      expect(store.agent).toBe(null);
    });

    it("同一个 agent 重复 load 不重读（否则会把刚写入的值盖回文件里的旧值）", async () => {
      let loads = 0;
      const storage: AgentFlagStorage = {
        load: async () => {
          loads++;
          return false;
        },
        save: async () => {},
      };
      const store = createAgentFlagStore(storage);

      await store.load("a");
      await store.load("a");
      await store.load("a");
      expect(loads, "三次同 id 只该真读一次").toBe(1);
    });

    /**
     * ⭐⭐ **切 agent 的并发竞态**（这条是验出来的真 bug，不是防御性编程）
     *
     * 组件用 `$effect` 调 `load(agentId)` —— 切 agent 时两次 `load`
     * **并发**在飞，谁后回来谁写 `value`。所以「A 慢 B 快」时，A 的**迟到**结果
     * 会盖掉 B 的 —— 界面显示 A 的开关状态，而那个按钮现在属于 B。
     *
     * 为什么必须钉：这跟「显示关」不是一类。显示关最多让人多点一次；
     * **显示错**会让人以为开着就发出去（那一轮没工具），或者以为关着没去关
     * （其实开着，agent 一搜就花钱）。
     */
    it("切 agent 时迟到的结果不许覆盖新的（并发 load）", async () => {
      // 手动控制两个 load 的 resolve 时机：a 开、b 关，先放 b、后放 a
      const gates: Record<string, () => void> = {};
      const storage: AgentFlagStorage = {
        load: (id) =>
          new Promise<boolean>((resolve) => {
            gates[id] = () => resolve(id === "a");
          }),
        save: async () => {},
      };
      const store = createAgentFlagStore(storage);

      const pa = store.load("a"); // 领号 1
      const pb = store.load("b"); // 领号 2

      gates["b"]!(); // B 先回
      await pb;
      expect(store.value, "b 关").toBe(false);
      expect(store.agent).toBe("b");

      gates["a"]!(); // A **迟到** —— 它已经不是最新的那个请求了
      await pa;
      expect(store.value, "⚠️ a 的迟到结果不许把 b 的值盖成 true").toBe(false);
      expect(store.ready, "过期的那次不许清掉加载态").toBe(true);
      expect(store.agent).toBe("b");
    });

    /**
     * ⭐ **本地决定也是「最新的一次」—— 它必须让在飞的 `load` 作废。**
     *
     * 按钮只在 `!agentId` 时禁用，**加载中不禁用**，
     * 所以这个时序用户真能撞上：切 agent → load 在飞 → 立刻点开关 → load 才回来。
     *
     * 没有这条，结果是「界面关 / 文件开」：用户以为没开就没去关，
     * 而下一轮 Rust 读到的是开 —— 一搜就花钱。
     */
    it("set 之后，在飞的 load 不许把用户点的值盖回去", async () => {
      let release!: (v: boolean) => void;
      const storage: AgentFlagStorage = {
        load: () => new Promise<boolean>((resolve) => (release = resolve)),
        save: async () => {},
      };
      const store = createAgentFlagStore(storage);

      const pending = store.load("b"); // 在飞
      store.set(true); // 用户立刻点开关
      expect(store.value).toBe(true);

      release(false); // 迟到的旧值（落在 save 之前读到的那份）
      await pending;

      expect(store.value, "⚠️ 用户点的那一下被旧值盖了 —— 界面会显示错").toBe(true);
      expect(store.ready).toBe(true);
      expect(store.agent).toBe("b");
    });
  });

  it("set 立刻改内存，并落盘到当前 agent 那一格", async () => {
    const storage = memoryStorage();
    const store = createAgentFlagStore(storage);
    await store.load("t2");

    store.set(true);
    expect(store.value).toBe(true);

    // 落盘是 fire-and-forget ⇒ 等一个 microtask
    await Promise.resolve();
    expect(await storage.load("t2")).toBe(true);
  });

  it("toggle 翻转（默认开 ⇒ 第一次点变关）", async () => {
    const store = createAgentFlagStore(memoryStorage());
    await store.load("t2");
    // 前提：load 空表后默认开（上面的「没设过 ⇒ 开」已单独验过）
    expect(store.value).toBe(true);
    store.toggle();
    expect(store.value).toBe(false);
    store.toggle();
    expect(store.value).toBe(true);
  });

  it("没有 agent 时 set：内存生效但留一条日志（不静默吞）", async () => {
    const save = vi.fn(async () => {});
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    const store = createAgentFlagStore({ load: async () => false, save });

    store.set(true);
    expect(store.value).toBe(true);
    expect(save, "没有 agent 就不该拿别人的 id 去写").not.toHaveBeenCalled();
    expect(spy, "「点了没存上」必须留痕迹").toHaveBeenCalled();

    spy.mockRestore();
  });

  it("写失败：内存值仍然生效，但不吞掉错误（有 console.error）", async () => {
    const boom: AgentFlagStorage = {
      load: async () => false,
      save: async () => {
        throw new Error("写盘失败");
      },
    };
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    const store = createAgentFlagStore(boom);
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
    const boom: AgentFlagStorage = {
      load: async () => {
        throw new Error("读不了");
      },
      save: async () => {},
    };
    const spy = vi.spyOn(console, "error").mockImplementation(() => {});
    const store = createAgentFlagStore(boom);

    await store.load("t2");

    expect(store.value).toBe(false);
    expect(store.ready).toBe(true);
    spy.mockRestore();
  });
});

/**
 * ⭐⭐⭐ **整份覆盖那一层**（#867 §4.3）—— 本单最可能踩的坑。
 *
 * 这一组必须用 `memoryPrefFile` + `prefFileStorage`，**不能用 `memoryStorage`**：
 * 后者每个 store 一张独立的表，压根不会互相覆盖，测出来的绿是假的。
 */
describe("prefFileStorage：写一个键不抹别的（#867 §4.3）", () => {
  it("写 dataPro 之后，webSearch 的每一格都原样", async () => {
    const { io, read } = memoryPrefFile({
      webSearch: { t2: true, cet: false, er: true },
      submitMode: "send",
    });

    const dp = prefFileStorage(io, "dataPro");
    await dp.save("t2", true);

    const after = read();
    expect(
      after.webSearch,
      "⚠️ 联网开关被抹掉 = 用户以为一直开着、实际下一轮没工具",
    ).toEqual({ t2: true, cet: false, er: true });
    expect(after.dataPro, "新键要真的写进去").toEqual({ t2: true });
    expect(after.submitMode, "别的偏好也不能丢").toBe("send");
  });

  it("写 webSearch 之后，dataPro 的每一格都原样（反方向）", async () => {
    const { io, read } = memoryPrefFile({
      dataPro: { t2: true, cet: true },
    });

    await prefFileStorage(io, "webSearch").save("er", true);

    expect(read().dataPro, "⚠️ 反方向同样会咬人").toEqual({
      t2: true,
      cet: true,
    });
  });

  it("写一个 agent 的格子，不动同一个键下别的 agent", async () => {
    const { io, read } = memoryPrefFile({ dataPro: { t2: true, cet: true } });

    await prefFileStorage(io, "dataPro").save("t2", false);

    expect(read().dataPro).toEqual({ t2: false, cet: true });
  });

  it("本版本不认识的键（unknown）在写回时原样保留", async () => {
    const { io, read } = memoryPrefFile({ futurePref: "whatever" });

    await prefFileStorage(io, "dataPro").save("t2", true);

    expect(read().futurePref, "丢了就是用户设置被静默删除").toBe("whatever");
  });

  it("两个 store 共用一个 io，各自只读自己那个键", async () => {
    const { io } = memoryPrefFile({
      webSearch: { t2: true },
      dataPro: { t2: false },
    });

    const ws = createAgentFlagStore(prefFileStorage(io, "webSearch"));
    const dp = createAgentFlagStore(prefFileStorage(io, "dataPro"));

    await ws.load("t2");
    await dp.load("t2");

    expect(ws.value, "webSearch 开").toBe(true);
    expect(dp.value, "dataPro 关 —— 两个键不能串").toBe(false);
  });

  it("读不到整份文件时仍然把这次改动存下去（不因此拒绝写）", async () => {
    let file: Record<string, unknown> = { dataPro: { cet: true } };
    const io = {
      read: async () => {
        throw new Error("读不到");
      },
      write: async (prefs: Record<string, unknown>) => {
        file = prefs;
        return true;
      },
    };

    await prefFileStorage(io as never, "dataPro").save("t2", true);

    expect(file.dataPro, "读失败也要能写 —— 至少这一次改动不丢").toEqual({
      t2: true,
    });
  });

  it("写盘返回 false ⇒ reject（不能静默）", async () => {
    const { io } = memoryPrefFile();
    const failing = {
      read: io.read,
      write: async () => false,
    };

    await expect(prefFileStorage(failing, "dataPro").save("t2", true)).rejects.toThrow(
      /写盘失败/,
    );
  });

  it("脏值算关（字符串 \"false\" 不当开）；缺格才算开", async () => {
    const { io } = memoryPrefFile({
      dataPro: { t2: "false" as unknown as boolean },
    });

    // 脏值不是 undefined 也不是严格 true ⇒ 关（对齐 Rust 反序列化失败按关）
    expect(await prefFileStorage(io, "dataPro").load("t2")).toBe(false);
    // 同一个文件里，从没表态的 cet ⇒ 默认开
    expect(await prefFileStorage(io, "dataPro").load("cet")).toBe(true);
  });
});

describe("单例按能力分（不能串）", () => {
  it("webSearch 和 dataPro 拿到的是两个不同实例", () => {
    resetAgentFlagSingletons();
    const a = getAgentFlagStore("webSearch");
    const b = getAgentFlagStore("dataPro");
    expect(a).not.toBe(b);

    resetAgentFlagSingletons();
  });

  it("同一个键拿到同一个实例", () => {
    resetAgentFlagSingletons();
    expect(getAgentFlagStore("dataPro")).toBe(getAgentFlagStore("dataPro"));
    resetAgentFlagSingletons();
  });
});
