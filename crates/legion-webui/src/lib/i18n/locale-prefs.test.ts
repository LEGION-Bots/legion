/**
 * ⭐ **语言偏好 / 解析链**（#859）—— 26 条。
 *
 * ## 这里守的两件事
 *
 * ① **三态是真三态**：`"system"` 能存、能读、能被选中。它不是一个
 *    「没有值」的伪装 —— 那是这套设计最容易塌的地方。
 * ② **回写整份**：改语言不能顺手删掉 `submitMode` 之类别人的字段。
 *    这个坑 `avatar-prefs` 踩过（代价：设置文件从来没被创建过，而所有测试全绿）。
 *
 * ## ⚠️ 兜底值**不拿同一个常量断言**
 *
 * 断言写的是字面量 `"zh"`，不是 import 进来的 `FALLBACK`
 * （它甚至没导出）。判据：拿「结果」比「生成它的常数」，改常数也照过 —— 那是自证。
 */

import { afterEach, describe, expect, it } from "vitest";
import {
  LOCALE_SYSTEM,
  applyLocaleChoice,
  getLocale,
  getLocaleChoice,
  getSystemResolved,
  matchLocale,
  normalizeLocaleChoice,
  resolve,
  systemLocale,
} from "./index.svelte";
import {
  createLocalePrefsStore,
  ipcLocalePrefsStorage,
  memoryLocalePrefsStorage,
  mergePreferences,
  parseLocalePrefs,
  type PrefsIpc,
} from "./locale-prefs.svelte";
import type { PreferencesFile } from "$lib/ipc/contract";

/**
 * 每个用例后恢复成「跟随系统 + 中文系统」。
 *
 * ⚠️ `applyLocaleChoice` 改的是**模块级** `$state`，用例之间会串。
 * 显式传 `systemTag` 而不是依赖 `navigator` —— 测试环境里有没有它不该影响结论。
 */
afterEach(() => {
  applyLocaleChoice(LOCALE_SYSTEM, "zh-CN");
});

describe("resolve —— 三态 → 实际语言", () => {
  it("跟随系统 + 系统是英文 ⇒ 英文", () => {
    expect(resolve(LOCALE_SYSTEM, "en")).toBe("en");
  });

  it("跟随系统 + 系统是我们不支持的语言 ⇒ 兜底中文", () => {
    // ⚠️ 字面量断言，不吃常量（见文件头）
    expect(resolve(LOCALE_SYSTEM, null)).toBe("zh");
  });

  it("显式选了中文 ⇒ 压过英文系统", () => {
    // 「用户的选择 > 系统语言」——这句判据的直接断言
    expect(resolve("zh", "en")).toBe("zh");
  });

  it("显式选了英文 ⇒ 压过中文系统", () => {
    expect(resolve("en", "zh")).toBe("en");
  });
});

describe("matchLocale —— BCP-47 → 支持的语言", () => {
  it("带地区的标签按基语言匹配", () => {
    expect(matchLocale("zh-Hans-CN")).toBe("zh");
    expect(matchLocale("en-US")).toBe("en");
  });

  it("大小写不敏感（用户/系统给的标签不受控）", () => {
    expect(matchLocale("EN-us")).toBe("en");
  });

  it("不支持的语言 ⇒ null，不是兜底值", () => {
    // ⚠️ 返回 null 而不是 "zh"：兜底是**调用方**的决定，不是匹配的结论
    expect(matchLocale("fr")).toBeNull();
    expect(matchLocale("ja")).toBeNull();
  });

  it("空值 ⇒ null", () => {
    expect(matchLocale(null)).toBeNull();
    expect(matchLocale(undefined)).toBeNull();
    expect(matchLocale("")).toBeNull();
  });
});

