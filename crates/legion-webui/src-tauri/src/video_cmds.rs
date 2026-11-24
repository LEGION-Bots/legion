//! **视频元信息**（封面 / 标题）—— `video_meta` 命令（#719 第二刀）。
//!
//! ══════════════════════════════════════════════════════════════
//! 这个文件在做的事：**翻译**
//! ══════════════════════════════════════════════════════════════
//! AGENTS.md §3「壳归壳」：壳里**不写业务逻辑**。所以这里只有三件事：
//!
//! 1. 把 `(provider, id)` 递进 [`legion_core::video::fetch_meta`]；
//! 2. 把 `Result` 翻译成「给前端的错误串」；
//! 3. 把**阻塞**的 HTTP 调用挪出 IPC 线程（`spawn_blocking`）。
//!
//! 白名单、id 校验、URL 拼接、JSON 解析、http→https、域校验 ——
//! **全部在 core 里**，一行都不许搬到这儿。
//!
//! ══════════════════════════════════════════════════════════════
//! ⚠️ 为什么必须 `spawn_blocking`
//! ══════════════════════════════════════════════════════════════
//! `legion_core::video::fetch_meta` 走 `ureq`（**同步**阻塞客户端），
//! 一次最坏 8s。跑在 IPC 线程上就是**原地卡界面** —— 同
//! `clipboard_cmds::pick_files` / `file_cmds::save_text_file` 那条判据
//! （`main.rs:36` 写着：阻塞操作要 `spawn_blocking`，否则会卡住 IPC）。
//!
//! ══════════════════════════════════════════════════════════════
//! ⚠️ 错误串是**给人看的**，前端不拿它做分支
//! ══════════════════════════════════════════════════════════════
//! 返回 `Err(String)` 时前端只做一件事：**保持卡片原样**（没有封面标题）。
//! 不弹窗、不重试 —— 「视频没封面」不值得打断用户。
//!
//! ⚠️ 所以这里**不区分** `NotFound` / `Net` 给前端（虽然 core 里分了）：
//!    前端两种都缓存成「这条没有元信息」，那条判据在
//!    `lib/markdown/video-meta.ts` 的 Map 里，不需要跨边界传。
//!    真要区分的时候再把它升成结构化错误，**别现在猜需求**。

use legion_core::video::VideoMeta;

/// 查一条视频的封面 + 标题。
///
/// ## 参数
///
/// · `provider` —— `"bilibili"` / `"youtube"`。**其它值由 core 拒**（`Unsupported`）。
/// · `id` —— 站内 id（`BV…` / `av…` / YouTube 11 位）。
///
/// ## ⚠️ 为什么不是 `url` 参数
///
/// 收一个完整 URL 意味着「前端能指挥 Rust 去抓任意地址」（SSRF 的经典形态）。
/// 收 `provider + id` 则域名写死在 core 里 —— 前端最多指定「哪一条视频」，
/// 指定不了「去哪个服务器问」。
///
/// ## ⚠️ `id` 仍然不可信
///
/// 只收 id **不等于** id 安全：它会拼进 query（`?bvid=<id>`）。
/// 所以 core 必须**自己再校验一遍**格式 —— 见 `video.rs` 的 `is_bv_id` 等。
/// 这里的 `String` 原样往下递，不做任何清洗（清洗在边界那一侧，只有一处）。
#[tauri::command]
pub async fn video_meta(
    provider: String,
    id: String,
) -> Result<VideoMeta, String> {
    tauri::async_runtime::spawn_blocking(move || {
        legion_core::video::fetch_meta(&provider, &id).map_err(|e| e.to_string())
    })
    .await
    // 线程池 join 失败（panic / 取消）—— 跟「网络失败」不是一回事，
    // 但前端同样只做「保持原样」，所以合成一个错误串就够。
    .map_err(|e| format!("video_meta task failed: {e}"))?
}
