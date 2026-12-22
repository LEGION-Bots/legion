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
//! ## ⚠️ `tool_calls` 要分清两层
//!
//! - **内存里**（本文件这个类型）：`id` + `name` + `arguments` 全都有
//! - **落盘**（`chat_message.tool_calls`，v7 起）：只存 `id` + `name`
//!
//! `arguments` 和 `chat_tool_call.arguments` 是**同一份数据**（按 `call_id` join
//! 真库实测 33,841 条逐字节相同），存两遍是 24.8 MB 的纯副本。读的时候由
//! `chat_log::TOOL_CALLS_EXPR` join 回来 —— **消费方看不到差别**。
//!
//! ⇒ 「存全文」这个承诺说的是**读得到全文**，不是「同一份字节存两处」。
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

/// **这条消息是人说的，还是引擎/agent 自己塞进来的？**
///
/// ## 为什么需要它（2026-11-01，ides-core#18）
///
/// `ChatRole::User` **不够**。引擎注入的告知（`ABORT_NOTICE`）在协议上
/// 必须是 `role: user`（LLM 只认 user 能接收运行时输入），但它**不是人说的**。
///
/// 只靠 role 的后果，实测过：聊天记录里出现一个蓝色用户气泡，内容是
///
/// ```text
/// [IMPORTANT] 用户打断了你。上面如果有工具调用，那些调用被取消了……
/// ```
///
/// **它在冒充用户说话。** 用户看到自己没打过的一大段字。
///
/// ## ⚠️ 为什么不能靠 `starts_with("[IMPORTANT]")` 判断
///
/// 那是「用字符串编码类型」：
///
/// | | 文本匹配 | `origin` |
/// |---|---|---|
/// | 上游文案改了 | **静默失效** | 无影响 |
/// | 新增一种注入消息 | 再加一条硬编码 | 天生带 `Injected` |
/// | 用户手打 `[IMPORTANT]` 开头 | **被误伤** | 正确保留 |
///
/// 上游 `ides_core::Origin` 是**二值**的，这里照搬 —— 判据只有一条
/// 「这句话是不是人说的」。更细的来源名（微信 / 输入框 / CI）是**另一层**，
/// 将来加字段，别混进这个枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatOrigin {
    /// 人说的（输入框 / 将来的 IM channel 投递）
    User,
    /// **不是人说的**：引擎注入的告知、系统通知、agent 自己塞的工具回流
    Injected,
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
    /// **谁说的** —— 跟 `role` 严格分开（2026-11-01，ides-core#18）。
    ///
    /// | | 是什么 | 谁用 |
    /// |---|---|---|
    /// | `role` | 给模型的**协议字段** | 模型只看它（注入必须 `role: user`，不然 400） |
    /// | `origin` | 给人的**事实字段** | 前端气泡 / 落盘决策 |
    ///
    /// `Option` 而不是直接给值 —— **`None` = 不知道**（老数据没存过这个字段）。
    ///
    /// ⚠️⚠️ **老数据必须是 `None`，不能默认成某个值**：
    /// - 默认 `Injected` ⇒ 所有历史用户消息在界面上消失（灾难）
    /// - 默认 `User` ⇒ 那 4 条 `[IMPORTANT]` 继续冒充用户（不变差，但也没修好）
    ///
    /// 所以：`None` 如实表示「不知道」，由**消费方**决定怎么兜。
    /// 前端目前按 `User` 兜（保持现状不倒退），等一次性数据清洗后再收紧。
    #[serde(default)]
    pub origin: Option<ChatOrigin>,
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

