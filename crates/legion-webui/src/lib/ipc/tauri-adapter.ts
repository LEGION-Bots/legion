import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toSnake } from "./naming";
import type { IpcAdapter } from "./types";

/**
 * 真 Tauri 适配器。
 *
 * 这是整个 src/ 里**唯一**允许 import @tauri-apps/api 的文件。
 * 别的文件都不许碰——一旦散落，mock 就拼不起来了。
 */
/**
 * 把本地绝对路径转成 webview 能加载的 URL（`asset://localhost/...`）。
 *
 * ## 为什么必须转
 *
 * webview 的安全策略不允许页面直接 `img.src = "/Users/x/a.png"` ——
 * 它会被当成 **http 相对路径**去请求 dev server ⇒ 404（浏览器里就是破图）。
 * Tauri 的方案是注册一个 `asset` 协议，`convertFileSrc` 负责拼这个 URL。
 *
 * ⚠️ 前提：`tauri.conf.json` 里 `app.security.assetProtocol.enable = true`
 * 且 `scope` 覆盖到该路径 —— 否则**照样 404**（静默失败，不报错）。
 *
 * ⚠️ 只有这个文件允许 import `@tauri-apps/api`（组件的硬约束）。
 */
export function tauriAssetUrl(path: string): string {
  if (!path) return "";
  // 已经是 URL / data URL 就别动
  if (/^(https?|data|asset|file):/i.test(path)) return path;
  return convertFileSrc(path);
}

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
