/**
 * 命令名翻译 —— **纯函数，可单测**（AGENTS.md §2.3）。
 *
 * ⚠️ 单独一个文件（而不是塞在 `tauri-adapter.ts` 里）的理由：
 * 那个文件 import 了 `@tauri-apps/api`，测试环境里跑不起来；
 * 这个函数是**纯字符串处理**，跟 Tauri 一点关系都没有 ⇒ 拆出来就能测。
 */

/**
 * ⭐ **camelCase → snake_case**（2026-10-16 实测发现的坑）。
 *
 * ## 为什么必须有这一步
 *
 * Tauri 2 **不做命令名的大小写转换** —— 前端调 `listAgents` 会得到
 * `Command listAgents not found`，必须调 `list_agents`（跟 Rust 函数名一致）。
 *
 * ⚠️ 这个坑藏了很久：之前只测过 `greet`（**单词名，没有大小写问题**），
 * 于是 `getVersion` / `listAgents` 在**真 Tauri 里从来没通过** ——
 * 而 mock 模式下一切正常，所以快通道完全看不出来。
 * （2026-10-16 加了 `listPlatformTools` 才撞出来。）
 *
 * ## 为什么在**适配器**里转，而不是把契约改成 snake_case
 *
 * 因为**这就是适配器的职责**（AGENTS.md：*「适配器只做翻译，不做决策」*）：
 * - 契约（`contract.ts`）= 前端的语言（camelCase，TS 习惯）
 * - Rust 命令 = core 的语言（snake_case）
 * - **两边都不认识对方的命名习惯 ⇒ 翻译只在这儿**
 */
export function toSnake(cmd: string): string {
  return cmd.replace(/[A-Z]/g, (c) => "_" + c.toLowerCase());
}
