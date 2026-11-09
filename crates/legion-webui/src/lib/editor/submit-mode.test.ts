import { describe, it, expect } from "vitest";
import { createSubmitModeStore, memoryStorage, type LegacyReader } from "./submit-mode.svelte";
import { SUBMIT_MODE_KEY, DEFAULT_SUBMIT_MODE, type SubmitMode } from "./enter";

/**
 * 内存版老键 reader —— 不碰真 localStorage。
 *
 * ⚠️ 记下「write 成功之前有没有被 clear」—— 这是迁移顺序的关键断言。
 */
function memLegacy(initial: string | null = null) {
  let data = initial;
  const log: ("read" | "clear")[] = [];
  const r: LegacyReader & { peek: () => string | null; log: () => string[]; setRaw: (v: string | null) => void } = {
    read() {
      log.push("read");
      return data;
    },
    clear() {
      log.push("clear");
      data = null;
    },
    peek: () => data,
    log: () => log,
    setRaw: (v) => {
      data = v;
    },
  };
  return r;
}

/** 造一个「读会失败」的存储 */
function failingStorage() {
  return {
    load: async () => null as string | null,
    save: async () => {
      throw new Error("disk full");
    },
  };
}

/** 造一个「读会抛」的存储 */
function throwingStorage() {
  return {
    load: async (): Promise<string | null> => {
      throw new Error("boom");
    },
    save: async () => {},
  };
}

describe("createSubmitModeStore —— 基本行为（#305 原有的，不能退化）", () => {
  it("存储为空 ⇒ 默认档（send）", async () => {
    const s = createSubmitModeStore(memoryStorage(), memLegacy());
    await s.load();
    expect(s.value).toBe(DEFAULT_SUBMIT_MODE);
    expect(s.value).toBe("send");
  });

  it("存储里是合法档 ⇒ 读出来", async () => {
    const s = createSubmitModeStore(memoryStorage("double-enter"), memLegacy());
    await s.load();
    expect(s.value).toBe("double-enter");
  });

  it("存储里是垃圾值 ⇒ 归默认，不抛错", async () => {
    for (const junk of ["", "asdf", "{}SEND", " send", "null", "undefined"]) {
      const s = createSubmitModeStore(memoryStorage(junk), memLegacy());
      await s.load();
      expect(s.value).toBe(DEFAULT_SUBMIT_MODE);
    }
  });

  it("set 立刻改变内存值（不等落盘）", () => {
    const s = createSubmitModeStore(memoryStorage(), memLegacy());
    s.set("cmd-enter");
    // 同步断言 —— 用户点一下就该看到变化
    expect(s.value).toBe("cmd-enter");
  });

  it("四个档位都能存能读", async () => {
    for (const m of ["send", "cmd-enter", "double-enter", "newline"] as SubmitMode[]) {
      const st = memoryStorage();
      createSubmitModeStore(st, memLegacy()).set(m);
      const s2 = createSubmitModeStore(st, memLegacy());
      await s2.load();
      expect(s2.value).toBe(m);
    }
  });

  it("读存储抛异常 ⇒ 不崩，用默认", async () => {
    const s = createSubmitModeStore(throwingStorage(), memLegacy());
    await expect(s.load()).resolves.toBeUndefined();
    expect(s.value).toBe("send");
  });

  it("load 之后 ready 为 true", async () => {
    const s = createSubmitModeStore(memoryStorage(), memLegacy());
    expect(s.ready).toBe(false);
    await s.load();
    expect(s.ready).toBe(true);
  });
});

describe("⚠️ 迁移：localStorage 老键 → preferences 文件", () => {
  it("文件没值 + 老键有值 ⇒ 读出来并写进文件", async () => {
    const st = memoryStorage();
    const old = memLegacy("double-enter");
    const s = createSubmitModeStore(st, old);

    await s.load();

    expect(s.value).toBe("double-enter");
    // 已写进新存储
    expect(await st.load()).toBe("double-enter");
    // 老键被清掉
    expect(old.peek()).toBeNull();
  });

  it("文件有值 ⇒ **以文件为准**（新位置是权威）", async () => {
    const st = memoryStorage("newline");
    const old = memLegacy("double-enter"); // 老键还在（可能是迁移没跑完）
    const s = createSubmitModeStore(st, old);

    await s.load();

    expect(s.value).toBe("newline"); // 文件赢
    expect(old.peek()).toBeNull(); // 顺手清掉老的
  });

  it("两边都没值 ⇒ 用默认，不动任何东西", async () => {
    const st = memoryStorage();
    const old = memLegacy();
    const s = createSubmitModeStore(st, old);

    await s.load();

    expect(s.value).toBe("send");
    expect(await st.load()).toBeNull();
  });

  it("老键是垃圾值 ⇒ 归默认并迁移（不留垃圾）", async () => {
    const st = memoryStorage();
    const old = memLegacy("garbage");
    const s = createSubmitModeStore(st, old);

    await s.load();

    expect(s.value).toBe("send");
    expect(await st.load()).toBe("send");
    expect(old.peek()).toBeNull();
  });

  it("文件有值时不写文件（不做无谓的写）", async () => {
    let writes = 0;
    const st = {
      load: async () => "newline" as string | null,
      save: async () => {
        writes++;
      },
    };
    const s = createSubmitModeStore(st, memLegacy("send"));
    await s.load();
    expect(writes).toBe(0);
  });
});

describe("⚠️⚠️ 迁移顺序：写成功之前绝不能清老键", () => {
  it("写文件失败 ⇒ **保留**老键，让下次启动能再迁一次", async () => {
    const old = memLegacy("double-enter");
    const s = createSubmitModeStore(failingStorage(), old);

    await s.load();

    // 内存里生效了（用户能用）
    expect(s.value).toBe("double-enter");
    // ⚠️ 但老键**必须还在** —— 否则这次写失败 + 老键已清 = 用户设置真丢了
    expect(old.peek()).toBe("double-enter");
    // 也不该记 clear
    expect(old.log()).not.toContain("clear");
  });

  it("写文件成功 ⇒ 才清老键", async () => {
    const old = memLegacy("newline");
    const s = createSubmitModeStore(memoryStorage(), old);

    await s.load();

    expect(old.peek()).toBeNull();
    expect(old.log()).toEqual(["read", "clear"]); // 先读后清，顺序对
  });
});

describe("存储实现细节", () => {
  it("set 之后落盘是异步的，但最终写进去", async () => {
    const st = memoryStorage();
    const s = createSubmitModeStore(st, memLegacy());
    s.set("cmd-enter");
    // 等微任务队列跑完
    await new Promise((r) => setTimeout(r, 0));
    expect(await st.load()).toBe("cmd-enter");
  });

  it("落盘失败不让 set 抛（用户操作看起来必须成功）", async () => {
    const s = createSubmitModeStore(failingStorage(), memLegacy());
    expect(() => s.set("newline")).not.toThrow();
    expect(s.value).toBe("newline");
  });

  it("老键名没变（迁移必须读同一个 key）", () => {
    expect(SUBMIT_MODE_KEY).toBe("legion.submitMode");
  });
});
