/**
 * **语言偏好**（#859）—— 三态：跟随系统 / 中文 / English。
 *
 * 存储走 `~/.legion/preferences.json` 的 `language`，跟 `submitMode` /
 * `figureMode` 同一个文件。判据同 `figure-prefs`：
 * **用户偏好是一个东西，不该散在三个地方**。
 *
 * ## 为什么从 localStorage 搬到 preferences.json
 *
 * 硬理由不是洁癖：**感知在 Rust 侧，读不到 webview 的 localStorage**，
 * 而语言要注入感知（`sensing` 的 `language` 字段）。
 * 同一个值存两个地方 ⇒ 两套真相，早晚不一致。
 *
 * 实测（搬之前）：`setLocale()` **零消费者**、`legion.locale` 这个键全仓
 * 只有定义处一行引用（`grep -F` 固定串确认）⇒ 线上不存在已存的值，
 * **不需要迁移逻辑**。
 *
 * ## ⚠️ 存三态，不存解析结果
 *
 * 落盘 `"system" | "zh" | "en"`。把解析结果落盘会变成一份**会腐化的缓存**
 * —— 用户换了系统语言，它不会跟着变。
 * 解析在读取时做（`i18n/index.svelte.ts` 的 `resolve`）。
 *
 * ## ⚠️ 这里**不持有**第二份状态
 *
 * 真值在 `i18n/index.svelte.ts` 的模块级 `$state`（`getLocaleChoice()` /
 * `getLocale()` 读它）。这个 store 只负责「读文件 → 应用」和「应用 → 写文件」。
 * 抄一份 `let value = $state(...)` 在这里就会有两个人各说各话 —— 切语言时
 * 界面读的是 i18n 那份，设置页读的是这份，两边不同步。
 */

import type { PreferencesFile } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";
import {
  applyLocaleChoice,
  getLocaleChoice,
  normalizeLocaleChoice,
  LOCALE_SYSTEM,
  type LocaleChoice,
} from "./index.svelte";

export type LocalePrefsStorage = {
  load(): Promise<PreferencesFile | null>;
  save(patch: PreferencesFile): Promise<void>;
};

/**
 * 底层两条 IPC 的窄接口 —— **只为可测**。
 *
 * ⚠️ 不直接依赖 `ipc` 的泛型、不引入 `IpcAdapter`：这里只需要
 * 「读一整份」和「写一整份」两件事。窄接口也让单测能用一个假盘。
 */
export type PrefsIpc = {
  read(): Promise<PreferencesFile | null>;
  write(prefs: PreferencesFile): Promise<boolean>;
};

/** 真实现：走 `ipc` */
function realPrefsIpc(): PrefsIpc {
  return {
    read: () => ipc.call("readPreferences", {}),
    write: (prefs) => ipc.call("writePreferences", { prefs }),
  };
}

/**
 * 真实现：`~/.legion/preferences.json`。
 *
 * ⚠️ **回写要保持整份** —— `submitMode` / `avatarAnim` / `figureMode` 等
 * 别的字段不能因为我们改了语言就被删掉。所以 save 前先读一次，合并后整份写回。
 */
export function ipcLocalePrefsStorage(api: PrefsIpc = realPrefsIpc()): LocalePrefsStorage {
  return {
    load: () => api.read(),
    async save(patch) {
      let current: PreferencesFile = {};
      try {
        current = (await api.read()) ?? {};
      } catch {
        /* 读不到就当空的 —— 至少把这次改动存下去 */
      }
      /**
       * ⚠️ **必须看返回值**：Rust 侧写失败返回 `false`，**不会 reject**
       * ⇒ 光 `.catch()` 接不到。这个坑 `avatar-prefs` 已经踩过一次
       * （代价：`preferences.json` 从来没被创建过，而所有测试全绿）。
       */
      const ok = await api.write(mergePreferences(current, patch));
      if (!ok) {
        // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
        throw new Error("writePreferences 返回 false（写盘失败）");
      }
    },
  };
}

/** 内存存储（单测用） */
export function memoryLocalePrefsStorage(
  initial: PreferencesFile | null = null,
): LocalePrefsStorage {
  let v = initial;
  return {
    load: async () => v,
    save: async (p) => {
      v = { ...(v ?? {}), ...p };
    },
  };
}

/** 从 `PreferencesFile` 里解出三态选择（不认识的值归「跟随系统」）。 */
export function parseLocalePrefs(file: PreferencesFile | null | undefined): LocaleChoice {
  return normalizeLocaleChoice((file ?? {}).language);
}

/**
 * 把一次改动**合进整份**偏好。
 *
 * ⚠️ 回写必须整份：只写 `{language}` 会把 `submitMode` / `avatarAnim` /
 * `figureMode` / 用户手加的未知字段**全部删掉**。
 * `avatar-prefs` 踩过同类坑（代价：`preferences.json` 从来没被创建过，
 * 而所有测试全绿），所以这里抽成纯函数，能单独断言。
 */
export function mergePreferences(
  current: PreferencesFile | null | undefined,
  patch: PreferencesFile,
): PreferencesFile {
  return { ...(current ?? {}), ...patch };
}

export function createLocalePrefsStore(storage: LocalePrefsStorage = ipcLocalePrefsStorage()) {  /**
   * 载入 —— **必须在 mount 之前 await**（`main.ts` 的 `bootstrap()`）。
   * 不 await 的话显式选了英文的用户会看到「中文 → 英文」闪一下。
   *
   * 读失败不阻塞启动：用「跟随系统」，跟没配过一样。
   */
  async function load(): Promise<LocaleChoice> {
    let parsed: LocaleChoice = LOCALE_SYSTEM;
    try {
      parsed = parseLocalePrefs(await storage.load());
    } catch {
      /* 读不到 ⇒ 跟随系统，不阻塞启动 */
    }
    applyLocaleChoice(parsed);
    return parsed;
  }

  /**
   * 切语言。
   *
   * ⚠️ **内存先改（同步），落盘异步 fire-and-forget** ——
   *    用户点一下要立刻看到整个界面换语言，不该被磁盘问题打断。
   *    但失败**必须记日志**（吞干净就是个永久静默 bug）。
   */
  function set(next: LocaleChoice): void {
    applyLocaleChoice(next);
    void storage.save({ language: next }).catch((e) => {
      console.error("[legion] 语言偏好没存住（本次生效，重启后会丢）：", e);
    });
  }

  return {
    /** ⚠️ 故意不缓存 —— 真值在 i18n 模块里，这里读的是那一个 */
    get value(): LocaleChoice {
      return getLocaleChoice();
    },
    load,
    set,
  };
}

export type LocalePrefsStore = ReturnType<typeof createLocalePrefsStore>;

/** 单例 */
let singleton: LocalePrefsStore | null = null;

export function getLocalePrefs(): LocalePrefsStore {
  if (!singleton) singleton = createLocalePrefsStore();
  return singleton;
}
