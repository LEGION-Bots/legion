//! `legion_agent_*` 的**执行体** —— agent 管理（创建 / 修改 / 移除）。
//!
//! # ⚠️⚠️ 这组工具推翻了 D8 的一条老判定（2026-12-07，煊派的活）
//!
//! 代码里曾经至少四处写着「创建 agent **不是工具**，是平台 UI 动作，
//! agent 结构上够不到」（`main.rs` 的 `create_agent` / `delete_agent` /
//! `update_agent_nickname`，以及 `lib/managers/agents.ts` 的能力分档）。
//! 现在用户明确要 **agent 能管伙伴** ⇒ 那条边界改了。
//!
//! 改的是**范围**，不是理由 —— 结构性保险仍然成立：
//! **没给 `agent_admin` 的装配点，工具面里压根没有这 4 条**
//! （`legion_toolset` 里 `None` 就不装），所以「谁能管」= 「装配时给不给」，
//! 不是在这里按 id 判。
//!
//! # 三条边界（写进 desc，也在实现里兑现）
//!
//! | 边界 | 在哪拦 | 为什么 |
//! |---|---|---|
//! | **不能删自己** | 这里（`ctx.self_id`） | 删自己 = 自杀；而且删完它没法「知道」自己还在不在 |
//! | **不能删总管** | 壳（`AgentAdmin::delete` 的实现方看得见 `org.toml`） | 删了组织就悬空（`forget_agent` 会清，但那是收尾不是允许） |
//! | **删除 = 移进回收站** | 壳（`FsProfileStore::delete` 一直是移走） | 人格（`memory.redb`）删了不可重建，必须可找回 |
//!
//! # 失败返回**同形状的信封**（`docs/tool-design.md` §6）
//!
//! ```jsonc
//! { "error": "agent_not_found", "message": "...", "hint": "...",
//!   "status": { ... }, "changed": [] }
//! ```
//!
//! ⚠️ 只有**内部错误**（参数不是 JSON、壳没接）才 `Err` —— 那不是 agent
//! 能自救的事（同 todo 那 9 条的口径）。

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::{json, Value};

use legion_core::ports::{AgentAdmin, AgentDraft, AgentPatch};

use crate::scope::LegionScope;
use crate::tools::platform_spec;

/// 4 条工具共用的「谁在调 + 往哪写」。
///
/// ⚠️ **身份只在装配点读一次**（[`Self::from_scope`]）—— 做成参数就等于
/// 让 agent 自己声明自己是谁，「不能删自己」那条当场失效。
#[derive(Clone)]
pub(crate) struct AgentAdminCtx {
    pub(crate) admin: Arc<dyn AgentAdmin>,
    /// 调用方 id（= 它的 profile 名）。「不能删自己」全靠它。
    pub(crate) self_id: String,
}

impl AgentAdminCtx {
    /// `None` = **没有身份**（测试 / 探针的 `bare` scope）⇒ 一条都不装。
    ///
    /// 判据同 `todo` 那 9 条：没有身份就没有「不能删自己」，
    /// 那套安全性在结构上不成立 —— 这时候装上去是**假安全**。
    pub(crate) fn from_scope(admin: Arc<dyn AgentAdmin>, scope: &LegionScope) -> Option<Self> {
        scope.agent_id().map(|id| Self {
            admin,
            self_id: id.to_string(),
        })
    }
}

/// 参数解析（空串 = `{}`，资源型工具的正当用法）。
fn parse_args(arguments: &str) -> Result<Value> {
    if arguments.trim().is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_str(arguments)
        .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))
}

/// 失败信封 —— `message` 给人转述，`hint` 给 agent 自救（它没有眼睛）。
fn failure(code: &str, message: impl Into<String>, hint: impl Into<String>) -> String {
    json!({
        "error": code,
        "message": message.into(),
        "hint": hint.into(),
        "status": { "agents": null },
        "changed": [],
    })
    .to_string()
}

