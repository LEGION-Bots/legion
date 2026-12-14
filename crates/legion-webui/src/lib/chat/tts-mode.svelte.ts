/**
 * 朗读三态开关的 **store** —— 把 `tts-mode.ts` 的纯逻辑接到 `$state` + 存储上（薄）。
 *
 * 照 `$lib/theme/theme.svelte.ts` 的写法：纯函数在 `tts-mode.ts`（有单测），
 * 这里只做两件事：持有状态、读写 localStorage。
 *
 * ## 为什么是全局一个（不是每条消息一份）
 *
 * 煊 2026-12-14 定的：三态是**全局模式**，「消息底部那行只是摆放位置」。
 * 所以每条消息 footer 上的按钮显示的是同一个态、点任意一条都改同一个值。
 *
 * ## 为什么存 localStorage（不存 preferences.json）
 *
 * 跟主题同一个判据：它是**本机界面偏好**（同步可读、没有 IPC 往返、没有跨设备语义）。
 * `preferences.json`（#859 语言那条）是异步的，要 `await` —— 这里没理由付那个成本。
 * 将来要跨设备同步再搬。
 */

import { TTS_MODE_KEY, nextTtsToggle, parseTtsToggle, type TtsToggleMode } from "./tts-mode";

/** 存储能力（注入 ⇒ 可测 / 隐私模式下静默降级） */
export type TtsModeStorage = {
  get(key: string): string | null;
  set(key: string, value: string): void;
};

/** 默认实现：localStorage（不可用时静默降级 —— 朗读开关不该因存储崩了而挂） */
function localStorageAdapter(): TtsModeStorage {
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

export function createTtsModeStore(storage: TtsModeStorage = localStorageAdapter()) {
  /** 初始值：存储里有什么就是什么（垃圾值 / 缺省 ⇒ off，见 `parseTtsToggle`） */
  let mode = $state<TtsToggleMode>(parseTtsToggle(storage.get(TTS_MODE_KEY)));

  function set(next: TtsToggleMode): void {
    mode = next;
    storage.set(TTS_MODE_KEY, next);
  }

  return {
    get mode(): TtsToggleMode {
      return mode;
    },
    set,
    /** 点朗读按钮一下：off → full → smart → off（煊 2026-12-13 定） */
    cycle(): void {
      set(nextTtsToggle(mode));
    },
  };
}

export type TtsModeStore = ReturnType<typeof createTtsModeStore>;

/** 单例（应用里只该有一个朗读三态） */
let singleton: TtsModeStore | null = null;

export function getTtsModeStore(): TtsModeStore {
  if (!singleton) singleton = createTtsModeStore();
  return singleton;
}

/** 测试用：造一个独立实例（带注入的存储） */
export { createTtsModeStore as createTtsModeStoreForTest };
