//! **`watchdog_*` 三件套的执行体**（issue #221）—— 会话内条件轮询。
//!
//! # 工具层是薄包装，业务逻辑不在这
//!
//! 三个工具只做：解析 JSON → 取 notifier / agent 身份 / MCP 调用口 → 调
//! [`legion_core::processes::watchdog`] → 把结果原样回给 agent。
//! 行级匹配、首跑回显、四终局、取消竞态全在 core，有纯逻辑单测守着。
//! ⇒ 将来收口成路由根工具时，**这里可以整文件删掉**，core 一行不动。
//!
//! # 两种探针：`command` / `mcp`（#1645）
//!
//! - `command`：跑一条 shell 命令（已有行为）
//! - `mcp`：宿主替 agent 反复调一个 MCP tool（如 meshy 的 `get_task`），命中才叫醒
//!
//! ⚠️ **两个都给 / 都不给 都报错**（不静默选一个）。互斥由 core 的 `Probe` 枚举
//! 顶住；这里只负责把 JSON 解成那两种形状。
//!
//! # 归属钉在 agent 上（照 `process_tools.rs`）
//!
//! `agent` 构造时绑死，通知只发回发起它的那个 agent。
//! `mcp` 探针还要一个 `McpProbeCaller`（`scope.mcp()` 有才装）——
//! 授权判据（公共 / 本人 attach 的，其余拒）在 [`crate::watchdog_probe::authorize`]。

use std::sync::Arc;

use anyhow::Result;
use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};

use legion_core::domain::watchdog_tools::{LIST_NAME, START_NAME, STOP_NAME};
use legion_core::ports::{McpProbeCaller, ProcessNotice, ProcessNotifier, ProcessStall};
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

/// 把 `watchdog_start` 的 `mcp` 参数解成 [`watchdog::McpToolProbe`]。
///
/// 任何形状不对都回一个 `{"error":..., "message":...}` JSON 字符串（跟其他参数校验同一形状）。
fn parse_mcp_probe(v: &serde_json::Value) -> Result<watchdog::McpToolProbe, String> {
    let Some(obj) = v.as_object() else {
        return Err(err(
            "bad_mcp",
            "mcp 需要是一个 JSON 对象：{ server, tool, args?, field? }",
        ));
    };
    let Some(server) = obj.get("server").and_then(|x| x.as_str()) else {
        return Err(err(
            "missing_mcp_server",
            "mcp 需要 server（MCP server 的 id，如 meshy）",
        ));
    };
    let Some(tool) = obj.get("tool").and_then(|x| x.as_str()) else {
        return Err(err(
            "missing_mcp_tool",
            "mcp 需要 tool（要调的 tool 名，如 get_task）",
        ));
    };
    let args = match obj.get("args") {
        None | Some(serde_json::Value::Null) => serde_json::json!({}),
        Some(v @ serde_json::Value::Object(_)) => v.clone(),
        Some(_) => {
            return Err(err(
                "bad_mcp_args",
                "mcp.args 需要是 JSON 对象（原样传给 tool 的参数）",
            ))
        }
    };
    let field = match obj.get("field") {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        Some(_) => {
            return Err(err(
                "bad_mcp_field",
                "mcp.field 需要是非空字符串（点分路径，如 status / data.status）",
            ))
        }
    };
    Ok(watchdog::McpToolProbe {
        server: server.to_string(),
        tool: tool.to_string(),
        args,
        field,
    })
}