/// **模型的最后一次回复**是怎么停的 —— 跟 [`ChatTurnEnd`] 是**两个维度**。
///
/// | | 回答什么 | 粒度 |
/// |---|---|---|
/// | [`ChatTurnEnd`] | **这一轮**为什么结束（ReAct 循环层） | 一轮 1 个 |
/// | `ReplyFinish` | **最后一次 LLM 调用**为什么停 | 一轮可 N 次，只留最后一次 |
///
/// ## ⚠️ 为什么不做成 `ChatTurnEnd` 的两档（2026-11-09 定）
///
/// 曾经想图省事往 `ChatTurnEnd` 里加 `Length` / `ContentFilter`，**不行**：
///
/// 1. **语义污染** —— 「跑满迭代」和「回复被截断」能同时成立。压成一个枚举值
///    就只能二选一，把另一个事实丢掉。
/// 2. **那个组合是有因果关系的**（实测链路）：模型被 `length` 截断时 `tool_calls`
///    可能非空（`id`/`name` 收到、`arguments` 半截）⇒ 循环继续 ⇒ 反复撞上限
///    ⇒ 最终 `ChatTurnEnd = MaxIterations`。用户看到「跑满迭代」，
///    真正原因（token 不够）却被盖掉了。
///
/// 所以两个事实**分开存**，展示时按优先级合并（见前端 `reasonText`）。
///
/// ## 只有两档，没有 `Stop` / `ToolCalls`
///
/// 那两种是**正常**的：`Stop` = 说完了，`ToolCalls` = 要去调工具（循环继续，
/// 还会再来一次）。它们不产生任何用户可见的提示，跟 `None` 同义。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyFinish {
    /// 撞到**上游的长度上限** —— 回复被截断了。
    ///
    /// ⚠️ 只说明「这一次产出到底了」，**不说明为什么**：可能是 `max_tokens`
    /// 设小了，也可能是输入侧已经把窗口吃满（工具结果太大 / 历史太长），
    /// 留给输出的空间本来就没了。**别在文案里替它归因** —— 信息在谁手上，
    /// 决定就归谁。
    Length,
    /// 被**内容策略**拦截（上游 `content_filter`）。
    ContentFilter,
}

impl ReplyFinish {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Length => "length",
            Self::ContentFilter => "content_filter",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "length" => Some(Self::Length),
            "content_filter" => Some(Self::ContentFilter),
            _ => None,
        }
    }
}

// ⚠️ 上游 `Finish` → `ReplyFinish` 的转换**不在这里** —— `legion-core` 不依赖
//    `ides_core`（AGENTS.md 铁律 1：core 定类型 + port trait，实现层负责翻译）。
//    转换在 `legion-ides` 的适配层。

/// 从一条 assistant 消息里取**结论段**（纯函数，好单测）。
///
/// # 规则
///
/// 按 `\n\n`（空行）切段，取**最后一个非空段**。
///
/// # 为什么是「最后一段」而不是「前 200 字」
///
/// agent 回复**开头通常是清嗓子**：
///
/// ```text
/// 好的，我来看看那个文件。
///                    ← 空行
/// 读完了，问题是 xxx。修法是 yyy。
/// ```
///
/// 前 200 字大概率全是铺垫，**信息密度最低**。结论在最后。
///
/// # ⚠️ 这个规则会失准
///
/// 如果最后一段是「还有什么需要我做的吗？」这种收尾客套，它就不是结论。
/// 但这是**内容质量**问题，不是架构问题：
///
/// - 先按简单规则取，**能解释**
/// - 实测不好再调（比如「取最后一个 > 40 字的段」）
///
/// **宁可规则简单，也不要一上来就上 LLM** —— 那会让这个查询变得有成本。
pub fn conclusion_of(text: &str) -> Option<String> {
    let all: Vec<&str> = text
        .split("\n\n")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    // ⭐ 从后往前找第一个「够长」的段 —— 跳过「晚点见。」这类收尾客套
    for p in all.iter().rev() {
        if p.chars().count() >= CONCL_MIN_CHARS {
            return Some((*p).to_owned());
        }
    }

    // 全都短（比如整条回复就一句「好的」）⇒ 取最后一个，别返回 None
    all.last().map(|s| (*s).to_owned())
}

/// 「够长」的阈值 —— 用来跳过收尾客套。
///
/// # ⚠️ 这个数字有实测依据，不是拍脑袋
///
/// 2026-10-28 在真库（t1，15 轮）上跑，**第一条就撞上失准**：
///
/// ```text
/// 段1: "收尾确认：无残留进程、无 tmp 文件…"   （约 55 字）
/// 段2: "我会把今天这两条写进交接卡片…"       （约 60 字）← 这才是结论
/// 段3: "晚点见。"                          （4 字）   ← 只取最后一段就取到这个
/// ```
///
/// ⇒ 「取最后一段」在真实对话上**不成立**：人结束前会说再见。
///
/// 取 20：能跳过「晚点见。」（4）、「还有什么需要吗？」（8）、「好了。」（3），
/// 又不会跳过「所以没什么神秘的，就是：知道自己会忘，所以写下来。」（30）。
///
/// ⚠️ 它仍然是个**魔法数**。真跑一段时间如果还不够准，
/// 就换成「取最后一个以句号结尾的段」之类的结构性判据 ——
/// 但**别上 LLM**，那会把一个免费查询变成有成本的。
pub const CONCL_MIN_CHARS: usize = 20;

