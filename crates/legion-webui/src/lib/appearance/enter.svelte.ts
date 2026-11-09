/**
 * 报告正文出现动画的 store —— 把 `enter.ts` 的纯逻辑接到 `$state` + 存储上（**薄**）。
 *
 * 照 `theme/theme.svelte.ts` 的手法：**逻辑在纯函数里（有单测），
 * 这里只做三件事**：持有状态、读写 storage、暴露给组件。
 *
 * ## 为什么和主题分成两个 store
 *
 * 判据是「**改一个会不会影响另一个**」—— 不会。
 * 而且存储键也分开（`legion.reportEnter` vs `legion.theme`）：
 * 合成一个将来拆不开。
 *
 * ## 为什么不需要 `apply()`（跟主题不一样）
 *
 * 主题要改 `document.documentElement` 的属性（全局 DOM 状态），
 * 所以有个「启动时落一次」的问题。
 *
 * 正文动画不是 —— 它只是个 class，由 `ChatMessage` 渲染时读这个 store 决定挂不挂。
 * 组件读 `$state` 就是响应式的，**没有"先闪一下默认值"的风险**。
 */

import {
  DEFAULT_ENTER_ANIMATION,
  ENTER_ANIMATION_KEY,
  parseEnterAnimation,
  type EnterAnimation,
} from "./enter";

/** 存储能力（注入 ⇒ 可测 / 隐私模式下静默降级） */
export type EnterStorage = {
  get(key: string): string | null;
  set(key: string, value: string): void;
};

function localStorageAdapter(): EnterStorage {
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

function createEnterAnimationStore(storage: EnterStorage = localStorageAdapter()) {
  /** 初始值：存储里有什么就是什么（垃圾值归默认，见 `parseEnterAnimation`） */
  let value = $state<EnterAnimation>(parseEnterAnimation(storage.get(ENTER_ANIMATION_KEY)));

  /**
   * 是否启用。
   *
   * ⚠️ 用**同一个键**存 `"off"`，不另开一个 boolean ——
   * 「关」和「选了哪个」是同一件事的两个取值，两个字段会不一致
   * （关了但还记着 C、再打开该恢复 C 还是 A？一个键就没有这个问题）。
   */
  function set(next: EnterAnimation): void {
    value = next;
    storage.set(ENTER_ANIMATION_KEY, next);
  }

  /** 开关：开 = 恢复上次选的（没有就默认 a）；关 = `off` */
  function setEnabled(on: boolean): void {
    if (on) {
      // 上次如果是 off，恢复到默认 —— 不编一个"上次"出来
      set(value === "off" ? DEFAULT_ENTER_ANIMATION : value);
    } else {
      set("off");
    }
  }

  return {
    get value() {
      return value;
    },
    /** 是否启用（给「启用」勾选框用） */
    get enabled() {
      return value !== "off";
    },
    set,
    setEnabled,
  };
}

export type EnterAnimationStore = ReturnType<typeof createEnterAnimationStore>;

/** 单例（应用里只该有一个这个设置） */
let singleton: EnterAnimationStore | null = null;

export function getEnterAnimationStore(): EnterAnimationStore {
  if (!singleton) singleton = createEnterAnimationStore();
  return singleton;
}

/** 测试用：造一个独立实例（带注入的存储） */
export { createEnterAnimationStore };
