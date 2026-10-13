import type { Commands } from "./contract";

export type CommandName = keyof Commands;
export type CommandArgs<K extends CommandName> = Commands[K]["args"];
export type CommandResult<K extends CommandName> = Commands[K]["result"];

/**
 * IPC 适配器：前端与后端之间的唯一出口。
 *
 * 两种实现：
 *   - tauri-adapter：真 Tauri 环境，转成 invoke()
 *   - mock-adapter：纯浏览器环境，返回假数据
 *
 * 组件只认这个接口，永远不 import @tauri-apps/api。
 * 这条约束是「浏览器里能开发 UI」的全部前提。
 */
export interface IpcAdapter {
  /** 当前适配器运行模式，供 UI 显示 / 测试断言 */
  readonly mode: "tauri" | "mock";
  call<K extends CommandName>(
    cmd: K,
    args: CommandArgs<K>,
  ): Promise<CommandResult<K>>;
}
