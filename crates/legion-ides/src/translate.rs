//! **上游类型 → legion 类型**的纯翻译。
//!
//! # 为什么单独一个模块
//!
//! 同一个转换（`Finish` → `ReplyFinish`）有两个消费者：
//!
//! - `host.rs` 的实时事件流（`AgentEvent::Done`）
//! - `chat_log_hook.rs` 的落库（`TurnCtx::last_finish`）
//!
//! 抄两份必然漂移 —— 一处改了另一处忘，症状是「实时说被截断、刷新就没了」。
//! 放在这里 ⇒ 物理上只有一份。
//!
//! # 铁律
//!
//! 这里是 `legion-ides`（适配层），所以**允许**认识 `ides_core` 和 `legion_core`。
//! `legion-core` 自己不认识 `ides_core` —— 那边的 `ReplyFinish` 只是纯类型，
//! 转换留在这一层（AGENTS.md 铁律 1 / 3：适配器只翻译，不决策）。

use legion_core::domain::chat::ReplyFinish;

/// 上游 `Finish` → [`ReplyFinish`]（**纯翻译，不做决策**）。
///
/// ## 为什么只认两种，其余全 `None`
///
/// - `Stop`（说完了）、`ToolCalls`（要去调工具，循环继续、还会再来一次）
///   ⇒ **对用户不可见**，不该产生任何提示。
/// - 上游将来加新变体 ⇒ 同样落到 `None`（**不认识就不说，不猜**）。
///
/// 判据：只有「**结构正常但内容异常**」才值得告诉用户 —— 那正是他会困惑的场景。
pub(crate) fn finish(f: Option<ides_core::Finish>) -> Option<ReplyFinish> {
    match f? {
        ides_core::Finish::Length => Some(ReplyFinish::Length),
        ides_core::Finish::ContentFilter => Some(ReplyFinish::ContentFilter),
        _ => None,
    }
}
