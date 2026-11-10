/**
 * 「回车发送」档位的 store —— 把 `enter.ts` 的纯逻辑接到 `$state` + 存储上（**薄**）。
 *
 * ══════════════════════════════════════════════════════════════
 * 2026-11-09 改：存储从 localStorage 搬到 `~/.legion/preferences.json`
 * ══════════════════════════════════════════════════════════════
 *
 * 阿呆 #305 原先把档位存 `localStorage["legion.submitMode"]`，并在注释里
 * 预留了这句话：
 *
 * > 等基建起来，这里**一行都不用改**，改的只是"谁读它"。
 *
 * 现在就是「谁读它」变了，机制**一行没改**（`decideEnter` 纯函数、四档、
 * `getMode` 传 getter —— 全部保留）。
 *
 * ## 为什么必须搬（不是「统一好看」）
 *
 * ⚠️ **`LEGION_HOME` 隔离会失灵** —— 破坏性测试靠
 * `LEGION_HOME=/tmp/legion-dev` 换数据根，但 localStorage 在
 * **WebView 自己的用户目录**，不跟着走 ⇒ 测试里改的档位会串进真实配置。
 *
 * ## ⚠️ 最大的坑：老用户不能重新设一遍
 *
 * #305 已经合并上线，**用户可能已经改过档位**。所以启动时要迁移：
 *
 * ```
 * ① 读 localStorage 老键
 * ② 有值 → 写进 Rust 文件 → 清掉 localStorage 键（一次性）
 * ③ 没有 → 直接读 Rust 文件
 * ```
 *
 * ⚠️ 迁移必须**先写新存储成功，再清老键** —— 顺序反了又恰好写失败，
 * 用户的设置就**真丢了**（老的新的一起没）。
 *
 * ⚠️ 迁移完成后一定要清老键，否则下次启动又读到它，把用户后来的修改盖回去。
 *
 * ## 为什么 `set` 仍是同步的
 *
 * 调用方（`MarkdownInput` / 设置界面）是**用户点一下就要立刻看到变化**的。
 * 写盘失败不该让按钮看起来没反应。
 * ⇒ 内存先改（同步），落盘异步 fire-and-forget（失败只记日志）。
 * 这跟 `hotkeys` store 是同一条判据。
 */

import { SUBMIT_MODE_KEY, parseSubmitMode, type SubmitMode } from "./enter";
import type { PreferencesFile } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";

/**
 * 存储能力。
 *
 * ⚠️ **异步** —— 真实现走 IPC（读文件）。但 `set` 不等它（见文件头注释）。
 */
export type SubmitModeStorage = {
  /** 读文件里存的档位（原始字符串；null = 没配过） */
  load(): Promise<string | null>;
  /** 写文件（fire-and-forget，失败只记日志） */
  save(mode: string): Promise<void>;
};

/**
 * localStorage 老键的读取 —— **只用于迁移**。
 *
 * 单独抽出来是为了让迁移逻辑能单测（注入假的 reader）。
 */
export type LegacyReader = {
  /** 读老键；没有返回 null */
  read(): string | null;
  /** 迁移完成后清掉老键 */
  clear(): void;
};

export function legacyLocalStorageReader(): LegacyReader {
  return {
    read() {
      try {
        return globalThis.localStorage?.getItem(SUBMIT_MODE_KEY) ?? null;
      } catch {
        return null;
      }
    },
    clear() {
      try {
        globalThis.localStorage?.removeItem(SUBMIT_MODE_KEY);
      } catch {
        /* 隐私模式之类 —— 清不掉不影响功能，下次启动会再试一次 */
      }
    },
  };
}

/**
 * 真实存储：走 IPC 读写 `~/.legion/preferences.json`。
 *
 * ⚠️ **回写要保持整份**（带 `unknown` 字段）—— 本版本不认识的偏好
 * 不能因为「我改了 submitMode」就被删掉。
 * 所以保存前先读一次当前文件，把 submitMode 换掉再整份写回。
 */
export function ipcPreferencesStorage(): SubmitModeStorage {
  return {
    async load() {
      const file = await ipc.call("readPreferences", {});
      return file?.submitMode ?? null;
    },
    async save(mode) {
      // 先读回整份（保住未知字段），再换掉 submitMode 写回
      let current: PreferencesFile = {};
      try {
        current = (await ipc.call("readPreferences", {})) ?? {};
      } catch {
        /* 读不到就当空的 —— 至少把这次改动存下去 */
      }
      /**
       * ⚠️ **必须看返回值**（2026-11-10）。
       *
       * Rust 侧 `write_preferences` 返回 `bool`：`false` = 写盘失败
       * （目录不可写 / 序列化出错）—— 它**不会 reject**，所以
       * 光 `.catch()` 一个字都接不到，失败完全无声。
       *
       * 而调用方 `set()` 只关心「内存改了没」，不关心落盘结果 ⇒
       * 这条如果不在这里报出来，**「存不住」就是永久的静默 bug**
       * （实测代价：`~/.legion/preferences.json` 从来没被创建过，
       *   而所有测试全绿）。
       *
       * ⇒ 转成 reject，让 `set()` 的 catch 能记一笔（见那边的注释）。
       */
      const ok = await ipc.call("writePreferences", {
        prefs: { ...current, submitMode: mode as SubmitMode },
      });
      if (!ok) {
        // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
        throw new Error("writePreferences 返回 false（写盘失败）");
      }
    },
  };
}

