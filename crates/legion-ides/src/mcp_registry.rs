//! **MCP 注册表** —— 「这个 agent 当前拥有哪些 MCP server」。
//!
//! # 它解决什么问题
//!
//! 之前：`ready_mounts()` 把**所有 Ready 的 server 挂给所有 agent**。
//!
//! ```text
//! // ❌ 删掉的写法
//! let ready: Vec<String> = mcp.list().filter(|s| s.is_ready()).collect();
//! ready.iter().filter_map(|id| mcp.mount(id).ok()).collect()
//! ```
//!
//! 后果：秒表一启动（`registerDemoServers` 里「注册完立刻 start」），
//! **t1、t2、所有人都拿到秒表工具** —— 哪怕根本没打开过那个工作台 tab。
//!
//! 这违反了两条既有设计：
//!
//! 1. **工作台属于会话**：打开 tab 即注册 / 关掉即卸载（AGENTS.md）
//! 2. **工具名不撞**：两个 agent 各挂一个同名 server 会出重名工具
//!
//! # ⭐ 核心概念分离：注册 ≠ 生效
//!
//! | 概念 | 含义 | 存在哪 |
//! |---|---|---|
//! | **注册**（本模块） | 这个 agent **当前拥有**这些 server | `HashMap<agentId, HashSet<serverId>>` |
//! | **生效** | toolset 里**真的能调** | `ToolSet`，**只在 turn 开始变** |
//!
//! > 「注册≠已经 toolset.add 进去了。只是说明这个 agent 当前拥有这些 mcp，
//! >  turn 启动的时候才加 toolset。」—— 煊 2026-11-02
//!
//! ## 为什么要分
//!
//! | 如果不分（实时改 toolset） | 分了之后 |
//! |---|---|
//! | turn 中间开关 tab ⇒ **当前 turn 的工具集变** | 当前 turn **完全不受影响** |
//! | `tools` 数组反复变 ⇒ **prompt cache 反复失效** | 一个 turn 内只变一次（TurnStart）|
//! | 开关 tab 可能跟 turn 抢跑 | **不抢跑**，对齐只发生在 turn 边界 |
//!
//! ⚠️ **cache 这条有硬依据**：`tools` 数组在 hashed request prefix 的**最前面**，
//! 改它——哪怕只增删一个工具——整个 prefix 就变了，**cache 全废**。
//! （Anthropic 的 `tool_addition` / `tool_removal` 也因此定在 **turn 之间**。）
//!
//! # ⭐ 三类 MCP 一视同仁
//!
//! 这个注册表**不区分** server 的类型：
//!
//! | 类型 | 怎么进注册表 |
//! |---|---|
//! | **内置 MCP App**（秒表） | 打开工作台 tab |
//! | **第三方 MCP App** | 打开工作台 tab |
//! | **侧载 MCP**（无 UI） | 将来由 MCP hub / agent 配置（#133）|
//!
//! ⇒ **挂载环节完全不区分。** 都是「查注册表 → `manager.mount(id)` → 装工具」。
//!
//! > 「如果我们的设计无法涵盖 mcp、mcp app（builtin）、mcp app（3party），
//! >  那我们的设计就有点问题了。」—— 煊 2026-11-02
//!
//! 判断「是不是工作台」只是**一个标记**（有 UI + `isWorkbench`），
//! **不影响挂载**。
//!
//! # ⚠️ 它不管什么
//!
//! - **不管 server 生命周期**（起来/停掉/重建）—— 那是 `McpManager` 的事
//! - **不管持久化** —— pin 持久化（#172）将来是「启动时往这里塞」
//! - **不管授权** —— 授权表管「许不许调」，这里管「有没有」

use std::collections::{HashMap, HashSet};

/// 「哪个 agent 拥有哪些 MCP server」。
///
/// ⚠️ **内存态**。持久化（pin 死）是另一个问题（#172），
/// 将来是「启动时读配置往这里塞」。
#[derive(Debug, Default)]
pub struct McpRegistry {
    by_agent: HashMap<String, HashSet<String>>,
}

