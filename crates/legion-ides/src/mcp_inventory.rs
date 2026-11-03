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

use legion_core::sensing::{McpEntry, McpInventorySource, McpState};

use crate::mcp_registry::McpRegistry;

/// 生产实现：注册表给「有哪些」，启动器给「什么状态」。
pub struct RegistryInventory {
    pub registry: Arc<Mutex<McpRegistry>>,
    pub manager: Arc<Mutex<legion_core::McpManager>>,
}

impl McpInventorySource for RegistryInventory {
    fn inventory(&self, agent_id: &str) -> Vec<McpEntry> {
        // ── ① 先拿 id 列表（**短锁**：拷完就放，别攥着去查状态）──
        //
        // ⚠️ 顺序已经由 `servers_of` 排好（它内部 sort）。
        //    HUD 的顺序稳定性靠它，这里不许再动。
        let ids = match self.registry.lock() {
            Ok(g) => g.servers_of(agent_id),
            Err(e) => {
                tracing::warn!(
                    target: "legion::sensing",
                    "注册表锁中毒，HUD 里的 MCP 清单这次是空的：{e}"
                );
                return vec![];
            }
        };

        if ids.is_empty() {
            return vec![];
        }

        // ── ② 逐个查状态（可能长一点，但每个都是哈希查找）──
        let manager = match self.manager.lock() {
            Ok(g) => g,
            Err(e) => {
                // ⚠️ 这次不返回空 —— 「有哪些」至少是真实信息。
                //    状态全部降级成 `stopped` 会让 agent 以为都停了（假红灯），
                //    但比「什么都没有」更接近真相：**它确实拥有这些 server**。
                tracing::warn!(
                    target: "legion::sensing",
                    "MCP manager 锁中毒，HUD 里的状态一律按 stopped 报：{e}"
                );
                return ids
                    .into_iter()
                    .map(|id| McpEntry {
                        id,
                        state: McpState::Stopped,
                    })
                    .collect();
            }
        };

        ids.into_iter()
            .map(|id| {
                // ⚠️ 查不到状态 ⇒ `stopped`（**注册了但没起**，这是准确描述，
                //    不是编的）。`McpManager::status` 对不存在的 id 返回 None。
                let state = manager
                    .status(&id)
                    .map(McpState::from_status)
                    .unwrap_or(McpState::Stopped);
                McpEntry { id, state }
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
                        id,
                        state: McpState::Stopped,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::McpManager;

    fn registry_with(agent: &str, servers: &[&str]) -> Arc<Mutex<McpRegistry>> {
        let mut r = McpRegistry::new();
        for s in servers {
            r.attach(agent, s);
        }
        Arc::new(Mutex::new(r))
    }

    #[test]
    fn 空注册表给空清单() {
        let inv = RegistryInventory {
            registry: Arc::new(Mutex::new(McpRegistry::new())),
            manager: Arc::new(Mutex::new(McpManager::new())),
        };
        assert!(inv.inventory("t1").is_empty());
    }

    /// ⭐ 注册了但没起 ⇒ `stopped`（**不是 failed，也不是 ready**）
    #[test]
    fn 注册了但没起是_stopped() {
        let inv = RegistryInventory {
            registry: registry_with("t1", &["stopwatch"]),
            manager: Arc::new(Mutex::new(McpManager::new())),
        };
        let entries = inv.inventory("t1");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].id, "stopwatch");
        assert_eq!(
            entries[0].state,
            McpState::Stopped,
            "没 register 进 manager ⇒ 查不到状态 ⇒ stopped"
        );
    }

    /// ⭐ 两个 agent 各看各的（不许串）
    #[test]
    fn 两个_agent_的清单互不影响() {
        let registry = registry_with("t1", &["stopwatch"]);
        registry.lock().unwrap().attach("t2", "excalidraw");

        let inv = RegistryInventory {
            registry,
            manager: Arc::new(Mutex::new(McpManager::new())),
        };

        let t1: Vec<String> = inv.inventory("t1").into_iter().map(|e| e.id).collect();
        let t2: Vec<String> = inv.inventory("t2").into_iter().map(|e| e.id).collect();
        assert_eq!(t1, vec!["stopwatch"]);
        assert_eq!(t2, vec!["excalidraw"]);
    }

    /// ⚠️ 顺序稳定（`servers_of` 排过序）—— HUD 的缓存靠它
    #[test]
    fn 顺序是排好的() {
        let inv = RegistryInventory {
            registry: registry_with("t1", &["zebra", "alpha", "mike"]),
            manager: Arc::new(Mutex::new(McpManager::new())),
        };
        let ids: Vec<String> = inv.inventory("t1").into_iter().map(|e| e.id).collect();
        assert_eq!(ids, vec!["alpha", "mike", "zebra"]);
    }
}