/// 一轮完整对话 —— **元数据 + 消息**。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    /// **最后一次**模型回复是怎么停的（只有「被截断 / 被拦截」才有值）。
    ///
    /// ⚠️ 跟 `end_reason` **不是二选一**，两个可以同时有值 —— 见 [`ReplyFinish`]。
    /// 落库两列都存，展示层按优先级合并。
    pub last_finish: Option<ReplyFinish>,
    /// 错误详情（`end_reason = Failed` 时有）。
    pub error: Option<String>,
    /// ⭐ 本轮 token 用量 + 估算费用（#1593）—— turn 级，跟 `elapsed_ms` 同层。
    ///
    /// ⚠️ `None` = 没采到（老数据 / 那一轮没走 router）⇒ 展示层不画，不编 0。
    /// 来源：router 旁路账本（`usage_ledger::summarize`），落库为 JSON 列 `usage_json`。
    pub usage: Option<crate::local_server::usage_ledger::TurnUsage>,
    /// 本轮全部消息，**按发生顺序**。
    pub messages: Vec<ChatMessage>,
    /// 本轮在库里的自增序号 —— **翻页游标**（「比这个 seq 更老」= `cursor`）。
    ///
    /// ## ⚠️⚠️ 为什么加在 domain 里（2026-11-08 真 bug）
    ///
    /// 原来 `ChatTurn` 没有它，于是 IPC 层的 `TurnDto.cursor` 只能**写死 0**
    /// （注释还写着「详情读回来时没有游标概念，填 0 表示不适用」）。
    ///
    /// 可 `TurnDto` **既给列表用、又给详情用** —— 列表那条路要靠 `cursor` 翻页。
    /// 前端拿到的 `oldestCursor` 全是 0 ⇒ 传 `beforeSeq=0` ⇒
    /// 后端查 `WHERE seq < 0` ⇒ **必然空** ⇒ 前端判定「没有更老了」
    /// ⇒ 滚到顶永远不加载（`hasOlder` 被设成 false 后再也不回来）。
    ///
    /// `None` = 这次读不涉及游标（刚写入 / 详情单查）。
    pub seq: Option<i64>,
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

/// 聊天记录的查询参数 —— 照 `ToolCallQuery` 的形状（`docs/tool-design.md` §9.2）。
///
/// | 维度 | 字段 |
/// |---|---|
/// | 关键字 | [`Self::q`]（搜 `chat_message.content`，**子串匹配不是语义搜索**） |
/// | 时间范围 | [`Self::from`] / [`Self::to`]（ISO 8601，**闭区间**） |
/// | 切片 | [`Self::limit`] / [`Self::cursor`]（**seq**，不是 offset） |
#[derive(Debug, Clone, Default)]
pub struct TurnQuery {
    /// 关键字：**子串**匹配这一轮里**任意一条消息**的内容。
    ///
    /// ⚠️ 不是只搜用户问题 —— 也搜 agent 回复和工具输出。
    /// 但 50 轮一页的列表页，用户主要靠它找「我说过那句话的那一轮」。
    pub q: Option<String>,
    /// 时间下界（含），ISO 8601，如 `2026-10-28T00:00:00Z`
    pub from: Option<String>,
    /// 时间上界（含）
    pub to: Option<String>,
    pub limit: Option<usize>,
    /// 游标：上一页最后一轮的 `cursor`
    pub cursor: Option<i64>,
}

