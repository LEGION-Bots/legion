/**
 * 主题 store —— 把 `mode.ts` 的纯逻辑接到 `$state` + 存储 + DOM 上（**薄**）。
 *
 * 按 AGENTS.md §2.3：**业务逻辑在 `mode.ts`（纯函数，有单测）**，
 * 这里只做三件事：持有状态、读写 storage、把值应用到 document。
 *
 * ## 为什么单独一个 store（不塞进 shell store）
 *
 * shell store 管的是「**停在哪一栏**」（导航）；主题是**平台设置**，
 * 两者生命周期/归属都不同。判据：它俩谁都不依赖谁。
 *
 * ## 初始化时机
 *
 * `initTheme()` 在 `main.ts` 里**mount 之前**调 —— 免得先闪一下深色再变浅色
 * （跟语言的 `getLocalePrefs().load()` 同一个位置、同一个理由）。
 *
 * ⚠️ 两者有一点**不一样**，别照抄：主题是**同步**的（存 localStorage，
 * `getItem` 就拿到了）；语言从 #859 起是**异步**的（存 `preferences.json`，要 `await`）。
 * 抄这里的同步写法去接语言 ⇒ 显式选了英文的用户会看到「中文 → 英文」闪一下。
 */

import { applyMode, parseMode, THEME_KEY, type ThemeMode } from "./mode";

/** 存储能力（注入 ⇒ 可测 / 可在隐私模式下静默降级） */
export type ThemeStorage = {
  get(key: string): string | null;
  set(key: string, value: string): void;
};

/** 默认实现：localStorage（不可用时静默降级 —— 主题不该因存储崩了而挂） */
function localStorageAdapter(): ThemeStorage {
  return {
    get: (k) => {
      try {
        return globalThis.localStorage?.getItem(k) ?? null;
      } catch {
        return null;
      }
    },
    set: (k, v) => {
      try {
        globalThis.localStorage?.setItem(k, v);
      } catch {
        /* 忽略 */
      }
    },
  };
}

function createThemeStore(storage: ThemeStorage = localStorageAdapter()) {
  const root = globalThis.document?.documentElement;

  /** 初始值：存储里有什么就是什么（垃圾值归 auto，见 parseMode） */
  let mode = $state<ThemeMode>(parseMode(storage.get(THEME_KEY)));

  function set(next: ThemeMode): void {
    mode = next;
    if (root) applyMode(root, next); // 真正的"切"在这（改一个属性）
    storage.set(THEME_KEY, next);
  }

  return {
    get mode() {
      return mode;
    },
    /**
     * 启动时把当前值**落到 DOM**（值本身在读存储时就定了）。
     *
     * ⚠️ 为什么要有这一步：`$state` 的初值只在 store 创建时读一次，
     * 而 DOM 上的 `data-theme` 得**显式设一次**（否则应用停在 `app.css` 的默认上，
     * 存储里存的 `light` 就白存了）。
     */
    apply(): void {
      if (root) applyMode(root, mode);
    },
    set,
  };
}

export type ThemeStore = ReturnType<typeof createThemeStore>;

/** 单例（应用里只该有一个主题状态） */
let singleton: ThemeStore | null = null;

export function getThemeStore(): ThemeStore {
  if (!singleton) singleton = createThemeStore();
  return singleton;
}

/**
 * 启动时调一次（`main.ts`，mount 之前）。
 *
 * 读存储 → 落到 DOM。要在 mount 前调，**免得闪一下默认主题**。
 */
export function initTheme(): ThemeMode {
  const s = getThemeStore();
  s.apply();
  return s.mode;
}

/** 测试用：造一个独立实例（带注入的存储） */
export { createThemeStore };
