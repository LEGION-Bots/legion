import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { toSnake, toSnakeArgs } from "./naming";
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
     * ⚠️ **命令名和参数名都要转**（2026-10-18 慢通道实测）：
     * Tauri 2 两样都不转。漏了参数名 ⇒ 必需参数"缺失"，命令直接报错，
     * 而快通道（mock）完全看不出来。
     */
    call: (cmd, args) =>
      invoke(
        toSnake(cmd as string),
        toSnakeArgs(args as Record<string, unknown>),
      ) as Promise<never>,
    listen: (event, handler) =>
      listen(event as string, (e) => handler(e.payload as never)),
  };
}
