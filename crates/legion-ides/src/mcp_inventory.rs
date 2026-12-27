//! **MCP 清单源** —— 把注册表 + 启动器接到 HUD 上（issue #173）。
//!
//! ## 它做什么
//!
//! `McpRegistry` 知道「这个 agent 拥有哪些 server」，`McpManager` 知道
//! 「每个 server 什么状态」。HUD 要的是**这两件事拼起来**：
//!
//! ```text
//! mcp: tdesign (ready, 5 tools), gitea (stopped), github (failed: connection refused)
//! ```
//!
//! ## ⚠️ 为什么要单独一个文件
//!
//! 判据：**core 不许认识 ides**（方向反了就废）。
//!
//! `Sensor` / `McpInventorySource` 在 `legion-core`（好单测），
//! `McpRegistry` 在本 crate，`McpManager` 在 core —— 只有这里同时认识三者。
//! 这正是适配层该干的事：**只翻译，不决策**。
//!
//! ## ⚠️ 两把锁，都可能中毒
//!
//! `Sensor::read` 的契约是「**不许 panic、不许阻塞太久**」。
//! 所以两处 `lock()` 都不 `unwrap()` —— 中毒时返回空 + warn，
//! 而不是把整个 turn 炸掉。
//!
//! 判据：**HUD 少一行是可恢复的，turn 崩了不是。**

use std::sync::{Arc, Mutex};

use legion_core::domain::mcp::McpServerStatus;
use legion_core::sensing::{McpEntry, McpInventorySource, McpState};

use crate::mcp_registry::McpRegistry;

/// 生产实现：manager 给「有哪些 + 什么状态」，注册表给「我挂了几个」。
///
/// ## ⚠️ 必须列**全部**已注册的 server，不能只列我挂的
///
/// 之前只走 `servers_of(agent_id)` ⇒ HUD 里根本看不到「存在但我没挂」的 server，
/// agent 就永远不知道它可以去 attach。而“能看到就一定能 attach”是这套设计的前提。
///
/// ⇒ 清单从 **manager**（全部注册）来，「挂没挂」从 **registry** 来。
pub struct RegistryInventory {
    pub registry: Arc<Mutex<McpRegistry>>,
    pub manager: Arc<Mutex<legion_core::McpManager>>,
}

