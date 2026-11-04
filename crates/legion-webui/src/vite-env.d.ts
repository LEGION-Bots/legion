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

  /**
   * ⭐ 应用版本号 —— 由 `vite.config.ts` 从 `tauri.conf.json` 注入（构建期替换）。
   *
   * ⚠️ **必须写在 `declare global {}` 里面**：本文件末尾有 `export {}`，
   * 整个文件是**模块**，模块里的 `declare const` 是模块作用域、不是全局 ——
   * 写在块外面 `tsc` 会报 `Cannot find name '__APP_VERSION__'`
   * （2026-11-04 实测踩了一次；而 `vitest` 因为走的是构建期替换，反而是绿的
   *  —— 典型「测试绿、类型检查红」，别只看测试）。
   *
   * ⚠️ **不要在 TS 里写死版本号**：那是同一个事实的第二、第三个来源，
   * 发版时改漏一处不会报错，只会让界面/工作台看到错的版本。
   * 见 `vite.config.ts` 顶部的判据。
   */
  const __APP_VERSION__: string;
}

export {};