/// 起一个看门狗。
pub struct WatchdogStartTool {
    agent: Option<String>,
    /// MCP tool 探针的调用口（scope 有 MCP 能力才装）—— `None` 时起 mcp 探针会被 core 明确拒。
    probe: Option<Arc<dyn McpProbeCaller>>,
}
impl WatchdogStartTool {
    pub fn new(agent: Option<impl Into<String>>) -> Self {
        Self {
            agent: agent.map(Into::into),
            probe: None,
        }
    }
    /// 装上 MCP tool 探针的调用口（`scope.mcp()` 有才装，见 `tools.rs`）。
    pub fn with_mcp_probe(mut self, probe: Arc<dyn McpProbeCaller>) -> Self {
        self.probe = Some(probe);
        self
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
        let Some(match_regex) = s("matchRegex") else {
            return Ok(err(
                "missing_matchRegex",
                "watchdog_start 需要 matchRegex 参数",
            ));
        };
        // command / mcp：**二选一**（都给 / 都不给 都报错，不静默选一个）
        let command = match args.get("command") {
            None | Some(serde_json::Value::Null) => None,
            Some(serde_json::Value::String(c)) => Some(c.as_str()),
            Some(_) => return Ok(err("bad_command", "command 需要是字符串")),
        };
        let mcp = match args.get("mcp") {
            None | Some(serde_json::Value::Null) => None,
            Some(v) => Some(v),
        };
        let probe = match (command, mcp) {
            (Some(_), Some(_)) => {
                return Ok(err(
                    "both_probes",
                    "command 和 mcp 只能给一个（两种探针互斥）",
                ))
            }
            (None, None) => {
                return Ok(err(
                    "missing_probe",
                    "watchdog_start 需要 command 或 mcp 之一（二选一）",
                ))
            }
            (Some(command), None) => watchdog::Probe::Command(command.to_string()),
            (None, Some(m)) => match parse_mcp_probe(m) {
                Ok(p) => watchdog::Probe::McpTool(p),
                Err(e) => return Ok(e),
            },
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
            probe,
            match_regex: match_regex.to_string(),
            interval_secs: interval,
            timeout_secs: timeout,
        };
        match watchdog::start(params, notifier_or_noop(), self.probe.clone(), agent) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watchdog_probe::HostMcpProbe;
    use ides_core::tool::Tool;
    use std::sync::Mutex;

    fn parse_err(out: &str) -> serde_json::Value {
        serde_json::from_str(out).expect("回给 agent 的应是 JSON")
    }

    #[tokio::test]
    async fn watchdog_start_command和mcp都不给要报错() {
        let tool = WatchdogStartTool::new(Some("t1"));
        let out = tool
            .call(r#"{"tag":"x","matchRegex":"^ok$"}"#)
            .await
            .unwrap();
        assert_eq!(parse_err(&out)["error"], "missing_probe", "{out}");
    }

    #[tokio::test]
    async fn watchdog_start_command和mcp都给要报错() {
        let tool = WatchdogStartTool::new(Some("t1"));
        let out = tool
            .call(
                r#"{"tag":"x","matchRegex":"^ok$","command":"echo ok","mcp":{"server":"meshy","tool":"get_task"}}"#,
            )
            .await
            .unwrap();
        assert_eq!(parse_err(&out)["error"], "both_probes", "{out}");
    }

    #[tokio::test]
    async fn watchdog_start_mcp缺server或tool各报各的() {
        let tool = WatchdogStartTool::new(Some("t1"));
        let out = tool
            .call(r#"{"tag":"x","matchRegex":"^ok$","mcp":{"tool":"get_task"}}"#)
            .await
            .unwrap();
        assert_eq!(parse_err(&out)["error"], "missing_mcp_server", "{out}");

        let out = tool
            .call(r#"{"tag":"x","matchRegex":"^ok$","mcp":{"server":"meshy"}}"#)
            .await
            .unwrap();
        assert_eq!(parse_err(&out)["error"], "missing_mcp_tool", "{out}");
    }

    /// 没装 MCP 调用口时：如实说「没有 MCP 能力」，不是「没有这个 server」。
    #[tokio::test]
    async fn watchdog_start_没有mcp能力_mcp探针明确拒() {
        let tool = WatchdogStartTool::new(Some("t1")); // 没 with_mcp_probe
        let out = tool
            .call(
                r#"{"tag":"mcp-noaccess","matchRegex":"^SUCCEEDED$","mcp":{"server":"meshy","tool":"get_task"}}"#,
            )
            .await
            .unwrap();
        let e = parse_err(&out);
        assert_eq!(e["error"], "start_failed", "{out}");
        let msg = e["message"].as_str().unwrap();
        assert!(msg.contains("MCP 能力"), "{msg}");
    }

    /// 装了调用口 + 空 manager：授权判据先挡住（没有这个 server）——
    /// 走通 tool → core → McpProbeCaller → authorize 整条路。
    #[tokio::test]
    async fn watchdog_start_装了调用口_不存在的server被拒() {
        let tool = WatchdogStartTool::new(Some("t1")).with_mcp_probe(Arc::new(HostMcpProbe::new(
            "t1",
            Arc::new(Mutex::new(crate::mcp_registry::McpRegistry::new())),
            Arc::new(Mutex::new(legion_core::McpManager::new())),
        )));
        let out = tool
            .call(
                r#"{"tag":"mcp-noserver","matchRegex":"^SUCCEEDED$","mcp":{"server":"nope","tool":"get_task"}}"#,
            )
            .await
            .unwrap();
        let e = parse_err(&out);
        assert_eq!(e["error"], "start_failed", "{out}");
        let msg = e["message"].as_str().unwrap();
        assert!(msg.contains("没有这个 server"), "{msg}");
    }
}
