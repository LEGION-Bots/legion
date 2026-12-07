//! `legion_todo_notify` 的执行体 —— 查看 / 切换 todo 自动通知的**全局总开关**。
//!
//! # 为什么单独一个文件
//!
//! 另外 9 个工具操作的是「条目 / 列表 / 分组」，这个操作的是**一个全局偏好**，
//! 不写 `todo_item`、不产生 `domain:changed`、不通知面板刷新 —— 它只读写
//! `todo_setting` 表里的一行。形状跟它们不同，塞进 `write.rs` 会带一堆用不上的
//! 身份 / 软删判据。
//!
//! # 《省 token》的那道开关
//!
//! 关掉后，任何人（用户或 agent）改 todo 都不再发**传呼中心唤醒信**。
//! 这是总闸：`notify()` 在所有写入口的汇合处读它（见 `crate::todo_notify`）。
//! ⚠️ 本机面板刷新（`TodoNotifier`）不受影响 —— 那是「我自己改完看得见」，
//! 停了是添堵，不是省 token。

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use serde_json::json;

use legion_core::todo;

use crate::tools::platform_spec;

use super::{parse_args, TodoCtx};

/// `legion_todo_notify` 的执行体。
///
/// 复用 `TodoCtx` 只是为了拿那份全应用共用的 `Arc<Db>` —— 开关写在里面，
/// 用户（Tauri IPC）和 agent（这里）读到的是**同一份**。
pub struct LegionTodoNotifyTool {
    ctx: TodoCtx,
}

impl LegionTodoNotifyTool {
    pub(crate) fn new(ctx: TodoCtx) -> Self {
        Self { ctx }
    }
}

#[async_trait]
impl Tool for LegionTodoNotifyTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_todo_notify")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        // 空参 = 读当前状态（资源型正当用法，不是错）
        let args = if arguments.trim().is_empty() {
            json!({})
        } else {
            parse_args(arguments)?
        };

        let db = &self.ctx.db;
        let before = todo::notify_enabled(db);

        // 只有显式传了布尔才写；不传 / 传 null / 传非布尔 = 只读
        let requested = args.get("enabled").and_then(|v| v.as_bool());
        let changed = if let Some(want) = requested {
            if want != before {
                todo::set_notify_enabled(db, want)?;
                json!([{ "field": "notifyEnabled", "from": before, "to": want }])
            } else {
                json!([])
            }
        } else {
            json!([])
        };

        let after = todo::notify_enabled(db);
        Ok(json!({
            "notifyEnabled": after,
            "status": {
                "wasEnabled": before,
                "persisted": requested.is_none() || after == requested.unwrap()
            },
            "changed": changed,
        })
        .to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::db::Db;

    fn ctx() -> TodoCtx {
        let db = Db::open_in_memory().unwrap();
        todo::migrate(&db).unwrap();
        TodoCtx {
            db: std::sync::Arc::new(db),
            actor: "agent:adai".into(),
            notifier: None,
        }
    }

    async fn call(tool: &LegionTodoNotifyTool, args: &str) -> serde_json::Value {
        serde_json::from_str(&tool.call(args).await.unwrap()).unwrap()
    }

    #[tokio::test]
    async fn empty_args_read_default_on() {
        let tool = LegionTodoNotifyTool::new(ctx());
        let v = call(&tool, "").await;
        assert_eq!(v["notifyEnabled"], true);
        assert_eq!(v["changed"], json!([]));
    }

    #[tokio::test]
    async fn turning_off_then_reading_back() {
        let tool = LegionTodoNotifyTool::new(ctx());
        let v = call(&tool, r#"{"enabled":false}"#).await;
        assert_eq!(v["notifyEnabled"], false);
        assert_eq!(v["changed"][0]["field"], "notifyEnabled");
        assert_eq!(v["changed"][0]["from"], true);
        assert_eq!(v["changed"][0]["to"], false);

        let v = call(&tool, "").await;
        assert_eq!(v["notifyEnabled"], false, "关掉后要能读回来");
    }

    #[tokio::test]
    async fn idempotent_write_reports_no_change() {
        let tool = LegionTodoNotifyTool::new(ctx());
        call(&tool, r#"{"enabled":false}"#).await;
        let v = call(&tool, r#"{"enabled":false}"#).await;
        assert_eq!(v["notifyEnabled"], false);
        assert_eq!(v["changed"], json!([]), "重复写同一个值不该报变化");
    }
}
