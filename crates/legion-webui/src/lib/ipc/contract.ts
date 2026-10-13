/**
 * IPC 契约（单一事实源）
 *
 * 这里定义「前端能调后端什么」——命令名、入参、返回。
 * 它是前端和后端之间唯一的接口约定：
 *   - 后端（Rust）实现同名命令
 *   - 前端只通过 ipc 适配层调用，不直接 invoke
 *   - mock 必须逐个实现（TS 会强制，见 mock-adapter.ts）
 *
 * 新增命令的代价 = 在这里加一条 + Rust 加一个 #[tauri::command] + mock 加一个假实现。
 * 三处不同步，编译期就会报错——这就是要的效果。
 */

export interface Commands {
  /** 骨架探针：验证 IPC 链路 */
  greet: {
    args: { name: string };
    result: string;
  };
}
