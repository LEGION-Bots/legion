//! ⭐ **偏好设置的 IPC 转发** —— 壳里只做「叫 core 干活 + 转出去」。
//!
//! 目前只有「回车发送方式」（`submitMode`）。业务在
//! `legion_core::preferences`（含 18 条测试）。
//!
//! ## 为什么单独一个命令对，而不是塞进 hotkeys
//!
//! 两个理由（都是语义上的，不是洁癖）：
//!
//! 1. **`submitMode` 不是键位** —— 四档里 `double-enter` 是「连点 Enter」的语义，
//!    没有对应的组合键。放进 hotkeys 表它就成了一个「没有键的键位」，自相矛盾。
//! 2. **读它的人不同** —— hotkeys 由全局派发器消费；submitMode 由
//!    `MarkdownInput` 内部消费。合成一条命令，两边都得接受自己不关心的字段。
//!
//! ⚠️ 同一处判断标准（跟 `hotkey_cmds` 一致）：**读失败返回 `None`，不抛前端**。
//! 设置读不到就用默认档位（`send`），比让输入框打不出字好得多。

use legion_core::paths::Roots;
use legion_core::preferences::{self, Preferences};

/// 数据根（`~/.legion`）—— 跟 MCP 配置同级。
fn data_root() -> std::path::PathBuf {
    Roots::detect().data().to_path_buf()
}

/// 读偏好设置。
///
/// `null` = 文件不存在 / 坏了 ⇒ 前端全用默认值。
#[tauri::command]
pub fn read_preferences() -> Option<Preferences> {
    match preferences::load(&data_root()) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[legion] 偏好设置读取失败，已回退到默认：{e}");
            None
        }
    }
}

/// 写偏好设置。
///
/// `false` = 没存住。⚠️ **前端不该因此报错** —— 内存里已经生效了。
///
/// ## ⚠️⚠️ 参数名叫 `prefs` 而不是 `prefs_value`（2026-11-10 修复）
///
/// `#[tauri::command]` 生成的 wrapper 带 `rename_all = "camelCase"`
/// ⇒ Rust 侧的 `prefs_value` 会期待前端传 **`prefsValue`**。
/// 而契约（`contract.ts`）和调用方传的是 **`prefs`** ⇒ key 对不上
/// ⇒ Tauri 报「missing required key」⇒ `submit-mode` 的 `set()` 里
/// `.catch(() => {})` 把它吞了。
///
/// ### 症状有多静
///
/// · 界面上勾选**立刻生效**（内存里改了）
/// · 但 `~/.legion/preferences.json` **根本没被创建过**（一次都没存成）
/// · 重开应用 ⇒ 又是默认档位 ⇒ 用户报「这玩意儿没有记忆能力」
///
/// ### 为什么快通道 / 单测都抓不到
///
/// mock adapter 的 `writePreferences: async ({ prefs }) => ...`
/// **跟着错的那一侧写的**（它只能对齐契约，看不到 Rust 签名）
/// ⇒ mock 与前端互相印证、一致地错，测试全绿。
///
/// ### 为什么改成单词而不是把前端改成 `prefsValue`
///
/// 单词没有大小写转换环节 ⇒ **这个坑从结构上不存在**。
/// 同一个文件里的 `write_hotkeys(bindings)` 就是先例（它一直是好的）。
#[tauri::command]
pub fn write_preferences(prefs: Preferences) -> bool {
    match preferences::save(&data_root(), &prefs) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("[legion] 偏好设置保存失败（本次生效，重启后会丢）：{e}");
            false
        }
    }
}
