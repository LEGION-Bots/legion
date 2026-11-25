//! **工具调用记录**的 IPC 命令 —— 给前端「记录查询 → 工具记录」那个 tab 用。
//!
//! # 为什么单独一个文件
//!
//! `agent_cmds.rs` 已经 600+ 行，管的是「agent 生命周期 + 聊天记录」。
//! 工具调用记录是**另一个域**（`chat_tool_call` 表，不是 `chat_turn`），
//! 混进去会让那个文件继续膨胀。
//!
//! # 跟 `legion_audit` 工具的关系
//!
//! 这两个命令跟 agent 用的 `legion_audit` / `legion_audit_detail` 工具
//! **读同一张表、调同一批 core 函数** —— 只是入口不同（人点界面 vs agent 调工具）。
//!
//! ⚠️ **判据：两个入口必须调同一个实现**（`platform-tool-dev` §2）。
//! 否则规则（比如三态语义、limit clamp）要维护两遍，必然漂。
//!
//! # 铁律
//!
//! 这些命令**只转发**：收参数 → 调 `legion_core::chat_log` → 转成 DTO。
//! **一行业务判断都不许有**（`AGENTS.md` §3「壳归壳」）。

use serde::Serialize;
use tauri::State;

use legion_core::chat_log;
use legion_core::domain::chat::{OkFilter, ToolCallQuery};

/// 工具调用的一条**摘要**（列表页用，不含参数全文）。
///
/// ⚠️ 跟 `legion_audit` 工具的返回**形状一致**（`serde(rename_all = "camelCase")`）。
/// 前端读的是 **JSON 键**，不是 Rust 字段名 —— 混用 snake/camel 是踩过的坑
/// （`platform-tool-dev` §11.1）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallBriefDto {
    pub seq: i64,
    pub turn_id: String,
    pub call_id: String,
    pub iter: u32,
    pub name: String,
    /// ⚠️ **三态**：`Some(true)` 成功 / `Some(false)` 失败 / `None` 没结果
    ///
    /// `None` 不是失败 —— 那是「请求了但没收到结果」（崩了 / 被中断 / 还在跑）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    /// 短原因（超时 / 被中断 / 未知工具）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_size: Option<i64>,
    pub started_at: String,
    /// 参数的**摘要**（前若干字符）—— 全文用 `agentGetToolCall` 按 seq 查
    pub args_preview: String,
    /// `arguments` 的**原始字节数** —— 让你知道摘要丢了多少
    pub args_size: usize,
}

impl From<legion_core::domain::chat::ToolCallBrief> for ToolCallBriefDto {
    fn from(b: legion_core::domain::chat::ToolCallBrief) -> Self {
        // ⚠️ `agent_id` **故意不带到这个 DTO**（#950）。
        //
        // 界面这边是「人切一个 agent 看」（`agent_get_tool_calls(agent_id, ..)` 的入参
        // 就决定了整页的属主）。带进来反而会让前端以为「一页里可能混着多个人」
        // —— 那是**工具侧** `scope: "all"` 的形态，不是界面的。
        //
        // ⇒ 加一个没人读的字段是噪音；将来界面真要混看时再加，那时它才有意义。
        let _ = &b.agent_id;
        Self {
            seq: b.seq,
            turn_id: b.turn_id,
            call_id: b.call_id,
            iter: b.iter,
            name: b.name,
            ok: b.ok,
            detail: b.detail,
            elapsed_ms: b.elapsed_ms,
            result_size: b.result_size,
            started_at: b.started_at,
            args_preview: b.args_preview,
            args_size: b.args_size,
        }
    }
}

/// 这一页的**态势** —— 「我原本不知道的整体是什么」。
///
/// ⭐ 三个数缺一不可：
///
/// | 字段 | 回答 |
/// |---|---|
/// | `matched` | 符合**当前筛选**的一共多少 |
/// | `scanned` | 这个 agent **一共**多少（不带筛选） |
/// | `has_more` | 还有下一页吗 |
///
/// ⚠️ 只给 `matched` 的话，用户分不清「真的只有 12 条」和「筛条件太窄了」。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditStatusDto {
    pub matched: i64,
    pub scanned: i64,
    pub has_more: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallPageDto {
    pub items: Vec<ToolCallBriefDto>,
    pub status: AuditStatusDto,
    /// 下一页的游标（`hasMore == false` 时是 `None`）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<i64>,
}

/// 一条工具调用的**完整记录**（详情抽屉用，含参数全文）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallDetailDto {
    pub seq: i64,
    pub turn_id: String,
    pub call_id: String,
    pub iter: u32,
    pub name: String,
    /// ⭐ **参数全文**（不截断）—— 截多少字是渲染层的事
    pub arguments: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub elapsed_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result_size: Option<i64>,
    /// 结果正文（`chat_message.content` 原样，**不截**）。
    ///
    /// `None` 的原因看 [`Self::turn_ended`]：没收尾 = 还没写，收尾了 = 真丢了。
    /// 截多少字是渲染层的事（`docs/tool-design.md` §9.5）—— 后端给全文。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// 这一轮收尾了没。
    ///
    /// ⚠️ `chat_message` 是 **TurnEnd 才写**的。轮次还在跑时，已跑完的工具调用
    /// 天然是「`ok` 有值、正文不在」—— 界面上必须说「还没写完」，
    /// 不能说成「内容没有落库」（那是两句完全不同的话）。
    pub turn_ended: bool,
    pub started_at: String,
}

