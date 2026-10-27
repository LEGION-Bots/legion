//! **聊天记录** —— 一轮对话的落盘形状（中立类型，**不依赖 ides-core**）。
//!
//! ## 为什么要有这一层
//!
//! `ides_core::Message` 是**上游的**对话形状。legion-core 不该认识它 ——
//! 判据（AGENTS.md）：**`cargo test -p legion-core` 能单跑**，不需要 ides-core。
//!
//! ⇒ 这里定义 legion 自己的形状，由 `crates/legion-ides`（适配器）
//! 写一个 `From<ides_core::Message>` 翻译过来。**适配器只翻译，不决策。**
//!
//! ## ⭐ 落盘原则：写的时候别做不可逆的决定（shi 2026-10-27）
//!
//! 判据来自 `ides-gnm` 的 `record_turn`：
//!
//! > 我第一版在写的时候 `render_turn` 成纯文本，过滤（剔 System / 截断工具结果）
//! > 在写的时候就做了，**不可逆** ⇒ 现在只做纯翻译，过滤留给读的时候。
//!
//! 所以这里**只存事实，不做裁剪**：
//!
//! | 存 | 理由 |
//! |---|---|
//! | `reasoning` | 现在哪儿都没存（gnm raw 没有这个字段）⇒ 不存就**永久没了** |
//! | `tool_calls` 全文 | 工具参数是排查依据，截断了就查不了了 |
//! | `elapsed_ms` | 折叠条要用；不存的话将来想做就得回头补数据 |
//!
//! ## ⚠️ `Option` 和「零值」是两件事
//!
//! - `elapsed_ms: None` = **不知道**（不是 0 毫秒）
//! - `reasoning: None` = **这轮没有思考**（不是空字符串）
//!
//! 判据（D14 同源）：**不可推导的字段宁可空着也不编**。
//! 存成 0 / 空串的话，读的人分不出「真的是 0」还是「没测到」——
//! 而这两者对排查的意义完全相反。
//!
//! ## ⭐ 为什么**不存 iter 号**
//!
//! 一个 iter = 一次 LLM 调用 = **一条 assistant 消息**。
//! `ides-core` 的既有测试钉死了这个对应关系：
//!
//! ```text
//! 2 个 iter → roles = [System, User, Assistant, Tool, Assistant]
//! ```
//!
//! ⇒ 第 N 条 assistant 消息就是 iter N，**从顺序直接推**，不用占字段。
//! 存了就是两份真相，还要对账。
//!
//! ⚠️ **例外**：失败 / 被中断的那次 iter 没有产出 assistant 消息，会「消失」。
//! 这个信息本来也从 `TurnCtx` 里拿不到（它没有 iter 概念），
//! 属于**已知缺口**，不是这里存少了。

use serde::{Deserialize, Serialize};

/// 消息角色。
///
/// ⚠️ 用 enum 而不是裸 `String`：值是**有限且已知**的。
/// （对比 `ides_gnm::RawMessage.role` 用 String —— 那是因为 raw 是**历史数据**，
/// 要能装下未来新增的角色而不改类型；这里是我们自己的表，可以收紧。）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatRole {
    System,
    User,
    Assistant,
    Tool,
}

impl ChatRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
        }
    }

    /// 从库里读回来。
    ///
    /// ⚠️ 不认识的字符串**报错而不是猜** —— 静默降级成某个角色会让历史
    /// 悄悄地变成错的，而且看不出来。
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "system" => Some(Self::System),
            "user" => Some(Self::User),
            "assistant" => Some(Self::Assistant),
            "tool" => Some(Self::Tool),
            _ => None,
        }
    }
}

/// 模型要求执行的一次工具调用。
///
/// 对应 `ides_core::ToolCall`，字段一一对应 —— **纯翻译，不加工**。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatToolCall {
    /// 调用 id —— 工具结果用它回填，模型靠它配对。
    pub id: String,
    pub name: String,
    /// 原始 JSON 参数（**不解析、不美化、不截断** —— 原文照存）。
    pub arguments: String,
}

/// 消息里的一个结构化片段（多模态）。
///
/// 对应 `ides_core::Part`，字段一一对应 —— **纯翻译**。
///
/// ## ⚠️ 为什么必须存（不能只存 `content`）
///
/// 上游 `Message` 有 `content`（文本视图）和 `parts`（结构化）**两个字段并存**：
///
/// ```text
/// parts 为空   → 发纯文本          ← 99% 的消息
/// parts 非空   → 发 Array(parts)   ← 带图的消息
/// ```
///
/// `content` 只是**文本视图**，图片在 `parts` 里。
/// 只存 `content` ⇒ **图片永久丢失**，而这是不可逆的
/// （判据：写的时候别做不可逆的决定）。
///
/// ⚠️ 代价：`Image.url` 可能是 `data:` base64，一条消息几 MB。
/// 存下来库会变大 —— 但**丢数据比库变大糟得多**，
/// 而且删历史是用户随时能做的动作（不可逆的那一头不在我们手里）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ChatPart {
    /// 一段文字（带图消息里文字也要作为数组元素发，所以有这个变体）
    Text { text: String },
    /// 一张图 —— URL 或 `data:` URL
    Image { url: String },
}