/// 分页列表用的一轮摘要 —— **不含消息正文**。
///
/// 判据：50 条一页翻历史，列表页不需要每条的工具输出全文。
/// 正文进详情才读。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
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
    /// 最后一次模型回复怎么停的（见 [`ReplyFinish`]）。
    pub last_finish: Option<ReplyFinish>,
    /// 用户输入的**全文**（这一轮的第一条 user 消息）。
    ///
    /// ⚠️⚠️ **不截断**（2026-10-28 改）。
    ///
    /// 原来这里 `truncate_chars(…, 50)`，注释还写着「读的时候才截」——
    /// 但「读的时候截」跟「存的时候截」对**上层**是一样的：都拿不到全文。
    /// 而且**截多少字取决于窗口宽度和字号**，后端算不出来。
    ///
    /// ⇒ **存全文、传全文、让 CSS 截**（`text-overflow: ellipsis`）。
    /// 显示不下时浏览器自己画省略号，拉宽窗口自动多显示，**复制出来还是全文**。
    ///
    /// 防呆上限另说（防止某轮 10MB 把 IPC 塞爆），那是 Rust 的活，
    /// 而且**超了必须标记**（`truncated: true`），不能静默。
    pub first_user: String,
    /// ⭐ **agent 这一轮最后说了什么**（结论段全文）。
    ///
    /// 取法：最后一条 `assistant` 消息，按 `\n\n` 切段，取**最后一个非空段**。
    ///
    /// ⚠️ 会失准：如果 agent 最后一句是「还有什么需要吗？」这种收尾客套，
    /// 那「最后一段」就不是结论。这是**内容质量**问题，不是架构问题 ——
    /// 先按规则取，实测不好再调（比如「取最后一个 > 40 字的段」）。
    /// **宁可规则简单能解释，也不要一上来就上 LLM。**
    ///
    /// `None` = 这一轮没有 assistant 消息（中断了 / 还在跑）。
    pub last_reply: Option<String>,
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
// ⚠️ camelCase —— 和 `legion_audit` 的其它返回（`argsPreview` / `nextCursor`）保持一致。
//    混用 snake/camel 是**真实的坑**：第一版 `next_cursor` 手动写成 `nextCursor`，
//    而 `status.has_more` 还是 serde 默认的 snake_case ⇒ 同一个 JSON 里两种风格。
#[serde(rename_all = "camelCase")]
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

/// 一条调用 **+ 它的结果正文**（详情抽屉用）。
///
/// ## ⚠️ 为什么不往 [`ToolCallRecord`] 上加 `result`
///
/// `ToolCallRecord` 是 agent 侧 `legion_audit_detail` 的返回形状。
/// 而 `docs/tool-design.md` §9.5 定死了：**详情 tool 只给参数全文，不含结果正文**
/// —— 结果正文走 `legion_audit_dump` 调档（一天一档、只回路径）。
/// 实测一天的结果正文 1.37 MB，塞进任何单次返回就是把 agent 上下文抽干。
///
/// ⇒ 结果正文单独一个形状，**只有界面（IPC）用**。同一个数据，两种投影（A4）。
pub struct ToolCallWithResult {
    pub call: ToolCallRecord,
    /// `chat_message.content` 原样。`None` 时要看 [`Self::turn_ended`] 才知道为什么
    pub result: Option<String>,
    /// 这一轮收尾了没（`chat_turn` 行存在 = 已 TurnEnd）。
    ///
    /// ⚠️ **这是「结果没了」和「结果还没写」的唯一分界线**。
    /// `chat_message` 是 **TurnEnd 才写**的 —— 轮次还在跑时，已跑完的工具调用
    /// 天然是「`ok` 有值、正文不在」。把这种说成「内容没有落库」就是撒谎。
    ///
    /// ⚠️⚠️ 判据是 **turn 行在不在**，不是 `end_reason`（正常完成也落 NULL）。
    pub turn_ended: bool,
}

// ─────────────── 工具审计：查询形状（docs/tool-design.md §9）───────────────

/// 「结果如何」的三态筛选。
///
/// ⚠️⚠️ **不是布尔**（§9.2：不许布尔谓词）。理由：`ok` 本来就是三态，
/// `only_failed: true` 会把「失败（`0`）」和「没结果（`NULL`）」混成一堆，
/// 而这两者对审计的意义**完全相反** —— 一个是「跑了但错」，一个是「不知道跑没跑」。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OkFilter {
    /// `ok = 1` 跑了且成功
    Succeeded,
    /// `ok = 0` 跑了但失败
    Failed,
    /// `ok IS NULL` 请求了**没收到结果**（崩了 / 被中断 / 还在跑）
    Pending,
}

