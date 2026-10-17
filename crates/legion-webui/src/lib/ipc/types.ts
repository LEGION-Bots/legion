import type { Commands, Events } from "./contract";

export type CommandName = keyof Commands;
export type CommandArgs<K extends CommandName> = Commands[K]["args"];
export type CommandResult<K extends CommandName> = Commands[K]["result"];

export type EventName = keyof Events;
export type EventPayload<K extends EventName> = Events[K];

/** 取消订阅句柄 */
export type UnlistenFn = () => void;

/**
 * IPC 适配器：前端与后端之间的唯一出口。
 *
 * 两条通道：
 *   - call()   —— 请求-响应（前端发起）
 *   - listen() —— 事件流（后端主动推）
 *
 * 三种实现：tauri-adapter（真 IPC）/ mock-adapter（快通道假数据）/
 * http-adapter（**外部浏览器 viewer** —— 没有 Tauri runtime，用 fetch）。
 * 组件只认这个接口，永远不 import @tauri-apps/api。
 */
export interface IpcAdapter {
  /** 当前适配器模式，供 UI 显示 / 测试断言 */
  readonly mode: "tauri" | "mock" | "http";

  /** 请求-响应 */
  call<K extends CommandName>(
    cmd: K,
    args: CommandArgs<K>,
  ): Promise<CommandResult<K>>;

  /** 订阅事件流；返回取消订阅句柄 */
  listen<K extends EventName>(
    event: K,
    handler: (payload: EventPayload<K>) => void,
  ): Promise<UnlistenFn>;
}
