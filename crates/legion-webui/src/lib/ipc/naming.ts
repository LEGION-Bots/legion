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
 * ⚠️⚠️ **参数名不要转**（2026-10-19 慢通道实测定案）。
 *
 * ## 事实（Tauri 官方文档）
 *
 * > The arg name on the JS side is the **camelCase** form of the Rust parameter name,
 * > and that is the default: `#[tauri::command]` builds its wrapper with
 * > `rename_all = "camelCase"`.
 * > To accept `snake_case` keys instead, opt in per command with
 * > `#[tauri::command(rename_all = "snake_case")]`.
 *
 * 也就是：Rust `fn foo(group_id: ...)`，前端传 `{ groupId }` ——
 * **Tauri 自己会转**。我们再手动转成 `group_id`，反而让它找不到。
 *
 * ## 为什么这个 bug 藏了这么久
 *
 * 项目里**几乎所有**参数都是**单词**（`id` / `name` / `view` / `query` / `input`），
 * 单词的 camelCase 和 snake_case 长得一模一样 ⇒ 转不转都对。
 *
 * 直到 `moveTodoList(id, groupId)` 出现 —— **第一个真正的双词参数**。
 *
 * ## ⚠️⚠️ 为什么它错得毫无声息
 *
 * Rust 侧是 `group_id: Option<String>`。Tauri 找不到 key ⇒ 当没传 ⇒ `None`。
 * 而 `None` 在我们的语义里**是合法值**（"移到未分组"）：
 * **不报错、返回 `ok: true`、写进去的结果是错的。**
 *
 * 实测（用户拖到组里）：
 * ```
 * commit moveList {listId, groupId: "t18dfd..."}   ← 前端传了
 * moveList returned {ok: true}                      ← 后端说成功
 * ```
 * 数据库里却是 `group_id = NULL`，而 `sort_order` 被改成 39/41（乱序）。
 *
 * ## 判据
 *
 * **`Option` 参数的"缺失"和"显式 None"必须能区分。** 分不开时：
 * - 要么参数改非 Option（缺失就报错，别静默）
 * - 要么保证参数名绝对传对
 *
 * ⇒ 现在只保留 `toSnake`（**命令名**要转，因为 Rust 函数名是 `list_todo_items`
 *   而前端契约是 `listTodoItems`）。**参数名原样透传。**
 */
