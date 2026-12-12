//! **`watchdog_*` 三件套的执行体**（issue #221）—— 会话内条件轮询。
//!
//! # 工具层是薄包装，业务逻辑不在这
//!
//! 三个工具只做：解析 JSON → 取 notifier / agent 身份 → 调
//! [`legion_core::processes::watchdog`] → 把结果原样回给 agent。
//! 行级匹配、首跑回显、四终局、取消竞态全在 core，有纯逻辑单测守着。
//! ⇒ 将来收口成路由根工具时，**这里可以整文件删掉**，core 一行不动。
//!
//! # 归属钉在 agent 上（照 `process_tools.rs`）
//!
//! `agent` 构造时绑死，通知只发回发起它的那个 agent。

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::domain::watchdog_tools::{LIST_NAME, START_NAME, STOP_NAME};
use legion_core::ports::{ProcessNotice, ProcessNotifier, ProcessStall};
use legion_core::processes::{notify, watchdog};

use crate::tools::platform_spec;

/// 没有装 notifier 时的替身（测试 / 探针 / 壳未装配）——静默，
/// 跟 `processes::notify::fire`「没人接就静默」同口径。
struct NoopNotifier;
impl ProcessNotifier for NoopNotifier {
    fn finished(&self, _agent: &str, _notice: ProcessNotice) {}
    fn stalled(&self, _agent: &str, _notice: ProcessStall) {}
    // notify 用 trait 默认空实现。
}

fn notifier_or_noop() -> Arc<dyn ProcessNotifier> {
    notify::notifier().unwrap_or_else(|| Arc::new(NoopNotifier))
}

fn parse_args(arguments: &str) -> Result<serde_json::Value> {
    if arguments.trim().is_empty() {
        Ok(serde_json::json!({}))
    } else {
        serde_json::from_str(arguments)
            .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}（收到：{arguments}）"))
    }
}

/// 起一个看门狗。
pub struct WatchdogStartTool {
    agent: Option<String>,
}
impl WatchdogStartTool {
    pub fn new(agent: Option<impl Into<String>>) -> Self {
        Self {
            agent: agent.map(Into::into),
        }
    }
}

#[async_trait]
impl Tool for WatchdogStartTool {
    fn spec(&self) -> ToolSpec {
        platform_spec(START_NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let s = |k: &str| args.get(k).and_then(|v| v.as_str());

        let Some(tag) = s("tag") else {
            return Ok(err("missing_tag", "watchdog_start 需要 tag 参数"));
        };
        let Some(command) = s("command") else {
            return Ok(err("missing_command", "watchdog_start 需要 command 参数"));
        };
        let Some(match_regex) = s("matchRegex") else {
            return Ok(err(
                "missing_matchRegex",
                "watchdog_start 需要 matchRegex 参数",
            ));
        };
        let interval = args
            .get("intervalSecs")
            .and_then(|v| v.as_u64())
            .unwrap_or(watchdog::DEFAULT_INTERVAL_SECS);
        let timeout = args
            .get("timeoutSecs")
            .and_then(|v| v.as_u64())
            .unwrap_or(watchdog::DEFAULT_TIMEOUT_SECS);

        let Some(agent) = self.agent.as_deref() else {
            return Ok(no_agent());
        };

        let params = watchdog::StartParams {
            tag: tag.to_string(),
            command: command.to_string(),
            match_regex: match_regex.to_string(),
            interval_secs: interval,
            timeout_secs: timeout,
        };
        match watchdog::start(params, notifier_or_noop(), agent) {
            Ok(envelope) => Ok(envelope),
            Err(msg) => Ok(serde_json::json!({
                "error": "start_failed",
                "message": msg,
            })
            .to_string()),
        }
    }
}

/// 停一个看门狗。
pub struct WatchdogStopTool;

#[async_trait]
impl Tool for WatchdogStopTool {
    fn spec(&self) -> ToolSpec {
        platform_spec(STOP_NAME)
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;
        let Some(tag) = args.get("tag").and_then(|v| v.as_str()) else {
            return Ok(err("missing_tag", "watchdog_stop 需要 tag 参数"));
        };
        match watchdog::stop(tag) {
            Ok(envelope) => Ok(envelope),
            Err(msg) => Ok(serde_json::json!({
                "error": "no_such_watchdog",
                "message": msg,
            })
            .to_string()),
        }
    }
}

/// 列出活跃看门狗。
pub struct WatchdogListTool;

#[async_trait]
impl Tool for WatchdogListTool {
    fn spec(&self) -> ToolSpec {
        platform_spec(LIST_NAME)
    }

    async fn call(&self, _arguments: &str) -> Result<String> {
        Ok(watchdog::list())
    }
}

fn err(code: &str, message: &str) -> String {
    serde_json::json!({ "error": code, "message": message }).to_string()
}

fn no_agent() -> String {
    serde_json::json!({
        "error": "no_agent",
        "message": "这个环境不知道你是谁，起不了看门狗（没有归属就没有通知对象）",
        "hint": "平台侧的装配问题，不是你的错 —— 告诉用户。"
    })
    .to_string()
}
