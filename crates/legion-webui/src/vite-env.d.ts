/// <reference types="svelte" />
/// <reference types="vite/client" />

/**
 * 全局类型补充。
 *
 * ⚠️ `__IPC_MODE__` 是 `ipc/index.ts` 在启动时挂在 `window` 上的**调试标记**
 * （`"mock"` / `"tauri"` / `"http"`），CDP 里读它断言"走了哪条路"。
 * 不声明的话组件里读它 TS 会报错（`tsc` 不报、`svelte-check` 报 —— 踩过）。
 */
declare global {
  interface Window {
    __IPC_MODE__?: "mock" | "tauri" | "http";
  }
}

export {};
