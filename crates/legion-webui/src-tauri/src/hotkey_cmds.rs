//! ⭐ **快捷键配置的 IPC 转发** —— 壳里只做「叫 core 干活 + 转出去」。
//!
//! ## 铁律回顾（AGENTS.md §3）
//!
//! > `src-tauri/` **只放窗口 + IPC 转发**。业务逻辑一律不进壳。
//!
//! 所以这个文件里**一行业务判断都没有**：
//! 「存哪个文件」「稀疏还是全量」「坏了怎么办」全在
//! `legion_core::hotkeys`（且已单测）。
//!
//! ## 唯一的判断（且是**格式**判断，不是业务判断）
//!
//! 读失败 → 返回 `None` 而不是把错误抛给前端。
//!
//! 判据：**快捷键全废也比应用起不来好**。用户在设置里看到「键位都没了」
//! 至少还能用；应用崩了就什么都没了。
//! （真正的错误信息由 core 的 `tracing` 记下来，出问题时能查。）

use legion_core::hotkeys::{self, Bindings};
use legion_core::paths::Roots;

/// 数据根（`~/.legion`）—— 跟 MCP 配置同级。
fn data_root() -> std::path::PathBuf {
    Roots::detect().data().to_path_buf()
}

/// 读快捷键配置。
///
/// `null` = 用户从没改过 / 文件坏了 ⇒ 前端用默认值。
#[tauri::command]
pub fn read_hotkeys() -> Option<Bindings> {
    match hotkeys::load(&data_root()) {
        Ok(v) => v,
        Err(e) => {
            // ⚠️ 打日志而不是抛错 —— 让「坏在哪」可查，但不打断用户
            // （壳里没有 `tracing` 依赖，用 `eprintln!` —— 同 main.rs:812 的惯例）
            eprintln!("[legion] 快捷键配置读取失败，已回退到默认键位：{e}");
            None
        }
    }
}

/// 写快捷键配置。
///
/// `false` = 没存住。⚠️ **前端不该因此报错** —— 内存里已经生效了，
/// 用户这次操作是成功的；存不住是下次启动会丢。
#[tauri::command]
pub fn write_hotkeys(bindings: Bindings) -> bool {
    match hotkeys::save(&data_root(), &bindings) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[legion] 快捷键配置保存失败（本次生效，重启后会丢）：{e}");
            false
        }
    }
}
