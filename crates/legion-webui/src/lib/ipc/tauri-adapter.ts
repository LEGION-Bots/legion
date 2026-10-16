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
    call: (cmd, args) =>
      invoke(toSnake(cmd as string), args as Record<string, unknown>) as Promise<never>,
    listen: (event, handler) =>
      listen(event as string, (e) => handler(e.payload as never)),
  };
}