impl McpInventorySource for RegistryInventory {
    fn inventory(&self, agent_id: &str) -> Vec<McpEntry> {
        // ── ① 先拿「这个 agent 挂了哪些」（**短锁**：拷完就放）──
        //
        // ⚠️ 注册表锁中毒时**返回空**，不是降级成「全都没挂」——
        //    `0 attach` 现在是核心信号，报错了会让 agent 以为要重新挂一遍（假红灯）。
        //    返回空 ⇒ `compose` 给 `None` ⇒ **这一轮不注入**，比注入错的强。
        let attached_ids: std::collections::HashSet<String> = match self.registry.lock() {
            Ok(g) => g.servers_of(agent_id).into_iter().collect(),
            Err(e) => {
                tracing::warn!(
                    target: "legion::sensing",
                    "注册表锁中毒，HUD 里的 MCP 清单这次是空的：{e}"
                );
                return vec![];
            }
        };

        // ── ② 全部已注册的 server + 各自状态（可能长一点，但每个都是哈希查找）──
        //
        // ⚠️ 顺序已由 `McpManager::list` 排好（内部按 id sort）。
        //    HUD 的顺序稳定性靠它，这里不许再动。
        let manager = match self.manager.lock() {
            Ok(g) => g,
            Err(e) => {
                // ⚠️ 这次不返回空 —— 「有哪些」至少是真实信息。
                //    状态降级成 `stopped` 会让 agent 以为都停了（假红灯），
                //    但比「什么都没有」更接近真相：**它确实拥有这些 server**。
                tracing::warn!(
                    target: "legion::sensing",
                    "MCP manager 锁中毒，HUD 里的状态一律按 stopped 报：{e}"
                );
                return attached_ids
                    .into_iter()
                    .map(|id| McpEntry {
                        description: None,
                        title: None,
                        id,
                        state: McpState::Stopped,
                        attached: 0,
                        // 拿不到状态 ⇒ 更拿不到 description / title / tools（没握手）
                        // ⚠️ 也拿不到 owner（锁中毒，读不到 cfg）—— none 是如实，不是「公共」
                        owner: None,
                        tools: vec![],
                    })
                    .collect();
            }
        };

        manager
            .list()
            .into_iter()
            .map(|(id, _cfg, status)| {
                // ⭐ description / title 要在投影**之前**取 —— `from_status` 之后拿不到 cap 了
                //    （它们是 server 的静态属性，不是连接状态；只有 Ready 才有）
                //
                // ⚠️ 两个都取，**不在这里合并**：`McpEntry` 如实分开存，
                //    fallback 优先序（description → title）是显示层的事。
                let (description, title, tools) = match status {
                    McpServerStatus::Ready(cap) => (
                        cap.description.clone(),
                        cap.title.clone(),
                        // ⭐⭐ 工具名 + 一行说明（#563）—— 只给小 server 用（见
                        // `MAX_TOOLS_INLINE`），但**这里不筛**：筛是显示层的事，
                        // `McpEntry` 如实存“这个 server 到底有哪些工具”。
                        cap.tools
                            .iter()
                            .map(|t| legion_core::sensing::ToolBrief {
                                name: t.name.clone(),
                                description: t.description.clone(),
                            })
                            .collect(),
                    ),
                    _ => (None, None, vec![]),
                };
                let state = McpState::from_status(status);
                // ⚠️ `attach` 现在是 **server 粒度**（`mcp_registry.rs` 的
                //    `by_agent: HashMap<agent, HashSet<server_id>>` 连装工具名的
                //    字段都没有）⇒ 要么 0、要么全量。
                //    ⚠️ 等 attach 支持工具级 glob 后，这里要换成真实计数，
                //    而不是「挂了就=全量」（否则 HUD 会报一个不存在的数字）。
                let attached = if attached_ids.contains(id) {
                    state.attached_count()
                } else {
                    0
                };
                McpEntry {
                    description,
                    title,
                    id: id.to_string(),
                    state,
                    attached,
                    // ⭐ 归属：`None` = 公共（客厅），`Some(x)` = x 的私人
                    owner: _cfg.owner.clone(),
                    tools,
                }
            })
            .collect()
    }
}

/// 只读注册表、不查状态的降级版（**测试用**）。
///
/// ⚠️ 生产**必须**用 [`RegistryInventory`] —— 这个版本所有 server 都显示
/// `stopped`，agent 永远看不到 `failed: <why>`（issue #173 判据 A 的那一档）。
#[cfg(test)]
pub struct RegistryOnlyInventory {
    pub registry: Arc<Mutex<McpRegistry>>,
}