/// 落盘的一条消息。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatMessage {
    pub role: ChatRole,
    /// 文本视图（人读的 / 日志 / 提炼都用它）。
    pub content: String,
    /// 结构化片段（多模态）。空 = 纯文本消息。
    ///
    /// ⚠️ **非空时以它为准**（上游语义：两者不一致时 `parts` 赢）。
    #[serde(default)]
    pub parts: Vec<ChatPart>,
    /// 思维链（thinking mode）。
    ///
    /// ⚠️ **`None` = 这轮没有思考**，不是「有但没存」。
    /// 上游 `Message.reasoning` 是 `Option`，这里照搬。
    pub reasoning: Option<String>,
    /// 工具调用列表。空 = 没调工具（**空 vec 和 `None` 是一回事**，不用区分）。
    pub tool_calls: Vec<ChatToolCall>,
    /// 这条是哪个工具调用的结果（只有 `role = Tool` 有）。
    pub tool_call_id: Option<String>,
}

impl ChatMessage {
    /// 本轮用户说的话？
    pub fn is_user(&self) -> bool {
        self.role == ChatRole::User
    }

    /// 本轮模型的一次回复？—— **一条 = 一个 iter**（见模块文档）。
    pub fn is_assistant(&self) -> bool {
        self.role == ChatRole::Assistant
    }
}

/// 一轮对话是怎么结束的。
///
/// ⚠️ 只有三态，**没有 `Completed`** —— 正常结束就是没有异常，
/// 不需要一个专门的枚举值来表示「一切正常」。这是 `Option` 的语义：
/// `None` = 正常收尾。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatTurnEnd {
    /// 用户按了停止
    Aborted,
    /// 跑满了最大迭代次数
    MaxIterations,
    /// 出错了
    Failed,
}

impl ChatTurnEnd {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Aborted => "aborted",
            Self::MaxIterations => "max_iterations",
            Self::Failed => "failed",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "aborted" => Some(Self::Aborted),
            "max_iterations" => Some(Self::MaxIterations),
            "failed" => Some(Self::Failed),
            _ => None,
        }
    }
}

/// 一轮完整对话 —— **元数据 + 消息**。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatTurn {
    /// 唯一 id，形如 `{agent_id}#{turn_id}`（跟事件里的 `turn_id` 对齐）。
    pub id: String,
    pub agent_id: String,
    /// 开轮时间，**UTC 的 RFC3339**（`...Z`）—— 跟 todo 一致：存统一，显示时才转本地。
    pub started_at: String,
    /// 这一轮总耗时（毫秒）。
    ///
    /// ⚠️ `None` = **没测到**，不是 0。
    /// 从 `AgentEvent::Done { elapsed_ms }` 拿；拿不到就留空。
    pub elapsed_ms: Option<i64>,
    /// 异常收尾的原因。`None` = 正常结束。
    pub end_reason: Option<ChatTurnEnd>,
    /// 错误详情（`end_reason = Failed` 时有）。
    pub error: Option<String>,
    /// 本轮全部消息，**按发生顺序**。
    pub messages: Vec<ChatMessage>,
}

impl ChatTurn {
    /// 本轮用户说了什么（第一条 user 消息）。
    ///
    /// ⚠️ 取**第一条**：一个 turn 目前只有一条输入。
    /// 将来支持 iter 级中途插嘴时会有多条 —— 那时这个函数要重新想，
    /// 别默默变成「取最后一条」。
    pub fn first_user_input(&self) -> Option<&str> {
        self.messages
            .iter()
            .find(|m| m.is_user())
            .map(|m| m.content.as_str())
    }

    /// 推导出的 iter 数 = assistant 消息数。
    ///
    /// 见模块文档「为什么**不存** iter 号」。
    pub fn iter_count(&self) -> usize {
        self.messages.iter().filter(|m| m.is_assistant()).count()
    }
}

/// 分页列表用的一轮摘要 —— **不含消息正文**。
///
/// 判据：50 条一页翻历史，列表页不需要每条的工具输出全文。
/// 正文进详情才读。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatTurnBrief {
    pub id: String,
    /// ⭐ **翻页游标** —— 客户端下一页把它原样传回 `before_seq`。
    ///
    /// ⚠️ 为什么必须在 brief 里：没有它，客户端**构造不出下一页的请求**
    /// （第一次写这版就漏了，单测抓出来的）。
    ///
    /// 不用 `id` 当游标的理由：`id` 是 `{agent_id}#{turn_id}` 字符串，
    /// 排序要回表再查一次；`seq` 是全局单调整数，`WHERE seq < ?` 直接走索引。
    pub cursor: i64,
    pub agent_id: String,
    pub started_at: String,
    pub elapsed_ms: Option<i64>,
    pub end_reason: Option<ChatTurnEnd>,
    /// 用户输入的**摘要**（截断到 [`crate::chat_log::BRIEF_PREVIEW_CHARS`] 字符）。
    ///
    /// ⚠️ 这是**读的时候**才截的（写的时候存全文）——
    /// 跟 shi 的判据一致：过滤留给读。
    pub preview: String,
    /// 消息条数。
    pub message_count: usize,
}

