//! **watchdog 的 MCP tool 探针**（#1645）—— 宿主替 agent 反复调一个 MCP tool，命中才叫醒。
//!
//! # 它在整条链的哪一环
//!
//! ```text
//! watchdog 轮询线程（legion-core::processes::watchdog）
//!   → McpProbeCaller::call_tool（port，定义在 core）
//!      → 这个实现：① 授权判定 → ② call_tool_shared（短锁拿句柄 → 锁外调）
//! ```
//!
//! # ⚠️ 为什么要在这里判权（不能直接调 `call_tool_shared`）
//!
//! agent 平时能调哪些 MCP tool，是靠 attach 把它们放进自己的 `ToolSet` 拦住的
//! （`WorkbenchRefreshHook` 按 `McpRegistry` 装）。**watchdog 在宿主进程内直调，
//! 绕过了那道门** —— 所以授权必须在这里重判一次。
//!
//! 判据（煊 2026-12-20 拍板 A，**只准公共 + 发起 agent 自己 attach 的，其余拒**）：
//! - **公共 server**（`owner=None`）→ 放行；若该 agent 对它有 attach 规则，还要过 filter
//! - **私有 server** 且 owner 不是该 agent → 拒
//! - **私有 server** 且 owner 是该 agent → 只有本人 attach 了才放行（同样过 filter）
//! - 没有这个 server → 拒

use std::sync::{Arc, Mutex};

use serde_json::Value;

use legion_core::domain::mcp::{McpError, ToolFilter};
use legion_core::mcp::manager::call_tool_shared;
use legion_core::ports::{McpProbeCaller, ProbeCallError};
use legion_core::McpManager;

use crate::mcp_registry::McpRegistry;

/// 授权判据（纯函数，单测守着）。
///
/// `owner`：`McpManager::owner_of` 的原样结果 ——
/// `None` = 没这个 server；`Some(None)` = 公共；`Some(Some(x))` = x 的私有。
/// `filter`：`McpRegistry::filter_of(agent, server)` 的原样结果（`None` = 没 attach）。
pub fn authorize(
    owner: Option<Option<&str>>,
    agent: &str,
    filter: Option<&ToolFilter>,
    server: &str,
    tool: &str,
) -> Result<(), String> {
    let Some(owner) = owner else {
        return Err(format!("没有这个 server：{server}"));
    };
    if let Some(o) = owner {
        if o != agent {
            return Err(format!(
                "{server} 是 {o} 的私有 server，不能借 watchdog 调用（watchdog 只能调公共的，或你自己 attach 的）"
            ));
        }
    }
    match filter {
        Some(f) => {
            if !f.allows(tool) {
                return Err(format!(
                    "你 attach {server} 时的过滤规则不允许 {tool}（include / exclude 挡掉了）"
                ));
            }
            Ok(())
        }
        None => {
            // 公共的：没 attach 也放行（谁都能 attach 它，watchdog 调它没多开一扇门）
            // 私有的（owner 已是本人）：没 attach 就不放 —— 「自己 attach 的」才是那道门
            if owner.is_none() {
                Ok(())
            } else {
                Err(format!(
                    "{server} 是你自己的私有 server，但你还没 attach 它 —— 先 legion_mcp attach 再起 watchdog"
                ))
            }
        }
    }
}

/// 生产实现：`agent` 构造时绑死（同 watchdog 的归属门）。
pub struct HostMcpProbe {
    agent: String,
    registry: Arc<Mutex<McpRegistry>>,
    manager: Arc<Mutex<McpManager>>,
}

impl HostMcpProbe {
    pub fn new(
        agent: impl Into<String>,
        registry: Arc<Mutex<McpRegistry>>,
        manager: Arc<Mutex<McpManager>>,
    ) -> Self {
        Self {
            agent: agent.into(),
            registry,
            manager,
        }
    }
}

impl McpProbeCaller for HostMcpProbe {
    fn call_tool(&self, server: &str, tool: &str, args: &Value) -> Result<Value, ProbeCallError> {
        // ① 授权：两把短锁（owner、attach 规则），各自立刻放
        let owner = {
            let mgr = self.manager.lock().map_err(|_| {
                ProbeCallError::Fatal("MCP manager 锁中毒（之前有次调用 panic 了）".to_string())
            })?;
            mgr.owner_of(server).map(|o| o.map(str::to_string))
        };
        let filter = {
            let reg = self
                .registry
                .lock()
                .map_err(|_| ProbeCallError::Fatal("MCP registry 锁中毒".to_string()))?;
            reg.filter_of(&self.agent, server).cloned()
        };
        authorize(
            owner.as_ref().map(|o| o.as_deref()),
            &self.agent,
            filter.as_ref(),
            server,
            tool,
        )
        .map_err(ProbeCallError::Fatal)?;

        // ② 真调 —— call_tool_shared：短锁拿句柄 → 锁外调 → 需要时短锁救一次
        call_tool_shared(&self.manager, server, tool, args.clone()).map_err(classify)
    }
}

