/**
 * 「回车发送」档位的 store —— 把 `enter.ts` 的纯逻辑接到 `$state` + 存储上（**薄**）。
 *
 * 照 `appearance/enter.svelte.ts` 的手法：**逻辑在纯函数里（有单测），
 * 这里只做三件事**：持有状态、读写 storage、暴露给组件。
 *
 * ## 为什么单开一个 store（不塞进 theme / appearance）
 *
 * 判据是「**改一个会不会影响另一个**」—— 不会。存储键也分开
 * （`legion.submitMode` vs `legion.theme` vs `legion.reportEnter`）：
 * 合成一个将来拆不开。
 *
 * ## ⚠️ 将来要搬到「快捷键」面板
 *
 * 煊 2026-11-09：切入点是**键位绑定**，理应住在快捷键那一节；
 * 但快捷键基建还没有（他让 cet 先研究）。
 *
 * ⇒ 现在的做法：**逻辑和存储先按最终形态放好**（纯函数 + 独立键），
 *    只在 UI 上先挂进「快捷键」节。等基建起来，
 *    这里**一行都不用改**，改的只是"谁读它"。
 *    （判据：把一个东西放对位置的成本，远低于先塞进错的抽屉再搬。）
 */

import {
  SUBMIT_MODE_KEY,
  parseSubmitMode,
  type SubmitMode,
} from "./enter";

/** 存储能力（注入 ⇒ 可测 / 隐私模式下静默降级） */
export type SubmitModeStorage = {
  get(key: string): string | null;
  set(key: string, value: string): void;
};

function localStorageAdapter(): SubmitModeStorage {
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
        /* 忽略 —— 设置不该因存储崩了而挂 */
      }
    },
  };
}

function createSubmitModeStore(storage: SubmitModeStorage = localStorageAdapter()) {
  /** 初始值：存储里有什么就是什么（垃圾值归默认，见 `parseSubmitMode`） */
  let value = $state<SubmitMode>(parseSubmitMode(storage.get(SUBMIT_MODE_KEY)));

  /**
   * 选一档。
   *
   * ⚠️ **没有「关掉」这个操作** —— 跟「正文出现动画」同一条判据
   * （煊 2026-11-09：不是可以关闭的，默认就得选一个）。
   *
   * 值域里只有四个合法档位 ⇒ 写进去的永远是用户选的那个，
   * 不存在"关了还记着哪个"的不一致。
   */
  function set(next: SubmitMode): void {
    value = next;
    storage.set(SUBMIT_MODE_KEY, next);
  }

  return {
    get value() {
      return value;
    },
    set,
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
export { createSubmitModeStore };
