//! **`legion-datapro` 的声明**（issue #867）—— dgc 托管的专业数据集检索。
//!
//! # 它跟 `legion-websearch` 的分工（这是 desc 里最要紧的一句）
//!
//! | | `legion-websearch` | **`legion-datapro`（本工具）** |
//! |---|---|---|
//! | 给什么 | **线索**（网页标题 / 摘要 / 链接） | **证据**（工商档案 / 财报 / 论文原文） |
//! | 体积 | 3 条约 7 KB | `items` 实测 **21 KB ~ 752 KB**（差 35 倍） |
//! | 成本 | 1 积分（0.005 元） | 1 积分（0.024 元） |
//! | 可回溯 | 弱（网页会变） | **强**（`trace_id` + 变更记录原文） |
//! | 谁选数据集 | — | **上游按自然语言选，我们控制不了** |
//!
//! ⇒ 两者**不能合并**：形状差 35 倍，塞进同一个响应会撕掉 `WebSearchResponse`
//! 那个刚冻住的契约（digitego-cloud#36 正在处理它复用内核模型的事）。
//!
//! # ⚠️ 「调研」这个词承诺大于本工具
//!
//! 用户点输入框那个胶囊，期待的是「帮我把这家公司查清楚」——一个**过程**。
//! 而本工具是「查一个权威数据集」——一个**动作**。真实尽调是三步：
//!
//! ```text
//! ① 找线索（web_search）→ ② 取证（本工具）→ ③ 综合（LLM 自己写）
//! ```
//!
//! 一个 chip 叫「调研」但它只控制第 ② 步。所以 desc 和 tooltip 都必须说清
//! 「找线索用别的」，否则 agent 会对着一家没听说过的公司直接查档案 ——
//! 而 `dataset_type` 是上游按自然语言选的，猜错就是白花 1 积分。
//!
//! # ⚠️ 它的结果**必须落盘再读**（这是 #867 与初版设计最大的偏离）
//!
//! 初版 §5.1 想的是「dgc 侧做投影，返回 2~5 KB 摘要」。**那被推翻了**：
//! 投影是有损的（会砍掉 95%），而且要 dgc 事前猜「什么重要」。
//!
//! 现在是「**原文落盘 + agent 自己 grep**」——无损，agent 按需决定读什么。
//! 代价落在执行体（`legion-ides/src/datapro_tool.rs`），不在 dgc。
//!
//! ⇒ 所以 desc 里必须写「结果已落盘，给的是路径」，否则 agent 会以为
//! 返回里那点索引就是全部，然后回答「没查到变更记录」。

use serde_json::json;

use crate::domain::agent::ToolDescriptor;

/// `legion-datapro` 工具的名字（执行体那边也要用，别各写一份）。
pub const NAME: &str = "legion-datapro";

/// 单轮最多查几次（硬闸）。
///
/// # ⚠️ 为什么是 2（`legion-websearch` 原来是 5，2026-12-28 已按煊拍板取消）
///
/// | | websearch | datapro |
/// |---|---|---|
/// | 单次成本 | 0.005 元 | **0.024 元**（4.8 倍） |
/// | 单次体积 | ~7 KB | **21 KB ~ 752 KB**（最高 107 倍） |
///
/// 5 次 datapro = 0.12 元 + 可能 3.7 MB 落盘。2 次足够一次调研的取证段
/// （查工商 + 查风险，或者查一家 + 补一条）。
///
/// ⚠️ **这是 datapro 自己的池**（它自己的 `AtomicUsize`）。websearch 已经没有
/// 单轮上限了（2026-12-28 煊拍板取消）—— 这个 2 没动，要不要一并松由煊定。
///
/// 三层保护里只有这一层是安全边界（同 `websearch_tools.rs` 的判据）：
/// toggle 是意图（可能被 bug 绕过）、计费回显是知情（只是告知），
/// 只有这里 + dgc 余额熔断是真挡住。
pub const MAX_CALLS_PER_TURN: usize = 2;

pub fn tools() -> Vec<ToolDescriptor> {
    vec![ToolDescriptor {
        icons: vec![],
        name: NAME.to_string(),
        // ⚠️ **≤200 字**（`toolset_desc_rules.rs` 的硬闸门），首行 ≤100。
        //
        // 必须留下的三件事（都是**选择依据**，不是用法说明）：
        // ① 会扣积分（选错 = 花错钱）
        // ② 它给的是**档案**、找线索是另一个工具（否则 agent 会拿它当搜索用）
        // ③ 结果已落盘、返回里给的是路径（否则 agent 以为没查到）
        description: Some(
            "查专业数据集（工商 / 金融 / 学术等权威档案）。给证据，不是线索——找线索用 `legion-websearch`。\n\
             **每次调用扣 dgc 积分**。结果可达 752 KB，已落盘：先读 `index`，需要时 grep `raw` 文件。"
                .to_string(),
        ),
        input_schema: Some(json!({
            "type": "object",
            "properties": {
                "query": {
                    "type": "string",
                    "description": "一次只问一个明确意图（上游会砍掉复合问题的一部分）。例：`贵州茅台 2025年第三季度 净利润` / `字节跳动 注册资本 股东`"
                }
            },
            "required": ["query"]
        })),
        // 平台工具没有界面（D8：「形状一样」不是「它们真的一样」）
        ui_resource: None,
        // 平台工具不走 MCP、没有 `_meta` ⇒ 「没声明」是**事实**，不是占位
        visibility: None,
        entrypoints: None,
    }]
}
