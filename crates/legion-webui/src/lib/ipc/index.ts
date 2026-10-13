import { createMockAdapter, mockConfig } from "./mock-adapter";
import { createTauriAdapter } from "./tauri-adapter";
import type { IpcAdapter } from "./types";

/**
 * 环境探测：在不在 Tauri runtime 里。
 *
 * Tauri 会往 window 注入 __TAURI_INTERNALS__；纯浏览器里它是 undefined。
 * 这就是「同一个前端，两种运行环境」的切换开关。
 */
export const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

/**
 * 全局 IPC 实例——组件里 import 这个用。
 *
 *   import { ipc } from "$lib/ipc";
 *   const msg = await ipc.call("greet", { name: "x" });
 *
 * tauri dev / 打包 → 真 adapter；浏览器开 vite dev → mock adapter。
 */
export const ipc: IpcAdapter = isTauri
  ? createTauriAdapter()
  : createMockAdapter();

// 暴露给测试/调试：CDP 里可以读 window.__IPC_MODE__ 断言走了哪条路
if (typeof window !== "undefined") {
  const w = window as unknown as Record<string, unknown>;
  w.__IPC_MODE__ = ipc.mode;
  // 仅 dev：CDP 里调 __MOCK_CONFIG__.latency = 300 看 loading 态（默认 0）
  if (ipc.mode === "mock") {
    w.__MOCK_CONFIG__ = mockConfig;
  }
}

export * from "./contract";
export type { IpcAdapter } from "./types";