impl McpRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册：这个 agent 拥有这个 server（幂等）。
    ///
    /// ⚠️ **只是记一笔，不动 toolset。** 生效在 turn 开始（见 `WorkbenchRefreshHook`）。
    pub fn attach(&mut self, agent_id: &str, server_id: &str) {
        self.by_agent
            .entry(agent_id.to_string())
            .or_default()
            .insert(server_id.to_string());
    }

    /// 注销。返回「本来有吗」——
    ///
    /// ⚠️ 返回值不是装饰：调用方靠它区分「真关掉了」和「本来就没开」。
    /// 不返回的话，前端关一个没开的 tab 也显示成功，出问题查不出来。
    pub fn detach(&mut self, agent_id: &str, server_id: &str) -> bool {
        self.by_agent
            .get_mut(agent_id)
            .map(|s| s.remove(server_id))
            .unwrap_or(false)
    }

    /// 这个 agent 拥有哪些 server（**排序过**，输出稳定）。
    ///
    /// ⚠️ 排序是为了让「同样的注册表两次调用结果一样」——
    /// `HashSet` 的顺序是随机的，不排会让日志/测试难比对。
    pub fn servers_of(&self, agent_id: &str) -> Vec<String> {
        let mut v: Vec<String> = self
            .by_agent
            .get(agent_id)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default();
        v.sort();
        v
    }

    /// 有任何一个 agent 在用它吗（⚠️ 将来「server 能不能停」要用这个）
    pub fn is_referenced(&self, server_id: &str) -> bool {
        self.by_agent.values().any(|s| s.contains(server_id))
    }

    /// server 被删时清干净（不留悬空引用）
    /// 把某个 server 从**所有** agent 的清单里删掉，返回**从几个 agent 身上摘下来**。
    ///
    /// ⚠️ 删一个 server 是**全局动作**（`legion_mcp` 的 `remove` 用它）——
    /// 只删「我」那一份会留下别人的悬空引用（他们的工具会指向一个不存在的 server）。
    ///
    /// 返回值给 `remove` 用来如实报告「影响了几个 agent」，不是给人看的装饰。
    pub fn forget_server(&mut self, server_id: &str) -> usize {
        let mut n = 0;
        for set in self.by_agent.values_mut() {
            if set.remove(server_id) {
                n += 1;
            }
        }
        n
    }

    /// 全部清掉（agent 销毁时）
    pub fn forget_agent(&mut self, agent_id: &str) {
        self.by_agent.remove(agent_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_是幂等的() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch");
        r.attach("t1", "stopwatch");
        assert_eq!(r.servers_of("t1"), vec!["stopwatch"]);
    }

    /// ⭐ 核心：两个 agent 的注册表互不影响
    #[test]
    fn 两个_agent_互不影响() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch");
        r.attach("t2", "excalidraw");

        assert_eq!(r.servers_of("t1"), vec!["stopwatch"]);
        assert_eq!(r.servers_of("t2"), vec!["excalidraw"]);

        r.detach("t1", "stopwatch");
        assert!(r.servers_of("t1").is_empty());
        assert_eq!(r.servers_of("t2"), vec!["excalidraw"], "t2 不该受影响");
    }

    #[test]
    fn detach_返回本来有没有() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch");
        assert!(r.detach("t1", "stopwatch"), "本来有 ⇒ true");
        assert!(!r.detach("t1", "stopwatch"), "本来没有 ⇒ false");
        assert!(
            !r.detach("没这个 agent", "stopwatch"),
            "没这个 agent ⇒ false"
        );
    }

    #[test]
    fn 没注册过的_agent_给空列表() {
        let r = McpRegistry::new();
        assert!(r.servers_of("ghost").is_empty());
    }

    #[test]
    fn servers_of_排序稳定() {
        let mut r = McpRegistry::new();
        for s in ["zebra", "alpha", "mike"] {
            r.attach("t1", s);
        }
        // HashSet 顺序随机 ⇒ 必须排序才能断言
        assert_eq!(r.servers_of("t1"), vec!["alpha", "mike", "zebra"]);
    }

    #[test]
    fn is_referenced_看所有_agent() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch");
        r.attach("t2", "stopwatch");
        assert!(r.is_referenced("stopwatch"));
        assert!(!r.is_referenced("nobody"));

        r.detach("t1", "stopwatch");
        assert!(r.is_referenced("stopwatch"), "t2 还有 ⇒ 仍被引用");
        r.detach("t2", "stopwatch");
        assert!(!r.is_referenced("stopwatch"));
    }

    #[test]
    fn forget_server_清掉所有悬空引用() {
        let mut r = McpRegistry::new();
        r.attach("t1", "stopwatch");
        r.attach("t2", "stopwatch");
        r.forget_server("stopwatch");
        assert!(r.servers_of("t1").is_empty());
        assert!(r.servers_of("t2").is_empty());
    }
}