/// 把壳的实现错误翻译成信封。
///
/// ⚠️ 壳给的是**人话**（`store` / `org` 的 `Display`），不拆句子猜原因 ——
/// `error` 只给一个稳定的机器码，具体是不是「不存在」由 `message` 说。
/// 拿字符串猜类型是「两种错误长得一样」的开始。
fn admin_failed(op: &str, why: String) -> String {
    failure(
        "agent_admin_error",
        format!("{op}失败：{why}"),
        "看 message 里壳给的原因；不确定现场就先 legion_agent_list 核对 id",
    )
}

// ══════════════════════════════════════════════════════════════════
// 读
// ══════════════════════════════════════════════════════════════════

pub struct LegionAgentListTool {
    ctx: AgentAdminCtx,
}

impl LegionAgentListTool {
    pub(crate) fn new(ctx: AgentAdminCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionAgentListTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_agent_list")
    }

    async fn call(&self, _arguments: &str) -> Result<String> {
        let agents = match self.ctx.admin.list() {
            Ok(v) => v,
            Err(e) => return Ok(admin_failed("列出 agent", e)),
        };
        // ⚠️ 数量是**读出来的**，不是估计的 —— `count` 跟 `agents.len()` 同一个来源
        let count = agents.len();
        Ok(json!({
            "agents": agents,
            "count": count,
            "status": { "count": count, "self": self.ctx.self_id },
            "changed": [],
        })
        .to_string())
    }
}

// ══════════════════════════════════════════════════════════════════
// 写
// ══════════════════════════════════════════════════════════════════

pub struct LegionAgentCreateTool {
    ctx: AgentAdminCtx,
}

impl LegionAgentCreateTool {
    pub(crate) fn new(ctx: AgentAdminCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionAgentCreateTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_agent_create")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let id = match args.get("id").and_then(Value::as_str).map(str::trim) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => {
                return Ok(failure(
                    "missing_id",
                    "没给 id —— 它是目录名，必须有",
                    "id 用 ASCII 字母数字 / - / _ / .，不能以 . 开头",
                ))
            }
        };
        let nickname = match args.get("nickname").and_then(Value::as_str).map(str::trim) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => {
                return Ok(failure(
                    "missing_nickname",
                    "没给 nickname —— 新建的伙伴必须有昵称（工牌和头像都取它）",
                    "随便起一个；之后可以用 legion_agent_update 改",
                ))
            }
        };

        // ⚠️ 个性底色：解析失败**明确报错**，不静默丢掉
        //    （丢掉的后果是「它以为设了，实际出生纸是空的」）
        let personality: Option<legion_core::domain::Personality> = match args.get("personality") {
            None | Some(Value::Null) => None,
            Some(v) => match serde_json::from_value(v.clone()) {
                Ok(p) => Some(p),
                Err(e) => {
                    return Ok(failure(
                        "bad_personality",
                        format!("personality 不合法：{e}"),
                        "四个轴的值见 schema 的 enum；不确定就整个别传",
                    ))
                }
            },
        };

        let effort = match args.get("effort") {
            None | Some(Value::Null) => None,
            Some(v) => match serde_json::from_value(v.clone()) {
                Ok(e) => Some(e),
                Err(e) => {
                    return Ok(failure(
                        "bad_effort",
                        format!("effort 不合法：{e}"),
                        "取值见 schema 的 enum（minimal / low / medium / high / xhigh）",
                    ))
                }
            },
        };

        let draft = AgentDraft {
            id: id.clone(),
            nickname,
            personality,
            model: args
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string),
            provider: args
                .get("provider")
                .and_then(Value::as_str)
                .map(str::to_string),
            effort,
        };

        match self.ctx.admin.create(draft) {
            Ok(profile) => Ok(json!({
                "agent": profile,
                "status": { "created": id, "count": self.ctx.admin.list().map(|v| v.len()).ok() },
                "changed": ["agents", "created"],
            })
            .to_string()),
            Err(e) => Ok(admin_failed("创建 agent", e)),
        }
    }
}

pub struct LegionAgentUpdateTool {
    ctx: AgentAdminCtx,
}