/// 查某个 agent 的**工具调用记录**（分页 + 筛选）。
///
/// # 参数
///
/// | 参数 | 含义 |
/// |---|---|
/// | `name` | 只看某个工具（精确匹配） |
/// | `ok` | 三态：`"succeeded"` / `"failed"` / `"pending"`（不传 = 全部）|
/// | `q` | 关键字，**子串**匹配 `name` / `arguments` / `detail`。⚠️ 不是语义搜索 |
/// | `from` / `to` | 时间范围（**闭区间**），ISO 8601 |
/// | `limit` | 要几条（超上限被 clamp，`status` 里如实报）|
/// | `cursor` | 上一页最后一条的 `seq`（**不是 offset**）|
///
/// # 库坏了怎么办
///
/// 返回 `Err`，**不返回空数组** —— 空数组的语义是「确实没有记录」，
/// 而库坏了是「读不到」。混起来用户会以为记录丢了。
// ⚠️ clippy 嫌参数多（9/7）。这里**故意平铺**，理由：
//
//    IPC 命令的参数**就是那段 JSON 的键** —— 前端写
//    `{ agentId, name, ok, q, from, to, limit, cursor }`，
//    平铺能一一对应。收成结构体会让前端多一层 `{ args: {...} }` 的无意义嵌套，
//    而且改一个字段要看两处。
//
//    `too_many_arguments` 的初衷是「函数内聚性差」—— 但这里函数体只有 3 行转发，
//    真正的逻辑在 `chat_log::list_tool_calls`。这条 lint 在这里不适用。
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn agent_get_tool_calls(
    db: State<'_, crate::TodoDb>,
    agent_id: String,
    name: Option<String>,
    ok: Option<String>,
    q: Option<String>,
    from: Option<String>,
    to: Option<String>,
    limit: Option<usize>,
    cursor: Option<i64>,
) -> Result<ToolCallPageDto, String> {
    let db = db.arc()?;
    let query = ToolCallQuery {
        // 空串当没给（前端清空输入框后是 `""`，不是 `null`）
        name: name.filter(|s| !s.trim().is_empty()),
        ok: ok.as_deref().and_then(OkFilter::parse),
        q: q.filter(|s| !s.trim().is_empty()),
        from: from.filter(|s| !s.trim().is_empty()),
        to: to.filter(|s| !s.trim().is_empty()),
        limit,
        cursor,
    };
    let page = chat_log::list_tool_calls(&db, &agent_id, &query)
        .map_err(|e| format!("读工具调用记录失败：{e}"))?;

    Ok(ToolCallPageDto {
        items: page.items.into_iter().map(Into::into).collect(),
        status: AuditStatusDto {
            matched: page.status.matched,
            scanned: page.status.scanned,
            has_more: page.status.has_more,
        },
        next_cursor: page.next_cursor,
    })
}