/// 一次工具调用的**执行结果**（审计用）。
///
/// ⚠️ 三态 `ok`：`None` = 请求了但没拿到结果（崩了/被中断），
/// `Some(false)` = 跑了但失败，`Some(true)` = 成功。
///
/// **把 `None` 和 `Some(false)` 混起来就分不清「失败了」和「不知道」** ——
/// 而这两件事对审计的意义完全相反。
///
/// ## ⚠️⚠️ `ok = true` **不等于「业务操作成功」**
///
/// 上游的语义是 `ok: detail.is_none()`，而 `detail` 只在
/// **工具返回 `Err`** 或 **被中断** 时才有值 ——
/// 也就是说 **`ok` 回答的是「工具执行崩没崩」，不是「操作成没成」**。
///
/// 实例（2026-10-27 实测）：
///
/// ```text
/// read {"path":"does-not-exist.txt"}
///   → ok = true        （工具正常返回了，没崩）
///   → arguments 正常
///   → 但结果是 {"error":"not_found", ...}  ← 业务上失败
/// ```
///
/// 这是**上游有意为之**：工具把业务错误包成信封 `Ok(...)` 返回，
/// 让模型能看见错误并自己纠错；如果返回 `Err`，可能中断整轮。
///
/// ⇒ **审计界面想显示「操作失败」，不能只看 `ok`**，
/// 还要看 `result_size` 和结果内容（或者给工具加结构化错误码）。
/// 这条判据写在这里，是为了避免下一个看这张表的人被 `ok=true` 骗过去。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallRecord {
    pub agent_id: String,
    pub turn_id: String,
    pub call_id: String,
    /// 第几次迭代（1-based，事件给的）
    pub iter: u32,
    pub name: String,
    /// 原始 JSON 参数（**不解析** —— 每个工具形状不同，`read` 是 `$.path`、
    /// `bash` 是 `$.cmd`；要精确取自己写 `json_extract`）
    pub arguments: String,
    /// ⚠️ 三态，见上方说明
    pub ok: Option<bool>,
    pub elapsed_ms: Option<i64>,
    /// 短原因（超时 / 被中断 / 未知工具）
    pub detail: Option<String>,
    /// 结果多大（**只存大小**，全文在 `chat_message` 里）
    pub result_size: Option<i64>,
    /// sink 落盘时补记 —— 事件本身没有时间戳
    pub started_at: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_roundtrip() {
        for r in [
            ChatRole::System,
            ChatRole::User,
            ChatRole::Assistant,
            ChatRole::Tool,
        ] {
            assert_eq!(ChatRole::parse(r.as_str()), Some(r));
        }
    }

    #[test]
    fn unknown_role_is_rejected_not_guessed() {
        // 静默降级会让历史悄悄变错，而且看不出来 ⇒ 必须是 None
        assert_eq!(ChatRole::parse("hacker"), None);
        assert_eq!(ChatRole::parse(""), None);
    }

    #[test]
    fn iter_count_is_assistant_message_count() {
        let turn = ChatTurn {
            id: "t1#1".into(),
            agent_id: "t1".into(),
            started_at: "2026-10-27T12:00:00Z".into(),
            elapsed_ms: Some(1234),
            end_reason: None,
            error: None,
            messages: vec![
                ChatMessage {
                    role: ChatRole::User,
                    content: "改个 bug".into(),
                    parts: vec![],
                    reasoning: None,
                    tool_calls: vec![],
                    tool_call_id: None,
                },
                ChatMessage {
                    role: ChatRole::Assistant,
                    content: "我看看".into(),
                    parts: vec![],
                    reasoning: Some("要先读代码".into()),
                    tool_calls: vec![ChatToolCall {
                        id: "c1".into(),
                        name: "read".into(),
                        arguments: r#"{"path":"a.rs"}"#.into(),
                    }],
                    tool_call_id: None,
                },
                ChatMessage {
                    role: ChatRole::Tool,
                    content: "fn main() {}".into(),
                    parts: vec![],
                    reasoning: None,
                    tool_calls: vec![],
                    tool_call_id: Some("c1".into()),
                },
                ChatMessage {
                    role: ChatRole::Assistant,
                    content: "改好了".into(),
                    parts: vec![],
                    reasoning: None,
                    tool_calls: vec![],
                    tool_call_id: None,
                },
            ],
        };
        assert_eq!(turn.iter_count(), 2, "2 条 assistant = 2 个 iter");
        assert_eq!(turn.first_user_input(), Some("改个 bug"));
    }
}
