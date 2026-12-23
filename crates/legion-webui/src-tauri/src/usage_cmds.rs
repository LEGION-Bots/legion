//! 侧栏底部用量摘要的 IPC（今日 token / 今日估算费用）。
//!
//! ## 数据从哪来
//!
//! `legion_core::local_server::usage_ledger` —— router 旁路账本（含 refine），
//! 价表现算（不把价格写进记录）。逻辑全在 core，这里只做「读一次快照」+ 时间戳。
//!
//! ⚠️ 壳不自己拼公式、不读 jsonl 文件 —— 只转发。跟 `get_account` 同一条纪律
//! （界面和 agent 走同一个函数）。
//!
//! ⚠️ 账本还没初始化（`local_server::init` 之前）⇒ 如实报错，前端显示 `—`（不填 0）。

use legion_core::local_server::usage_ledger;

/// 读一次用量总览（本地日今日 token + **今日**估算 USD）。
///
/// 不发网络；只读内存里的当日汇总 + 当前价表。
#[tauri::command]
pub fn get_usage_stats() -> Result<usage_ledger::UsageStats, String> {
    let ledger = usage_ledger::global()
        .ok_or_else(|| "用量账本还没初始化（local_server 还没启动）".to_string())?;
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    Ok(ledger.stats(now_ms))
}
