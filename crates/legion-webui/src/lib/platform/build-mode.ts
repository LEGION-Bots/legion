/**
 * 构建模式（dev / release）的**前端唯一出口**。
 *
 * # 为什么要有它
 *
 * `main.ts` 原来只在「URL 带 `?skip-login`」时才去问一次 Rust 的 `buildInfo` ——
 * 因为那时只有登录门需要这个值。
 *
 * 后来别的功能也要用同一个事实（#640：release 版要简化错误文案），
 * 如果各自再打一次 IPC、各自记一份，就变成 **一个事实多个来源** ——
 * 迟早有两个地方持反，而持反**不会报错**。
 *
 * ⇒ 启动时问一次，存这儿，全局共用一个值。
 *
 * # ⚠️ 不许用别的办法判断构建模式
 *
 * | 写法 | 为什么不行 |
 * |---|---|
 * | `import.meta.env.DEV` | vite 的开关，跟 `cfg!(dev)` 可以任意混搭，混错不报错 |
 * | `shell.svelte.ts` 的 `isDev` | **同名不同义** —— 那个说的是「当前停没停在 dev 面板」 |
 * | `debug_assertions` | `tauri build --debug` 也是 true，但 `dev` 是 false |
 *
 * 只有 `ipc.buildInfo` 是跟 Rust 侧同一个 `cfg!(dev)`（见 `contract.ts::buildInfo`）。
 *
 * # 为什么不是 `$state`
 *
 * 构建模式在**一个进程生命周期内不变** —— 启动时写一次，之后只读。
 * 用响应式状态会给人「它会变」的错觉。
 */

export type BuildMode = "dev" | "release" | "unknown";

let mode: BuildMode = "unknown";

/**
 * 记下启动时读到的构建模式。
 *
 * @param isDev `null` = `buildInfo` 读失败（IPC 没注册 / 序列化变了）
 */
export function setBuildMode(isDev: boolean | null): void {
  mode = isDev === null ? "unknown" : isDev ? "dev" : "release";
}

export function getBuildMode(): BuildMode {
  return mode;
}

/**
 * 是不是 dev 构建。
 *
 * @returns `true` = dev / `false` = release / **`null` = 读不到**
 *
 * ⚠️ `null` 时**调用方必须按 release 处理**（信息更少的那一侧）。
 * 跟 `auth/login-gate.ts` 同一个安全默认 —— 拿不准就别把内部细节漏出去。
 */
export function isDevBuild(): boolean | null {
  return mode === "unknown" ? null : mode === "dev";
}

/** 只给测试用：把模块状态恢复成「还没读」。 */
export function resetBuildModeForTest(): void {
  mode = "unknown";
}