#[cfg(test)]
impl McpInventorySource for RegistryOnlyInventory {
    fn inventory(&self, agent_id: &str) -> Vec<McpEntry> {
        self.registry
            .lock()
            .map(|g| {
                g.servers_of(agent_id)
                    .into_iter()
                    .map(|id| McpEntry {
                        description: None,
                        title: None,
                        id,
                        state: McpState::Stopped,
                        attached: 0,
                        // ⚠️ 这个 impl 只读 registry、不读 manager ⇒ 拿不到 owner / tools
                        owner: None,
                        tools: vec![],
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::domain::mcp::{McpServerConfig, McpTransport};
    use legion_core::McpManager;

    fn registry_with(agent: &str, servers: &[&str]) -> Arc<Mutex<McpRegistry>> {
        let mut r = McpRegistry::new();
        for s in servers {
            r.attach(agent, s, legion_core::domain::mcp::ToolFilter::default());
        }
        Arc::new(Mutex::new(r))
    }

    /// 造一个**真注册了**这些 server 的 manager。
    ///
    /// ⚠️ 必须真 register —— 清单现在从 manager（全部注册）来，
    /// 空 manager ⇒ 清单永远空，跟「注册表里挂了几条」无关。
    fn manager_with(ids: &[&str]) -> Arc<Mutex<McpManager>> {
        let mut m = McpManager::new();
        for id in ids {
            m.register(McpServerConfig {
                icon: None,
                dgc_credential: false,

                owner: None,
                tools_filter: Default::default(),
                enabled: true,
                id: (*id).to_string(),
                name: (*id).to_string(),
                transport: McpTransport::Http {
                    url: "http://127.0.0.1:1/mcp".to_string(),
                    headers: vec![],
                },
            })
            .expect("register 不该失败");
        }
        Arc::new(Mutex::new(m))
    }

    #[test]
    fn 空注册表给空清单() {
        let inv = RegistryInventory {
            registry: Arc::new(Mutex::new(McpRegistry::new())),
            manager: Arc::new(Mutex::new(McpManager::new())),
        };
        assert!(inv.inventory("t1").is_empty());
    }

    /// ⭐ 注册了但没起 ⇒ `stopped` + `0 attach`（**不是 failed，也不是 ready**）
    #[test]
    fn 注册了但没起是_stopped() {
        let inv = RegistryInventory {
            registry: registry_with("t1", &["stopwatch"]),
            manager: manager_with(&["stopwatch"]),
        };
        let entries = inv.inventory("t1");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "stopwatch");
        assert_eq!(entries[0].state, McpState::Stopped);
        assert_eq!(
            entries[0].attached, 0,
            "没起就是一个工具也没拿到 —— 报非 0 会让 agent 以为手上真有了"
        );
    }

    /// ⭐⭐ **没挂的 server 也必须出现在清单里**（`0 attach`）。
    ///
    /// 这是 2026-11-09 那条修正的核心：只列「我挂了的」⇒ agent 永远
    /// 不知道还有别的可以挂（“attach 之前是盲的”）。
    #[test]
    fn 没挂的_server_也列出来并报_0_attach() {
        let inv = RegistryInventory {
            registry: Arc::new(Mutex::new(McpRegistry::new())), // t1 什么都没挂
            manager: manager_with(&["never-attached"]),
        };
        let entries = inv.inventory("t1");
        assert_eq!(entries.len(), 1, "没挂也得看得见");
        assert_eq!(entries[0].id, "never-attached");
        assert_eq!(entries[0].attached, 0);
    }

    /// ⚠️ **语义 2026-11-09 变了**：清单是 legion 的共享资源 ⇒ 两个 agent
    /// 看到**同一份** server 列表。各看各的是 `attach` 计数
    /// （纯函数在 core 的 `attached_count_only_counts_when_ready` 验）。
    #[test]
    fn 清单共享_按_id_排序() {
        let registry = registry_with("t1", &["stopwatch"]);
        registry.lock().unwrap().attach(
            "t2",
            "excalidraw",
            legion_core::domain::mcp::ToolFilter::default(),
        );

        let inv = RegistryInventory {
            registry,
            manager: manager_with(&["stopwatch", "excalidraw"]),
        };

        let t1: Vec<String> = inv.inventory("t1").into_iter().map(|e| e.id).collect();
        let t2: Vec<String> = inv.inventory("t2").into_iter().map(|e| e.id).collect();
        assert_eq!(t1, vec!["excalidraw", "stopwatch"], "共享且按 id 排序");
        assert_eq!(t2, vec!["excalidraw", "stopwatch"]);
    }

    /// ⚠️ 顺序稳定（`McpManager::list` 排过序）—— HUD 的缓存靠它
    #[test]
    fn 顺序是排好的() {
        let inv = RegistryInventory {
            registry: registry_with("t1", &["zebra", "alpha", "mike"]),
            manager: manager_with(&["zebra", "alpha", "mike"]),
        };
        let ids: Vec<String> = inv.inventory("t1").into_iter().map(|e| e.id).collect();
        assert_eq!(ids, vec!["alpha", "mike", "zebra"]);
    }
}