/// 读**一条**工具调用的完整记录（含参数全文）。
///
/// # 为什么列表只给摘要，详情才给全文
///
/// 一个 agent 攒几千条记录之后，一次 IPC 传所有参数全文会卡。
/// 列表给摘要（几 KB），点开某一条才拉全文（可能几十 KB）。
///
/// ⚠️ 这是 `agent_cmds.rs:528` 那条判据的同款用法。
#[tauri::command]
pub fn agent_get_tool_call(
    db: State<'_, crate::TodoDb>,
    agent_id: String,
    seq: i64,
) -> Result<Option<ToolCallDetailDto>, String> {
    let db = db.arc()?;
    let rec = chat_log::get_tool_call_with_result(&db, &agent_id, seq)
        .map_err(|e| format!("读工具调用详情失败：{e}"))?;

    Ok(rec.map(|w| ToolCallDetailDto {
        seq,
        turn_id: w.call.turn_id,
        call_id: w.call.call_id,
        iter: w.call.iter,
        name: w.call.name,
        arguments: w.call.arguments,
        ok: w.call.ok,
        elapsed_ms: w.call.elapsed_ms,
        detail: w.call.detail,
        result_size: w.call.result_size,
        result: w.result,
        turn_ended: w.turn_ended,
        started_at: w.call.started_at,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⚠️ **JSON 键必须是 camelCase** —— 前端读的是 JSON 键，不是 Rust 字段名。
    ///
    /// 这个测试守的是踩过的坑（`platform-tool-dev` §11.1）：
    /// 第一版返回里同时有 `nextCursor`（手写）和 `has_more`（serde 默认），
    /// 单测全绿也发现不了 —— 单测读 Rust 字段，验不出契约。
    #[test]
    fn dto_serializes_to_camel_case() {
        let brief = ToolCallBriefDto {
            seq: 54,
            turn_id: "t1#a3f8#12".into(),
            call_id: "call_x".into(),
            iter: 3,
            name: "bash".into(),
            ok: Some(true),
            detail: None,
            elapsed_ms: Some(310400),
            result_size: Some(1224),
            started_at: "2026-10-28T02:14:23Z".into(),
            args_preview: r#"{"command":"cargo test"}"#.into(),
            args_size: 40,
        };
        let json = serde_json::to_string(&brief).unwrap();

        assert!(json.contains("\"turnId\""), "turn_id 必须是 turnId");
        assert!(json.contains("\"callId\""), "call_id 必须是 callId");
        assert!(
            json.contains("\"elapsedMs\""),
            "elapsed_ms 必须是 elapsedMs"
        );
        assert!(
            json.contains("\"resultSize\""),
            "result_size 必须是 resultSize"
        );
        assert!(
            json.contains("\"startedAt\""),
            "started_at 必须是 startedAt"
        );
        assert!(
            json.contains("\"argsPreview\""),
            "args_preview 必须是 argsPreview"
        );
        assert!(json.contains("\"argsSize\""), "args_size 必须是 argsSize");

        // ⚠️ 不许出现 snake_case（混用是踩过的坑）
        assert!(!json.contains("\"turn_id\""), "❌ 混进了 snake_case");
        assert!(!json.contains("\"args_preview\""), "❌ 混进了 snake_case");
    }

    /// 三态必须能表达：`Some(true)` / `Some(false)` / `None`。
    ///
    /// ⚠️ `None` **不能**被序列化成 `null`（那样前端分不清「没结果」和「字段缺失」）。
    #[test]
    fn three_state_ok() {
        let mk = |ok: Option<bool>| ToolCallBriefDto {
            seq: 1,
            turn_id: "t".into(),
            call_id: "c".into(),
            iter: 1,
            name: "x".into(),
            ok,
            detail: None,
            elapsed_ms: None,
            result_size: None,
            started_at: "s".into(),
            args_preview: String::new(),
            args_size: 0,
        };

        assert!(serde_json::to_string(&mk(Some(true)))
            .unwrap()
            .contains("\"ok\":true"));
        assert!(serde_json::to_string(&mk(Some(false)))
            .unwrap()
            .contains("\"ok\":false"));
        // None ⇒ **整个字段不出现**（skip_serializing_if），前端拿 `undefined`
        assert!(!serde_json::to_string(&mk(None)).unwrap().contains("\"ok\""));
    }

    #[test]
    fn status_serializes_has_more() {
        let s = AuditStatusDto {
            matched: 3,
            scanned: 200,
            has_more: true,
        };
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains("\"hasMore\":true"), "has_more 必须是 hasMore");
        assert!(!json.contains("\"has_more\""));
    }

    /// #387：详情多带了 `result` + `turnEnded` —— 两个键都得是 camelCase。
    ///
    /// ⚠️ 尤其是 `turnEnded`：前端拿它区分「还没写完」和「丢了」。
    /// 如果它变成 `turn_ended`，前端读 `detail.turnEnded` 恒为 `undefined`
    /// ⇒ **所有记录都会被说成「还没写」**，而这里不会报错。
    #[test]
    fn detail_dto_exposes_result_and_turn_ended() {
        let dto = ToolCallDetailDto {
            seq: 54,
            turn_id: "t1#a3f8#12".into(),
            call_id: "call_x".into(),
            iter: 3,
            name: "bash".into(),
            arguments: r#"{"command":"cargo test"}"#.into(),
            ok: Some(true),
            elapsed_ms: Some(12),
            detail: None,
            result_size: Some(1224),
            result: Some("完整输出".into()),
            turn_ended: true,
            started_at: "2026-10-28T02:14:23Z".into(),
        };
        let json = serde_json::to_string(&dto).unwrap();

        assert!(
            json.contains("\"turnEnded\":true"),
            "turn_ended 必须是 turnEnded"
        );
        assert!(json.contains("\"result\":"), "result 字段要在");
        assert!(json.contains("完整输出"), "正文不能丢");
        assert!(!json.contains("\"turn_ended\""), "❌ 混进了 snake_case");

        // 没有正文时：`result` 整个键**不出现**（前端拿 undefined），
        // 而 `turnEnded:false` 必须在 —— 否则前端没法区分三态
        let lost = ToolCallDetailDto {
            result: None,
            turn_ended: false,
            ..dto
        };
        let json = serde_json::to_string(&lost).unwrap();
        assert!(
            !json.contains("\"result\""),
            "没有正文时 result 应整个不出现（skip_serializing_if）"
        );
        assert!(
            json.contains("\"turnEnded\":false"),
            "⭐ 没正文时 turnEnded 更必须在 —— 它是「还没写」和「丢了」的分界线"
        );
    }
}