describe("normalizeLocaleChoice —— 外部来的值", () => {
  it("没设过 ⇒ 跟随系统", () => {
    expect(normalizeLocaleChoice(undefined)).toBe("system");
    expect(normalizeLocaleChoice(null)).toBe("system");
  });

  it("非字符串（手改 json 写成数字/对象）⇒ 跟随系统，不崩", () => {
    expect(normalizeLocaleChoice(42)).toBe("system");
    expect(normalizeLocaleChoice({})).toBe("system");
    expect(normalizeLocaleChoice(["zh"])).toBe("system");
  });

  it("「跟随系统」原样保留 —— 它是能存住的一档", () => {
    expect(normalizeLocaleChoice("system")).toBe("system");
  });

  it("带地区 / 带空白的标签收敛到基语言", () => {
    expect(normalizeLocaleChoice("zh-Hans-CN")).toBe("zh");
    expect(normalizeLocaleChoice("  en  ")).toBe("en");
  });

  it("我们没做 UI 的语言 ⇒ 跟随系统（前端 TABLES 里没有它）", () => {
    expect(normalizeLocaleChoice("ja")).toBe("system");
  });
});

describe("parseLocalePrefs —— 从 preferences.json 解", () => {
  it("读到 language", () => {
    expect(parseLocalePrefs({ language: "en" })).toBe("en");
  });

  it("文件存在但没这个键 ⇒ 跟随系统", () => {
    expect(parseLocalePrefs({ submitMode: "send" })).toBe("system");
  });

  it("文件不存在 ⇒ 跟随系统", () => {
    expect(parseLocalePrefs(null)).toBe("system");
    expect(parseLocalePrefs(undefined)).toBe("system");
  });
});

describe("mergePreferences —— 回写不能删别人的字段", () => {
  it("patch 只带 language 时，原有字段一个不少", () => {
    const merged = mergePreferences(
      { submitMode: "newline", figureMode: "collapsed", futurePref: "whatever" },
      { language: "en" },
    );
    expect(merged).toEqual({
      submitMode: "newline",
      figureMode: "collapsed",
      futurePref: "whatever",
      language: "en",
    });
  });

  it("文件是空的 / 读不到时也能写出去", () => {
    expect(mergePreferences(null, { language: "zh" })).toEqual({ language: "zh" });
    expect(mergePreferences(undefined, { language: "system" })).toEqual({
      language: "system",
    });
  });
});

describe("ipcLocalePrefsStorage —— 写盘前必须整份读一遍", () => {
  /** 一个写进内存的假盘，并把**每次写入的 payload** 记下来 */
  function fakeDisk(initial: Record<string, unknown> | null) {
    let disk = initial;
    const writes: Record<string, unknown>[] = [];
    const api: PrefsIpc = {
      read: async () => disk as never,
      write: async (prefs) => {
        writes.push(prefs as Record<string, unknown>);
        disk = prefs as Record<string, unknown>;
        return true;
      },
    };
    return { api, writes, disk: () => disk };
  }

  it("save({language}) 落盘的是**整份**，不是那个 diff", async () => {
    const { api, writes } = fakeDisk({ submitMode: "newline", avatarAnim: false });
    const storage = ipcLocalePrefsStorage(api);

    await storage.save({ language: "en" });

    expect(writes).toHaveLength(1);
    expect(writes[0]).toEqual({
      submitMode: "newline",
      avatarAnim: false,
      language: "en",
    });
    // ⚠️ 这条是防「只写 {language}」—— 那会把用户的别的设置静默删掉
    expect(writes[0]).toHaveProperty("submitMode");
  });
});