/**
 * 内存存储 —— 单测用。
 *
 * ⚠️ 它**不模拟** localStorage：迁移逻辑要单独测（见 `legacy` 参数）。
 */
export function memoryStorage(initial: string | null = null): SubmitModeStorage {
  let v = initial;
  return {
    load: async () => v,
    save: async (m) => {
      v = m;
    },
  };
}

export function createSubmitModeStore(
  storage: SubmitModeStorage = ipcPreferencesStorage(),
  legacy: LegacyReader = legacyLocalStorageReader(),
) {
  /**
   * 初始值：**先用默认**，然后异步从存储读回来。
   *
   * ⚠️ 不能同步读（IPC 是异步的）⇒ 首帧会是默认档位。
   * 这个瞬间的差异应该是无害的：用户还没按键。
   * （如果哪天有地方依赖「首帧就是正确档位」，得改成阻塞初始化。）
   */
  let value = $state<SubmitMode>(parseSubmitMode(null));

  /** 是否已经从存储载入过（防止设置界面在载入前显示错的档位） */
  let ready = $state(false);

  /** 内存里的值立刻生效，落盘异步（失败不打扰用户） */
  function set(next: SubmitMode): void {
    value = next;
    /**
     * ⚠️ **失败要记日志，不能吞干净**（2026-11-10）。
     *
     * 「不弹错」是对的（用户点一下就该看到变化，不该被磁盘问题打断），
     * 但「一句都不留」是错的 —— 正是这个吞掉让
     * 「`writePreference` 参数名对不上 ⇒ 从来存不进去 ⇒ 重开就重置」
     * 这个 bug 活得毫无痕迹（改了半年没人发现）。
     *
     * ⇒ 走 `console.error`：`logging_bridge` 会把它落进日志文件，
     * 而且**界面上不打扰用户**（同一套判据用在下面 `load()` 的 catch）。
     */
    void storage.save(next).catch((e) => {
      console.error("[legion] 回车发送方式没存住（本次生效，重启后会丢）：", e);
    });
  }

  /**
   * 启动时载入 + 迁移。
   *
   * 顺序（⚠️ 不能反，见文件头注释）：
   * 1. 读文件 —— 有值就用它（文件是权威，因为它才是新位置）
   * 2. 文件没有 → 读 localStorage 老键
   * 3. 老键有值 → **先写文件**，成功了才清老键
   */
  async function load(): Promise<void> {
    try {
      const fromFile = await storage.load();
      if (fromFile != null) {
        // 文件里有值 ⇒ 新位置已经是权威，老键（如果有）该清掉
        value = parseSubmitMode(fromFile);
        legacy.clear();
        ready = true;
        return;
      }

      // 文件没有 ⇒ 看看老位置（#305 时代存的）
      const fromLegacy = legacy.read();
      if (fromLegacy != null) {
        const parsed = parseSubmitMode(fromLegacy);
        value = parsed;
        /*
         * ⚠️ **先写新存储，成功了再清老键**。
         * 顺序反过来的话：写失败 + 已清老键 = 用户设置真丢了。
         * 这里失败也不清 —— 下次启动会再试一次迁移。
         */
        try {
          await storage.save(parsed);
          legacy.clear();
        } catch {
          /* 写失败：保留老键，下次再迁 */
        }
      }
      // 都没值 ⇒ 保持默认（send）
    } catch {
      /* 读失败 ⇒ 用默认，不阻塞启动 */
    } finally {
      ready = true;
    }
  }

  return {
    get value() {
      return value;
    },
    /** 是否已载入完成（首帧可能是默认值，见 `value` 的注释） */
    get ready() {
      return ready;
    },
    set,
    load,
  };
}

export type SubmitModeStore = ReturnType<typeof createSubmitModeStore>;

/** 单例（应用里只该有一个这个设置） */
let singleton: SubmitModeStore | null = null;

export function getSubmitModeStore(): SubmitModeStore {
  if (!singleton) singleton = createSubmitModeStore();
  return singleton;
}

/** 测试用：造一个独立实例（带注入的存储） */
export { createSubmitModeStore as createStore };
