/**
 * 三栏布局的 store —— 把 `columns.ts` 的纯逻辑接到 `$state` + 存储上（**薄**）。
 *
 * 照 `appearance/enter.svelte.ts` / `editor/submit-mode.svelte.ts` 的手法：
 * 逻辑在纯函数里（有单测），这里只做三件事：持有状态、读写 storage、暴露给组件。
 *
 * ## 只存两样东西
 *
 * 1. `rightW`   —— 用户想要的右栏宽度（**被拖的那个**）
 * 2. `rightOpen` —— 用户**意图**（默认展开）
 *
 * ⚠️ 聊天区宽度**不存** —— 它是补集，由 `chatWidth()` 现算。
 *    把补集也存下来 = 两个事实源 = 必然不一致（拖完右栏忘了更新聊天区）。
 *
 * ## 窗口宽度不在这里
 *
 * 窗口宽是**运行时状态**（窗口一拉就变，没有"记住"的意义），
 * 由 `<svelte:window bind:innerWidth>` 拿，交给纯函数算。
 * 存进 localStorage 反而会出现"上次 1920、这次 1280，右栏还按 1920 算"的怪事。
 */

import {
  RIGHT_WIDTH_KEY,
  RIGHT_OPEN_KEY,
  DEFAULT_RIGHT_WIDTH,
  parseRightWidth,
  parseRightOpen,
  clampRightWidth,
} from "./columns";

/** 存储能力（注入 ⇒ 可测 / 隐私模式下静默降级） */
export type LayoutStorage = {
  get(key: string): string | null;
  set(key: string, value: string): void;
};

function localStorageAdapter(): LayoutStorage {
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
        /* 忽略 —— 布局不该因存储崩了而挂 */
      }
    },
  };
}

export function createLayoutStore(storage: LayoutStorage = localStorageAdapter()) {
  /** 用户想要的右栏宽度（未夹） */
  let rightW = $state<number>(parseRightWidth(storage.get(RIGHT_WIDTH_KEY)));

  /** 用户意图：右栏是否展开 */
  let rightOpen = $state<boolean>(parseRightOpen(storage.get(RIGHT_OPEN_KEY)));

  /**
   * 拖完落定：夹到动态上下限后存下来。
   *
   * ⚠️ **夹完再存**，不是存原始值 ——
   *    否则在 900 窗口拖到 800（被夹成 279），
   *    换到 1920 窗口会突然变成 800（用户从没要过这个宽度）。
   */
  function setRightWidth(windowW: number, desired: number): void {
    const clamped = clampRightWidth(windowW, desired);
    // 放不下时（夹成 0）不写库 —— 保留用户上次的意图
    if (clamped <= 0) return;
    rightW = clamped;
    storage.set(RIGHT_WIDTH_KEY, String(clamped));
  }

  /** 展开/收起 —— 记的是意图 */
  function setRightOpen(open: boolean): void {
    rightOpen = open;
    storage.set(RIGHT_OPEN_KEY, open ? "1" : "0");
  }

  function toggleRight(open?: boolean): void {
    setRightOpen(open === undefined ? !rightOpen : open);
  }

  return {
    get rightW() {
      return rightW;
    },
    get rightOpen() {
      return rightOpen;
    },
    setRightWidth,
    setRightOpen,
    toggleRight,
  };
}

export type LayoutStore = ReturnType<typeof createLayoutStore>;

/** 单例 */
let singleton: LayoutStore | null = null;

export function getLayoutStore(): LayoutStore {
  if (!singleton) singleton = createLayoutStore();
  return singleton;
}