describe("store —— 切换 / 载入", () => {
  it("set 立刻生效（不等落盘）", () => {
    const store = createLocalePrefsStore(memoryLocalePrefsStorage(null));
    store.set("en");
    expect(getLocaleChoice()).toBe("en");
    expect(getLocale()).toBe("en");
  });

  it("set 会把三态原样存起来（存的是选择，不是解析结果）", async () => {
    const storage = memoryLocalePrefsStorage({ submitMode: "send" });
    const store = createLocalePrefsStore(storage);
    store.set(LOCALE_SYSTEM);
    // 等一次微任务：save 是 fire-and-forget
    await Promise.resolve();
    const saved = await storage.load();
    expect(saved?.language).toBe("system");
    // ⚠️ 三态之下的系统语言有可能是英文，但**盘上必须还是 "system"** ——
    //    落盘解析结果会变成一份会腐化的缓存
    expect(saved?.submitMode).toBe("send");
  });

  it("load 把文件里的选择应用上去", async () => {
    const store = createLocalePrefsStore(
      memoryLocalePrefsStorage({ language: "en" }),
    );
    await store.load();
    expect(getLocaleChoice()).toBe("en");
    expect(getLocale()).toBe("en");
  });

  it("load 读到垃圾值 ⇒ 跟随系统，不抛错", async () => {
    /**
     * ⚠️ **故意绕过类型**：`preferences.json` 是用户能手改的文件，
     * 盘上出现 `"klingon"` 在类型系统里当然不合法 —— 但运行时会真的遇到。
     * 用 `as unknown as` 而不是把类型放宽成 `string`：类型该挡 UI，不该挡现实。
     */
    const garbage = { language: "klingon" } as unknown as PreferencesFile;
    const store = createLocalePrefsStore(memoryLocalePrefsStorage(garbage));
    await expect(store.load()).resolves.toBe("system");
    expect(getLocaleChoice()).toBe("system");
  });

  it("load 读文件报错 ⇒ 跟随系统，不阻塞启动", async () => {
    const store = createLocalePrefsStore({
      load: async () => {
        throw new Error("盘坏了");
      },
      save: async () => {},
    });
    await expect(store.load()).resolves.toBe("system");
  });
});

describe("applyLocaleChoice —— 不传 tag 时读宿主语言（生产环境的唯一入口）", () => {
  /**
   * ⭐ 2026-11-22 CI 抓到的那条（8 条前端测试红），修在这里。
   *
   * 中间有一版把「读 `navigator.language`」放在**模块 import 期**。
   * 于是 `t()` 的默认值跟着跑测机器的系统语言走：本机 `zh-CN` 全绿，
   * CI 容器 `en-US` 全红。现在改成：**模块默认固定兜底 `zh`**，
   * 宿主语言只在 `bootstrap()` 调 `load()` 时读一次 —— 那就是这条测试。
   */
  it("不带 tag ⇒ 真的去读 navigator.language（不是停在 null）", () => {
    // ⚠️ 必须桩 `navigator.language`：Node 的默认值取决于**跑测机器**，
    //    不桩的话这条断言本身会随机器变（那就又造了一条 CI-only 的红）。
    // ⚠️ 桩成 `en-US` 而不是 `zh-CN`：宿主语言**必须和默认兜底不同**，
    //    否则「读到了」和「没读、停在兜底」结果一样 —— 测不出区别。
    const desc = Object.getOwnPropertyDescriptor(globalThis.navigator, "language");
    Object.defineProperty(globalThis.navigator, "language", {
      value: "en-US",
      configurable: true,
    });
    try {
      applyLocaleChoice(LOCALE_SYSTEM, null);
      expect(getSystemResolved()).toBe("zh"); // 清掉系统语言 ⇒ 兜底

      applyLocaleChoice(LOCALE_SYSTEM); // 不带 tag ⇒ load() 的调法
      expect(getSystemResolved()).toBe("en"); // ← 停在 "zh" 就是没读宿主
    } finally {
      if (desc) Object.defineProperty(globalThis.navigator, "language", desc);
      else Reflect.deleteProperty(globalThis.navigator, "language");
    }
  });
});

describe("systemLocale —— 显式传入优先于环境", () => {
  it("传了标签就用它", () => {
    expect(systemLocale("en-GB")).toBe("en");
  });

  it("传 null 就是 null（不偷看 navigator）", () => {
    // ⚠️ undefined 才是「读 navigator」；null 是「明确没有」
    expect(systemLocale(null)).toBeNull();
  });
});
