/**
 * ⭐ **联网搜索开关的 store**（#855）—— 输入框那个胶囊按钮的状态。
 *
 * ══════════════════════════════════════════════════════════════
 * 它控制的是**钱**，所以三条纪律跟别的偏好不一样
 * ══════════════════════════════════════════════════════════════
 *
 * | 纪律 | 为什么 |
 * |---|---|
 * | **默认关** | 那个工具每次调用扣用户的 dgc 积分 ⇒ 默认开 = 默认花用户的钱 |
 * | **写失败要报** | 「用户以为开了、其实没存上」⇒ 重启后又关了，而他不知道为什么 |
 * | **读失败按关** | 读不出来时开着的代价是「可能花了钱」，关着的代价只是「这次搜不了」 |
 *
 * ## ⚠️ 存储是 `~/.legion/preferences.json` 的 `webSearch` 字段
 *
 * 跟 `submitMode` / 头像偏好**同一个文件**。不新开文件：
 *
 * - 它就是一个「行为偏好」（不参与任何键位匹配，同 `submitMode` 的判据）
 * - 新开一个文件 = 多一份要备份 / 要迁移 / 要清理的盘上状态
 *
 * ## ⚠️ 写的时候要**先读整份再改一个字段**
 *
 * `writePreferences` 是**整份覆盖**（它带 `unknown` 字段回写，用来保住本版本
 * 不认识的偏好）。只传 `{ webSearch: true }` 会把 `submitMode` 一起抹掉。
 * 照 `submit-mode.svelte.ts` 的 `ipcPreferencesStorage().save()` 抄。
 *
 * ## ⚠️ 已知的窄竞态
 *
 * 「读整份 → 改一个字段 → 写回」在**两个设置同时被改**时可能丢一个
 * （读-改-写不是原子）。实际触发条件是「两次修改的间隔短于一次 IPC 往返」（毫秒级），
 * 而这两个开关都是人手动点的 —— 不为此造一把前端锁。
 * 真要收敛，正解是后端加一个 `patch_preferences` 命令（只改给定字段）；
 * 那是另一件事，不在 #855。
 *
 * ## ⚠️ 生效时机：**下一个 turn**
 *
 * 前端写完文件，Rust 侧在 `Stage::TurnStart` 才读它对齐工具表。
 * 也就是说：**点开关 → 发消息 → 那一轮就生效**（用户感知上是实时的）。
 * 而「当前这一轮已经在跑了」时改它不会影响正在跑的这轮 —— 它的 `tools`
 * 已经发出去了，这是结构化的事实，不是缺陷。
 */

import type { PreferencesFile } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";

/**
 * 存储能力 —— **异步**（走 IPC 读文件）。
 *
 * 抽成类型是为了单测能注入内存实现（真 IPC 在 vitest 里跑不了）。
 */
export type WebSearchStorage = {
  /** 读文件里存的开关（`false` = 没开 / 没设过） */
  load(): Promise<boolean>;
  /** 写文件（失败要 **reject**，见文件头「写失败要报」） */
  save(on: boolean): Promise<void>;
};

/**
 * 真实现：读写 `~/.legion/preferences.json` 的 `webSearch`。
 */
export function ipcWebSearchStorage(): WebSearchStorage {
  return {
    async load() {
      const file = await ipc.call("readPreferences", {});
      // ⚠️ 只有严格的 `true` 才算开 —— `undefined` / `null` / 非布尔值一律当关。
      //    控制花钱的东西不能靠「真值」判断（`"false"` 这个字符串是真值）。
      return file?.webSearch === true;
    },
    async save(on) {
      // 先读回整份（保住 submitMode / 头像偏好 / unknown 字段），再换这一个
      let current: PreferencesFile = {};
      try {
        current = (await ipc.call("readPreferences", {})) ?? {};
      } catch {
        /* 读不到就当空的 —— 至少把这次改动存下去 */
      }
      const ok = await ipc.call("writePreferences", {
        prefs: { ...current, webSearch: on },
      });
      /**
       * ⚠️ **必须看返回值**（2026-11-10 那条教训，`submit-mode` 踩过）。
       *
       * Rust 侧 `write_preferences` 返回 `bool`：`false` = 写盘失败，
       * 它**不会 reject** ⇒ 光 `.catch()` 一个字都接不到，失败完全无声。
       * 当时的代价是 `preferences.json` 从来没被创建过，而所有测试全绿。
       */
      if (!ok) {
        // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
        throw new Error("writePreferences 返回 false（写盘失败）");
      }
    },
  };
}

/**
 * 内存存储 —— 单测用。
 */
export function memoryStorage(initial = false): WebSearchStorage {
  let v = initial;
  return {
    load: async () => v,
    save: async (on) => {
      v = on;
    },
  };
}

export function createWebSearchStore(storage: WebSearchStorage = ipcWebSearchStorage()) {
  /**
   * 初始值 `false`（= 关）。
   *
   * ⚠️ 不能同步读（IPC 是异步的）⇒ 首帧一定是关。
   * 这个瞬间的差异是**安全的**：它只是让按钮先显示「关」，
   * 而真正的花钱决定发生在「下一轮发给模型的 tools 数组」，
   * 那时 Rust 读的是文件（权威），不是这里的内存值。
   */
  let value = $state(false);

  /** 是否已经从存储载入过（设置界面 / 首帧判断用） */
  let ready = $state(false);

  /** 内存立刻生效，落盘异步（失败只记日志，不打扰用户） */
  function set(next: boolean): void {
    value = next;
    void storage.save(next).catch((e) => {
      /**
       * ⚠️ 失败要留痕，不能吞干净（同 `submit-mode` 的判据）。
       *
       * 「不弹错」是对的（用户点一下就该看到变化），但「一句都不留」是错的 ——
       * 那正是「参数名对不上 ⇒ 从来存不进去 ⇒ 重开就重置」活了半年的原因。
       */
      // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
      console.error("[legion] 联网开关没存住（本次生效，重启后会丢）：", e);
    });
  }

  function toggle(): void {
    set(!value);
  }

  /** 启动时载入。读失败 ⇒ 保持默认（关）。 */
  async function load(): Promise<void> {
    try {
      value = await storage.load();
    } catch (e) {
      // i18n-exempt: 开发者看的异常文案，只进 console，不上屏
      console.error("[legion] 读联网开关失败，按【关】处理：", e);
    } finally {
      ready = true;
    }
  }

  return {
    get value() {
      return value;
    },
    get ready() {
      return ready;
    },
    set,
    toggle,
    load,
  };
}

export type WebSearchStore = ReturnType<typeof createWebSearchStore>;

/** 单例（这个开关全应用只有一个） */
let singleton: WebSearchStore | null = null;

export function getWebSearchStore(): WebSearchStore {
  if (!singleton) singleton = createWebSearchStore();
  return singleton;
}

/** 测试用：造一个独立实例（带注入的存储） */
export { createWebSearchStore as createStore };
