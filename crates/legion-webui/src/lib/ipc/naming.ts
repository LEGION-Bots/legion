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

/**
 * ⭐ **参数名也转** camelCase → snake_case（2026-10-18 慢通道实测发现的坑）。
 *
 * ## 为什么需要
 *
 * `toSnake` 只处理**命令名**。Tauri 2 同样**不转参数名**：
 * Rust 侧 `fn list_todo_items(list_id: String, include_done: bool)` 要的是
 * `{ list_id, include_done }`，而前端（按 TS 习惯）传的是
 * `{ listId, includeDone }` ⇒ **缺必需参数，命令直接报错**。
 *
 * ## ⚠️ 为什么**只转顶层**
 *
 * Tauri 的参数是**平铺**的（`invoke("cmd", { name, age })`），所以顶层 key
 * 必须跟 Rust 函数参数名一致。但**嵌套对象里的字段不归 Tauri 管** ——
 * 它们由 Rust 侧的 `#[serde(rename_all = "camelCase")]` 负责。
 *
 * 如果递归转所有 key，就会把 `input.listId` 也转成 `list_id`，
 * 而 serde 期望的正是 `listId` ⇒ **反而弄坏**。
 *
 * 判据：**翻译发生在边界，边界只到顶层。**
 *
 * ## 为什么在适配器里转，而不是把契约改成 snake_case
 *
 * 跟 `toSnake` 同一条理由：契约是前端的语言，Rust 是 core 的语言，
 * 翻译只该在适配器（AGENTS.md：适配器只做翻译，不做决策）。
 */
export function toSnakeArgs(
  args: Record<string, unknown> | undefined | null,
): Record<string, unknown> {
  if (!args) return {};
  const out: Record<string, unknown> = {};
  for (const [k, v] of Object.entries(args)) {
    out[toSnake(k)] = v; // ⚠️ 值原样传（嵌套对象不动）
  }
  return out;
}