impl LegionAgentUpdateTool {
    pub(crate) fn new(ctx: AgentAdminCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionAgentUpdateTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_agent_update")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let id = match args.get("id").and_then(Value::as_str).map(str::trim) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => {
                return Ok(failure(
                    "missing_id",
                    "没给 id —— 要改谁得说清楚",
                    "先 legion_agent_list 拿准确 id",
                ))
            }
        };

        // tags：给了就必须是字符串数组（类型错当场拒绝，别让它变成「改了没生效」）
        let tags = match args.get("tags") {
            None => None,
            Some(Value::Null) => None,
            Some(Value::Array(items)) => {
                let mut out = Vec::with_capacity(items.len());
                for it in items {
                    match it.as_str() {
                        Some(s) => out.push(s.to_string()),
                        None => {
                            return Ok(failure(
                                "bad_tags",
                                "tags 里有非字符串的项",
                                "tags 是字符串数组；想清空就给空数组 []",
                            ))
                        }
                    }
                }
                Some(out)
            }
            Some(_) => {
                return Ok(failure(
                    "bad_tags",
                    "tags 不是数组",
                    "tags 是字符串数组；想清空就给空数组 []",
                ))
            }
        };

        let effort = match args.get("effort") {
            None | Some(Value::Null) => None,
            Some(v) => match serde_json::from_value(v.clone()) {
                Ok(e) => Some(e),
                Err(e) => {
                    return Ok(failure(
                        "bad_effort",
                        format!("effort 不合法：{e}"),
                        "取值见 schema 的 enum（minimal / low / medium / high / xhigh）",
                    ))
                }
            },
        };

        let patch = AgentPatch {
            nickname: args
                .get("nickname")
                .and_then(Value::as_str)
                .map(str::to_string),
            tags,
            model: args
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_string),
            provider: args
                .get("provider")
                .and_then(Value::as_str)
                .map(str::to_string),
            effort,
        };

        // ⚠️ 一个字段都没给 ⇒ **明确拒绝**，不装作改成功了
        //    （空操作静默成功会让 agent 以为改了，然后对用户说「改好了」）
        if patch.is_empty() {
            return Ok(failure(
                "empty_patch",
                "一个字段都没给 —— 没东西可改",
                "至少传一个要改的字段（nickname / tags / model / provider / effort）",
            ));
        }

        let changed = patch_changed_fields(&patch);
        match self.ctx.admin.update(&id, patch) {
            Ok(profile) => Ok(json!({
                "agent": profile,
                "status": { "updated": id, "changedFields": changed },
                "changed": changed,
            })
            .to_string()),
            Err(e) => Ok(admin_failed("改 agent", e)),
        }
    }
}

/// `changed` 里写**改了什么字段**（不是「改了」）。
fn patch_changed_fields(patch: &AgentPatch) -> Vec<&'static str> {
    let mut out = Vec::new();
    if patch.nickname.is_some() {
        out.push("nickname");
    }
    if patch.tags.is_some() {
        out.push("tags");
    }
    if patch.model.is_some() {
        out.push("model");
    }
    if patch.provider.is_some() {
        out.push("provider");
    }
    if patch.effort.is_some() {
        out.push("effort");
    }
    out
}

pub struct LegionAgentDeleteTool {
    ctx: AgentAdminCtx,
}

impl LegionAgentDeleteTool {
    pub(crate) fn new(ctx: AgentAdminCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionAgentDeleteTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_agent_delete")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let id = match args.get("id").and_then(Value::as_str).map(str::trim) {
            Some(s) if !s.is_empty() => s.to_string(),
            _ => {
                return Ok(failure(
                    "missing_id",
                    "没给 id —— 要移走谁得说清楚",
                    "先 legion_agent_list 拿准确 id",
                ))
            }
        };

        // ⚠️⚠️ **不能删自己**：它是自杀，而且删完它没法「知道」自己还在不在。
        //    这条**只能在执行体里拦**（壳不知道调用方是谁）。
        if id == self.ctx.self_id {
            return Ok(failure(
                "self_delete",
                "不能删你自己",
                "要离开的话让用户/总管来操作；你该做的是把自己的活收好",
            ));
        }

