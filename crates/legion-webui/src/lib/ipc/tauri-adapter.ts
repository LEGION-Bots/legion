import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toSnake } from "./naming";
import type { IpcAdapter } from "./types";

/**
 * 真 Tauri 适配器。
 *
 * 这是整个 src/ 里**唯一**允许 import @tauri-apps/api 的文件。
 * 别的文件都不许碰——一旦散落，mock 就拼不起来了。
 */
export function createTauriAdapter(): IpcAdapter {
  return {
    mode: "tauri",
    /**
     * ⚠️ **只转命令名，参数名原样传**（2026-10-19 慢通道实测定案）。
     *
     * - **命令名要转**：Rust 函数名是 `list_todo_items`，前端契约是 `listTodoItems`。
     *   Tauri 2 **不做**命令名的大小写转换 ⇒ 必须自己转。
     * - **参数名不要转**：Tauri 2 默认就按 **camelCase** 取参数
     *   （`#[tauri::command]` 生成的 wrapper 带 `rename_all = "camelCase"`）。
     *   我们手动转成 snake_case 反而让它找不到 —— 而 `Option` 参数找不到时会
     *   **静默变成 None**（正好是"移到未分组"的合法值）⇒ 不报错、写错数据。
     *
     * 详见 `naming.ts` 里那段长注释（含实测日志）。
     */
    call: (cmd, args) =>
      invoke(toSnake(cmd as string), args as Record<string, unknown>) as Promise<never>,
    listen: (event, handler) =>
      listen(event as string, (e) => handler(e.payload as never)),
  };
}