/// 把 `McpError` 分成「永久失败」与「这一拍没成」。
///
/// - `Timeout` / `Transport`：这一拍没拿到（慢 ≠ 坏 / 网络抖动），下一拍接着试
/// - 其余（`Protocol` / `NoSuchServer` / `Unsupported` / `Spawn` / `Handshake` / `NeedsAuth`）：
///   接着轮询也解决不了 ⇒ 失败终局
///
/// ⚠️ 靠**类型**分，不靠文案（同 `McpError::is_timeout` 的纪律）。
fn classify(e: McpError) -> ProbeCallError {
    match e {
        McpError::Timeout { .. } | McpError::Transport(_) => {
            ProbeCallError::Transient(e.to_string())
        }
        other => ProbeCallError::Fatal(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tf(include: &[&str], exclude: &[&str]) -> ToolFilter {
        ToolFilter {
            include: include.iter().map(|s| s.to_string()).collect(),
            exclude: exclude.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn 公共server_未attach也放行() {
        assert!(authorize(Some(None), "t1", None, "meshy", "get_task").is_ok());
    }

    #[test]
    fn 公共server_attach了还要过filter() {
        let f = tf(&["get_task"], &[]);
        assert!(authorize(Some(None), "t1", Some(&f), "meshy", "get_task").is_ok());
        let err = authorize(Some(None), "t1", Some(&f), "meshy", "text_to_3d")
            .expect_err("filter 不允许的 tool 要拒");
        assert!(err.contains("过滤规则不允许"), "{err}");

        // exclude 永远优先
        let f = tf(&["get_task"], &["get_task"]);
        assert!(authorize(Some(None), "t1", Some(&f), "meshy", "get_task").is_err());
    }

    #[test]
    fn 私有server_别人的_拒() {
        let err = authorize(Some(Some("t2")), "t1", None, "s", "whatever")
            .expect_err("别人的私有 server 要拒");
        assert!(err.contains("私有 server") && err.contains("t2"), "{err}");
        // 就算 t1 自己 attach 了别人的私有 server 也不放（owner 先挡）
        let f = tf(&[], &[]);
        assert!(authorize(Some(Some("t2")), "t1", Some(&f), "s", "whatever").is_err());
    }

    #[test]
    fn 私有server_自己的_必须attach才放行() {
        let err = authorize(Some(Some("t1")), "t1", None, "s", "whatever")
            .expect_err("自己私有但没 attach 要拒");
        assert!(err.contains("还没 attach"), "{err}");

        let f = tf(&[], &[]);
        assert!(authorize(Some(Some("t1")), "t1", Some(&f), "s", "whatever").is_ok());
    }

    #[test]
    fn 没有这个server_拒() {
        let err = authorize(None, "t1", None, "nope", "get_task").expect_err("要拒");
        assert!(err.contains("没有这个 server"), "{err}");
    }

    /// 真实现：空 manager 上调用 → 授权判据先挡住（Fatal），不会跑去真的 call。
    #[test]
    fn host_mcp_probe_没这个server_fatal拒() {
        let probe = HostMcpProbe::new(
            "t1",
            Arc::new(Mutex::new(McpRegistry::new())),
            Arc::new(Mutex::new(McpManager::new())),
        );
        let err = probe
            .call_tool("nope", "get_task", &serde_json::json!({}))
            .expect_err("空 manager 上要拒");
        assert!(
            matches!(&err, ProbeCallError::Fatal(m) if m.contains("没有这个 server")),
            "{err:?}"
        );
    }

    #[test]
    fn classify_超时传输是临时_其余永久() {
        assert!(matches!(
            classify(McpError::Timeout {
                detail: "x".into(),
                streak: None
            }),
            ProbeCallError::Transient(_)
        ));
        assert!(matches!(
            classify(McpError::Transport("conn reset".into())),
            ProbeCallError::Transient(_)
        ));
        assert!(matches!(
            classify(McpError::Protocol("no such tool".into())),
            ProbeCallError::Fatal(_)
        ));
        assert!(matches!(
            classify(McpError::NoSuchServer("s".into())),
            ProbeCallError::Fatal(_)
        ));
    }
}