impl OkFilter {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "succeeded" => Some(Self::Succeeded),
            "failed" => Some(Self::Failed),
            "pending" => Some(Self::Pending),
            _ => None,
        }
    }
}

/// 列表查询参数 —— 严格照 `docs/tool-design.md` §9.2 的四个固定维度。
///
/// | 维度 | 字段 |
/// |---|---|
/// | ① 关键字 | [`Self::q`]（搜 `name` / `arguments` / `detail`，**子串匹配不是语义搜索**） |
/// | ② 时间范围 | [`Self::from`] / [`Self::to`]（ISO 8601，**闭区间**，字符串比较） |
/// | ③ 切片 | [`Self::limit`] / [`Self::cursor`] |
/// | ④ 资源枚举 | [`Self::name`] / [`Self::ok`] |
#[derive(Debug, Clone, Default)]
pub struct ToolCallQuery {
    /// 只看某个工具（精确匹配）
    pub name: Option<String>,
    /// 三态筛选
    pub ok: Option<OkFilter>,
    /// 关键字：**子串**匹配 `name` / `arguments` / `detail`。
    /// ⚠️ 不是语义搜索 —— 搜「文件」找不到「path」，搜近义词找不到。
    pub q: Option<String>,
    /// 时间下界（含），ISO 8601，如 `2026-10-27T00:00:00Z`
    pub from: Option<String>,
    /// 时间上界（含）
    pub to: Option<String>,
    /// 要几条（超上限会被 clamp，`status` 里会如实报）
    pub limit: Option<usize>,
    /// 游标：上一页最后一条的 `seq`。**不是 offset** —— 流水一直在新增，
    /// offset 会在翻页期间整体漂移，导致重复读/漏读且不报错。
    pub cursor: Option<i64>,
}

/// 列表里的一条 —— **瘦**：够你认出「是这一条」，够点进详情。
///
/// ⚠️ `arguments` 的全文**不在这里**（那是详情的活）。这里只给摘要 + 大小，
/// 且**明确标出「这是摘要」** —— 不静默截断（§9.5）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallBrief {
    /// 游标锚点（单调递增，拿它当下一页的 `cursor`）
    pub seq: i64,
    /// 这条流水**属于谁**（不是「谁在查」）。
    ///
    /// ⚠️ 2026-11-25 加（#950）：`legion_audit` 支持 `scope: "all"` 之后，
    /// 一页里会混着多个 agent 的流水。没有这个字段，agent 会把别人删的
    /// 东西写进「我干过什么」的叙事里。
    ///
    /// `scope: "self"`（默认）下它就是调用者自己 —— 一样给，别让调用方
    /// 靠「只有 all 才有」去推。
    pub agent_id: String,
    pub turn_id: String,
    pub call_id: String,
    pub iter: u32,
    pub name: String,
    pub ok: Option<bool>,
    /// 短原因（超时 / 被中断 / 未知工具）
    pub detail: Option<String>,
    pub elapsed_ms: Option<i64>,
    pub result_size: Option<i64>,
    pub started_at: String,
    /// ⚠️ **摘要**（前若干字符），全文用 `get_tool_call` 按 id 查
    pub args_preview: String,
    /// `arguments` 的**原始字节数** —— 让你知道摘要丢了多少
    pub args_size: usize,
}

/// 列表的态势（§9.6：三个数，`scanned` 是关键）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditStatus {
    /// 命中条件的一共多少条（**不是**本页条数）
    pub matched: i64,
    /// 不带任何筛选的总数
    ///
    /// ⭐ 只给 `matched` 的话，agent 分不出「真的只有 12 条」还是
    /// 「筛条件太窄了」—— 那是「她不知道她不知道」那个病。
    ///
    /// ⚠️ 跟 `matched` 一样，它的分母随 scope 变：只看自己时是**这个 agent**
    /// 的总数，跨 agent（`All`）时是**全库**总数。见 [`ToolCallScope`]。
    pub scanned: i64,
    /// 本页几条
    pub returned: usize,
    /// 后面还有没有
    pub has_more: bool,
    /// 你请求的 limit（`None` = 你没指定）
    pub limit_requested: Option<usize>,
    /// 实际生效的 limit
    pub limit_applied: usize,
}

