//! **内置 server 注册表** —— 按名字查 transport。
//!
//! ## 这是干什么的
//!
//! `McpTransport::InProcess { builtin: "stopwatch" }` 里的那个名字，
//! 到这里来换成真的 transport。
//!
//! ## ⚠️ 判据：不认识的名字要**明确报错**，不能静默给个空的
//!
//! 静默给空 transport 的后果：`start()` 成功、`tools/list` 返回空、
//! agent 看到「这个 server 有 0 个工具」—— 看起来一切正常，**但什么都没接上**。
//! 这类「假绿灯」比直接报错难查十倍。
//!
//! ⇒ `transport_for` 返回 `Option`，`None` = 「我不认识这个名字」，
//! 由调用方决定怎么报。
//!
//! ## 加一个新内置 server 的步骤
//!
//! 1. 写 `builtin/<name>.rs`，提供 `pub fn transport() -> InProcessTransport`
//! 2. 在下面 `transport_for` 加一个 match 分支
//! 3. 在 `NAMES` 里加上名字（前端注册表要跟它对齐）
//! 4. 在工作台注册表里登记（原 `demo-servers.ts`，**2026-11-15 已拆掉**）
//!    ⚠️ 现在**没有任何内置 server 被注册**—— stopwatch 只活在测试里。
//!    真做工作台时要先定形态（内置 / 本地 / 云端 怎么区分、怎么管），再接线。
//!
//! ⚠️ 1 和 2 缺一个就是「起不来」；
//! 3 和 4 缺一个就是「没出现在界面上」—— **两种病，别混**。

pub mod stopwatch;

/// 全部内置 server 的名字。
///
/// ⚠️ 这份清单的用途是**让人能一眼看全**（排查「到底有哪些内置 server」）。
/// 真正决定能不能起来的是 `transport_for` 的 match —— 两边要保持一致。
pub const NAMES: &[&str] = &["stopwatch"];

/// 按名字造一个 transport。
///
/// ⚠️ 每次调用都造**新的** transport（= 新的一份 server 状态）。
/// 这是对的：一个 transport 实例就是一个 server 实例，状态跟着实例走。
pub fn transport_for(builtin: &str) -> Option<Box<dyn crate::mcp::transport::Transport>> {
    match builtin {
        "stopwatch" => Some(Box::new(stopwatch::transport())),
        // ⚠️ 返回 None = 「我不认识这个名字」，不要静默给个空的
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 注册表里每个名字都得真能造出来 —— 否则 `NAMES` 就是在骗人
    #[test]
    fn names_里每个都造得出来() {
        for name in NAMES {
            assert!(
                transport_for(name).is_some(),
                "NAMES 里有 {name}，但 transport_for 造不出来"
            );
        }
    }

    /// 不认识的名字要给 None，不能静默给个空的
    #[test]
    fn 不认识的名字返回_none() {
        assert!(transport_for("no-such-builtin").is_none());
        assert!(transport_for("").is_none());
    }

    /// `transport_for` 的 match 分支不能多过 `NAMES` —— 否则界面上看不见它
    #[test]
    fn 每个能造出来的都在_names_里() {
        // 这里靠手写候选列表守着：加分支忘了加 NAMES，这条会红
        let known = ["stopwatch"];
        for name in known {
            assert!(
                NAMES.contains(&name),
                "transport_for 认识 {name}，但 NAMES 里没有 —— 界面上会看不见它"
            );
        }
    }
}
