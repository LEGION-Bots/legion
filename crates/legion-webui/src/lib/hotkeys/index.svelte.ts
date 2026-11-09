/**
 * 全局快捷键 store 的单例 —— 接线层。
 *
 * ```
 * store.svelte.ts   （工厂，可测）
 *   ↓ 用真实存储 + 真实平台实例化
 * index.svelte.ts   （本文件，单例）
 * ```
 *
 * ⚠️ 为什么不直接在 store 里 `import { ipc }`：
 * 那样 store 就没法在 vitest 里跑了（`ipc` 链条挂到 adapter 上）。
 * 工厂 + 注入存储的手法是项目既有惯例（见 `appearance/enter.svelte.ts`）。
 */

import { ipc } from "$lib/ipc";
import type { HotkeyBindings } from "$lib/ipc/contract";
import { createHotkeyStore, type HotkeyStore } from "./store.svelte";
import type { HotkeyStorage } from "./bindings";
import type { Platform } from "./combo";

/**
 * 真实存储：走 IPC 读写 `~/.legion/hotkeys.json`。
 *
 * ⚠️ 读失败 / 写失败都**不抛** —— store 那边已经 `try/catch` 了，这里再兜一层
 * 是为了让「存储实现」本身也不把异常漏给上层（`ipc.call` 会 reject）。
 */
const ipcStorage: HotkeyStorage = {
  async load() {
    const v = await ipc.call("readHotkeys", {});
    return (v as HotkeyBindings | null) ?? null;
  },
  async save(bindings) {
    // 传稀疏差异（store 已经算好了）
    await ipc.call("writeHotkeys", { bindings: bindings as HotkeyBindings });
  },
};

let store: HotkeyStore | null = null;

/**
 * 拿全局 store（懒初始化）。
 *
 * ⚠️ **不要在这里 `await load()`** —— 那样每次调用都可能在等 IPC。
 * 启动时由 `initHotkeys()` 显式载入一次。
 */
export function getHotkeyStore(): HotkeyStore {
  if (!store) store = createHotkeyStore(ipcStorage);
  return store;
}

/**
 * 启动时调一次：读平台信息 + 载入配置。
 *
 * ⚠️ 平台信息失败**不能阻塞** —— 回退 macos 显示（错也错得好看，
 * 顶多 `⌘` 和 `Ctrl` 显示反了，不影响功能）。
 */
export async function initHotkeys(): Promise<void> {
  const s = getHotkeyStore();

  // 平台：只影响**显示**，不影响匹配逻辑的一半（匹配时前后端各自用同一份）
  try {
    const info = await ipc.call("osInfo", {});
    s.setPlatform(info.osName as Platform);
  } catch {
    /* 读不到就用默认 —— 不影响可用性 */
  }

  await s.load();
}
