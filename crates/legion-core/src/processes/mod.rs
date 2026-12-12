//! **后台任务** —— 通用进程登记表（#495 阶段 ①）。
//!
//! ## 为什么这是一个「基建模块」而不是某个 tool 的私事
//!
//! 至少四类工具要起后台进程，它们都需要同一套东西：
//!
//! | 工具 | 状态 |
//! |---|---|
//! | `bash` | 第一个试点（阶段 ②③④） |
//! | `watchdog` | 规划中 |
//! | `cron` | 规划中 |
//! | `subagent` | 规划中 |
//!
//! 每个 tool 各写一遍 = 登记 / 回收 / 通知逻辑要维护 N 份，而且**每家都漏一样**
//! （漏 `wait` ⇒ 僵尸；漏退出清理 ⇒ 孤儿；漏通知 ⇒ agent 永远不知道跑完了）。
//!
//! ⇒ 放进 `legion-core` 做成独立模块，tool 只管「起进程 + 登记」，其余归这里。
//!
//! ## ⚠️ 不落库（2026-11-14 定案，见 #495 的评论）
//!
//! 曾经的设计是「内存表 + SQLite 落终态」。查完证据后**推翻**：
//!
//! 1. **进程的真值在内核手里** —— 重启后活着的进程必然全死，把「运行中」
//!    写进库，重启后那些记录**全是假的**，还得批量改成 `Lost`。
//! 2. **同类先例是纯内存的** —— [`crate::browser::registry`] 管的是同一类东西
//!    （我们 spawn 的活进程），零持久化；它处理重启靠扫平台，不靠读库。
//! 3. **「跑过什么」这个历史已经有了** —— `chat_tool_call` 表
//!    （[`crate::chat_log`]）记录每次工具调用，`legion_audit` 已经在查它。
//!    后台任务的调用本身就是一次工具调用 ⇒ 天然进表。
//! 4. **加表会引出一个必须回答的问题**：「重启后那些 `Running` 记录怎么办？」
//!    答案只能是全改成 `Lost` —— 那这张表的价值就只剩「我曾经跑过 X」，
//!    而那**正是审计的活**。
//!
//! ⇒ **内存表是唯一真相。不落库。**
//!
//! ## 分层（照 [`crate::browser`] 的形状）
//!
//! ```text
//! mod.rs        ← 语义层（门面）：register / list / output / stop / close_all
//! types.rs      ← 纯数据：ProcessKind / ProcessStatus / ProcessRow
//! registry.rs   ← 内存表：单一所有权 + 三层回收
//! ```
//!
//! ## 归属钉在 **agent** 上，不钉 turn
//!
//! 别家（Claude Code / DSH）的 owner 是**一次对话**（`sessionId`）。
//! legion 的 turn 是**同步阻塞**的，进程的生命周期**必然长过**发起它的那一轮
//! —— 按 turn 归属，turn 一结束这条记录就是孤儿。
//!
//! ⚠️ 这带出一个必须解决的洞：turn 结束了进程还在跑，退出通知往哪送？
//! 答案见 [`crate::ports::ProcessNotifier`]。
//!
//! ## ⚠️ 阶段 ① 的范围（本模块现在**没有消费者**）
//!
//! 本阶段只立骨架 + 类型 + 表 + port。`bash` 在阶段 ② 才接进来。
//!
//! 判据：**基建和第一个消费者分开验**。否则 bash 一接上出问题，
//! 分不清是表错了还是 bash 接错了。

pub mod notify;
pub mod output;
pub mod registry;
pub mod types;
/// ⭐ 条件轮询看门狗（issue #221）—— agent 会话内主动 watch，独立 registry。
///
/// ⚠️ 不复用 `process_output`（那是读了就清的流），watchdog 每拍是覆盖式快照。
pub mod watchdog;

/// ⚠️ **后台进程测试的全局串行锁**。
///
/// 这张表是**进程内全局**的 —— 并行跑的测试会互相清空 / 互相看见，
/// 症状是「单跑绿、全量红」（我第一次跑就撞上了：`count_only_counts_live_processes`
/// 期望 1，实际 5，因为另外 4 个用例也在往表里塞）。
///
/// 做法照 [`crate::browser::TEST_SERIAL`] —— 同一个问题，同一个解法。
///
/// ⚠️ 它必须和 [`browser::TEST_SERIAL`](crate::browser::TEST_SERIAL) **不是同一把**：
/// 两者管的是两张不同的表。共用一把会让浏览器测试和进程测试排队，
/// 白等几十秒而没有任何收益。
#[cfg(test)]
pub(crate) static TEST_SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod registry_tests;

pub use notify::set_notifier;
pub use output::{OutputSnapshot, PendingChunk, TailSnapshot};
pub use registry::{
    close_all, count, expect_drains, get, list, list_live, mark_drain_finished, push_output,
    register, snapshot_output, stop, sweep_finished, sweep_stalled, tail, take_output, Finished,
    LiveProcess, ProcessMeta, Stalled, TakenOutput,
};
pub use types::{ProcessId, ProcessKind, ProcessRow, ProcessStatus};
