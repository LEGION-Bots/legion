//! **投给 agent 的一条输入** —— 「谁说的」是这层最要紧的信息。
//!
//! ## 为什么需要这个类型
//!
//! `ports::AgentHost::submit` 原来只收 `&str`，语义被**写死成「用户说的」**
//! （`legion-ides` 里面直接 `Input::user(message)`）。
//!
//! 但界面上有一些消息**不是用户打的字**：
//!
//! | 场景 | 谁说的 | 前端该怎么画 |
//! |---|---|---|
//! | 用户在输入框打字 → 发送 | 人 | 用户气泡 |
//! | 点「继续」（#276） | **人点的按钮，但没打这个字** | 不该画成用户气泡 |
//! | 记忆提炼完成 / 外部事件 | 引擎 | 不画 |
//!
//! ⇒ **「谁说的」必须能表达**，否则前端只能猜；猜错就是「聊天记录里多出一条
//! 用户没打过的用户气泡」。
//!
//! ## ⭐ 为什么不直接用 `ides_core::Input`
//!
//! 铁律（`AGENTS.md` §1.2 / 本 crate `Cargo.toml` 头部注释）：
//! **`cargo test -p legion-core` 必须能单跑**，不许认识 `ides_core`。
//!
//! 所以这里是 legion 自己的形状，由 `crates/legion-ides`（适配器）翻译成
//! `ides_core::Input`。**适配器只翻译，不决策。**
//!
//! ## ⚠️ 别在这儿加「更多角色」
//!
//! 上游 `ides_core::nc::Input` 目前只有两档（`User` / `System`）。
//! 我们这边**故意保持一致** —— 加第三档就等于在 legion 引入一个上游表达不了
//! 的东西，适配层会立刻变成「猜着翻译」。
//!
//! 真要加，先让上游加（那时这里是跟着翻译，不是发明）。

/// 一条要投给 agent 的输入。
///
/// ⚠️ **`User` 和 `System` 的区别不是「重要程度」，是「谁说的」** ——
/// 前端靠它决定画不画成用户气泡，agent 靠它判断该不该当成人类的新指令。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    /// **人说的** —— 用户在输入框里打的字。
    User(String),
    /// **界面/引擎替人插的** —— 不是用户输入的原文。
    ///
    /// 例：点「继续」发的那条、记忆提炼完成的通知、外部事件。
    ///
    /// ⚠️ 语义上它是「注入」而不是「对话」，所以**不该在聊天记录里长成
    /// 用户气泡**（上游 `ctx.rs` 的 `push_abort_notice` 就是这么用的，
    /// 注释原话：「前端靠 origin 决定不把它画成用户气泡」）。
    System(String),
}

impl Input {
    /// 人说的。
    pub fn user(text: impl Into<String>) -> Self {
        Self::User(text.into())
    }

    /// 界面 / 引擎插的。
    pub fn system(text: impl Into<String>) -> Self {
        Self::System(text.into())
    }

    /// 正文（不区分来源）。
    pub fn text(&self) -> &str {
        match self {
            Self::User(s) | Self::System(s) => s,
        }
    }

    /// 是不是人打的字。
    ///
    /// ⚠️ 别在别处写 `matches!(input, Input::User(..))` ——
    /// 将来加了变体会漏改。「谁说的」这个问题只在这个方法里回答。
    pub fn is_user(&self) -> bool {
        matches!(self, Self::User(_))
    }
}

/// `&str` / `String` 默认当「人说的」。
///
/// ⭐ 这条**只是为了向后兼容**：`submit(&h, "你好")` 这种老写法一行都不用改，
/// 语义仍然是「用户说的」（跟改造前完全一致，不是新行为）。
/// 要发注入消息必须显式写 `Input::system(..)` —— **歧义留给写的人，不留给猜的人**。
impl From<&str> for Input {
    fn from(s: &str) -> Self {
        Self::User(s.to_string())
    }
}

impl From<String> for Input {
    fn from(s: String) -> Self {
        Self::User(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_和_system_的文本一样但来源不同() {
        let u = Input::user("继续");
        let s = Input::system("继续");
        assert_eq!(u.text(), s.text(), "正文相同");
        assert_ne!(u, s, "但来源不同 ⇒ 不相等");
        assert!(u.is_user());
        assert!(!s.is_user());
    }

    #[test]
    fn 老写法_str_默认是用户说的() {
        let a: Input = "你好".into();
        assert_eq!(a, Input::User("你好".to_string()));
        assert!(a.is_user(), "向后兼容的关键：老调用点语义不变");
    }

    #[test]
    fn 老写法_string_默认也是用户说的() {
        let a: Input = String::from("你好").into();
        assert!(a.is_user());
        assert_eq!(a.text(), "你好");
    }

    #[test]
    fn 空文本是合法的() {
        // 上游不拦空串（要不要拒是调用方的事），这里只保证不 panic、不丢形状
        assert_eq!(Input::system("").text(), "");
        assert!(!Input::system("").is_user());
    }

    #[test]
    fn system_不会被误判成_user() {
        // 这条是回归防线：将来有人为了省事把 is_user 写成 `true` 或改成匹配别的，
        // 会红在这里。
        assert!(!Input::system("继续").is_user());
        assert!(!Input::system("记忆提炼完成").is_user());
        assert!(!Input::system("").is_user());
    }
}