impl AuditStatus {
    /// limit 被 clamp 了吗？（被夹了必须在 description/返回里说清，不许静默）
    pub fn limit_clamped(&self) -> bool {
        self.limit_requested
            .is_some_and(|n| n != self.limit_applied)
    }
}

/// 一页结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallPage {
    pub items: Vec<ToolCallBrief>,
    pub status: AuditStatus,
    /// 下一页的游标（`has_more == false` 时是 `None`）
    pub next_cursor: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    // ─────────── 结论段（2026-10-28，有真数据依据）───────────

    /// ⚠️⚠️ 这条规则的**来由就是真数据翻车**：
    ///
    /// 真库里第一条的 assistant 回复是：
    ///   「收尾确认：…」/「我会把今天这两条写进交接卡片…」/「晚点见。」
    /// 只取最后一段 ⇒ 取到「晚点见。」—— 那不是结论。
    #[test]
    fn conclusion_skips_short_closing_pleasantry() {
        let text = "收尾确认：无残留进程、无 tmp 文件、工作区干净。\n\n\
                    我会把今天这两条写进交接卡片：audit 工具验过，可信。\n\n\
                    晚点见。";
        assert_eq!(
            conclusion_of(text).as_deref(),
            Some("我会把今天这两条写进交接卡片：audit 工具验过，可信。"),
            "⚠️ 「晚点见。」不是结论 —— 要跳过短收尾"
        );
    }

    /// 只有一段 ⇒ 就是它。
    #[test]
    fn conclusion_with_single_paragraph() {
        let text = "跑完了，26 组测试全部通过，exit 0，没有失败。";
        assert_eq!(conclusion_of(text).as_deref(), Some(text));
    }

    /// 全是短段 ⇒ 取最后一个，**不能返回 None**。
    ///
    /// ⚠️ 返回 None 会被上层当成「这轮没有 assistant 消息」——
    /// 而实际是**有回复、只是很短**。这两件事不能混。
    #[test]
    fn conclusion_falls_back_to_last_when_all_short() {
        assert_eq!(
            conclusion_of("好的。\n\n就这样。").as_deref(),
            Some("就这样。")
        );
    }

    /// 空串 / 全是空白 ⇒ None。
    #[test]
    fn conclusion_of_empty_is_none() {
        assert_eq!(conclusion_of(""), None);
        assert_eq!(conclusion_of("\n\n   \n\n"), None);
    }

    /// 首尾空段要忽略。
    #[test]
    fn conclusion_ignores_blank_paragraphs() {
        let text = "\n\n第一段够长了，这里凑够二十个字以上才行。\n\n\n\n";
        assert_eq!(
            conclusion_of(text).as_deref(),
            Some("第一段够长了，这里凑够二十个字以上才行。")
        );
    }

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
            usage: None,
            id: "t1#1".into(),
            agent_id: "t1".into(),
            started_at: "2026-10-27T12:00:00Z".into(),
            elapsed_ms: Some(1234),
            end_reason: None,
            last_finish: None,
            error: None,
            messages: vec![
                ChatMessage {
                    role: ChatRole::User,
                    origin: None,
                    content: "改个 bug".into(),
                    parts: vec![],
                    reasoning: None,
                    tool_calls: vec![],
                    tool_call_id: None,
                },
                ChatMessage {
                    role: ChatRole::Assistant,
                    origin: None,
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
                    origin: None,
                    content: "fn main() {}".into(),
                    parts: vec![],
                    reasoning: None,
                    tool_calls: vec![],
                    tool_call_id: Some("c1".into()),
                },
                ChatMessage {
                    role: ChatRole::Assistant,
                    origin: None,
                    content: "改好了".into(),
                    parts: vec![],
                    reasoning: None,
                    tool_calls: vec![],
                    tool_call_id: None,
                },
            ],
            seq: None,
        };
        assert_eq!(turn.iter_count(), 2, "2 条 assistant = 2 个 iter");
        assert_eq!(turn.first_user_input(), Some("改个 bug"));
    }
}