        match self.ctx.admin.delete(&id) {
            Ok(removed) => Ok(json!({
                "deleted": id,
                "status": {
                    "removed": true,
                    // ⚠️ 回收站落点：**可找回**是事实，路径只给排查用
                    "trash": removed.trash.display().to_string(),
                    "recoverable": true,
                    "note": "盘上数据还在回收站里，人工可以找回；她自己不会再被加载",
                },
                "changed": ["agents", "deleted"],
            })
            .to_string()),
            Err(e) => Ok(admin_failed("移除 agent", e)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::AgentProfile;
    use legion_core::ports::AgentRemoval;
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// 壳的替身 —— 只记「谁调了什么」，不碰磁盘。
    #[derive(Default)]
    struct FakeAdmin {
        calls: Mutex<Vec<String>>,
        fail_delete: bool,
    }

    impl AgentAdmin for FakeAdmin {
        fn list(&self) -> Result<Vec<AgentProfile>, String> {
            Ok(vec![])
        }
        fn create(&self, draft: AgentDraft) -> Result<AgentProfile, String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("create:{}", draft.id));
            Err("测试替身不真建".to_string())
        }
        fn update(&self, id: &str, patch: AgentPatch) -> Result<AgentProfile, String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("update:{id}:{:?}", patch_changed_fields(&patch)));
            // 只造「改完重新读出来的」那个形状（`AgentProfile` 没有 Default，
            // 走 serde —— 必填的只有 id / name / home，其余是 Option）。
            serde_json::from_value(serde_json::json!({
                "id": id,
                "name": id,
                "home": "/tmp/roster",
            }))
            .map_err(|e| format!("替身造 profile 失败：{e}"))
        }
        fn delete(&self, id: &str) -> Result<AgentRemoval, String> {
            self.calls.lock().unwrap().push(format!("delete:{id}"));
            if self.fail_delete {
                return Err("不能移除总管".to_string());
            }
            Ok(AgentRemoval {
                id: id.to_string(),
                trash: PathBuf::from("/tmp/trash"),
            })
        }
    }

    fn ctx(admin: Arc<FakeAdmin>, self_id: &str) -> AgentAdminCtx {
        AgentAdminCtx {
            admin,
            self_id: self_id.to_string(),
        }
    }

    #[tokio::test]
    async fn delete_self_is_refused_without_touching_admin() {
        let fake = Arc::new(FakeAdmin::default());
        let tool = LegionAgentDeleteTool::new(ctx(fake.clone(), "t2"));
        let out = tool.call(r#"{"id":"t2"}"#).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["error"], "self_delete");
        assert!(v["changed"].as_array().unwrap().is_empty());
        assert!(
            fake.calls.lock().unwrap().is_empty(),
            "拦在自己这层 ⇒ 壳一次都不该被调到"
        );
    }

    #[tokio::test]
    async fn delete_other_goes_through_and_says_recoverable() {
        let fake = Arc::new(FakeAdmin::default());
        let tool = LegionAgentDeleteTool::new(ctx(fake.clone(), "t2"));
        let out = tool.call(r#"{"id":"t3"}"#).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["deleted"], "t3");
        assert_eq!(v["status"]["recoverable"], true);
        assert_eq!(fake.calls.lock().unwrap().as_slice(), ["delete:t3"]);
    }

    #[tokio::test]
    async fn empty_update_is_refused_not_silently_ok() {
        let fake = Arc::new(FakeAdmin::default());
        let tool = LegionAgentUpdateTool::new(ctx(fake.clone(), "t2"));
        let out = tool.call(r#"{"id":"t3"}"#).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["error"], "empty_patch");
        assert!(fake.calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn update_reports_which_fields_changed() {
        let fake = Arc::new(FakeAdmin::default());
        let tool = LegionAgentUpdateTool::new(ctx(fake.clone(), "t2"));
        let out = tool
            .call(r#"{"id":"t3","nickname":"小拓","tags":[]}"#)
            .await
            .unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["changed"], json!(["nickname", "tags"]));
    }

    #[tokio::test]
    async fn missing_nickname_on_create_is_rejected() {
        let fake = Arc::new(FakeAdmin::default());
        let tool = LegionAgentCreateTool::new(ctx(fake.clone(), "t2"));
        let out = tool.call(r#"{"id":"newbie"}"#).await.unwrap();
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["error"], "missing_nickname");
        assert!(fake.calls.lock().unwrap().is_empty());
    }
}
