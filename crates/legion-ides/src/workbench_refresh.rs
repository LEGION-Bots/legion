//! **turn 开始时刷新 MCP toolset** —— 「注册 ≠ 生效」的那道闸。
//!
//! # 它干什么
//!
//! ```text
//! Stage::TurnStart
//!   ① 把 ToolSet 里所有 `mcp_*` 工具删掉（平台工具不动）
//!   ② 按 McpRegistry 重新装一遍（该 agent 拥有的那些 server）
//! ```
//!
//! # ⚠️ 为什么必须是 turn 边界（不是 submit、不是事件实时）
//!
//! ## ① `submit` ≠ turn 开始
//!
//! `AgentHost::submit` 只是**往队列投一条 Input，立刻返回**。
//! agent 正忙时消息**只是排队** —— 此时改 toolset 就是改在**当前 turn 中间**。
//!
//! ## ② 改 `tools` 会废掉整个 prompt cache
//!
//! `tools` 数组在 hashed request prefix 的**最前面**。改它——哪怕只增删一个工具——
//! prefix 字节就变了，**cache 全废**（tools + system + 全部历史，按全价重算）。
//!
//! Anthropic 的 `tool_addition` / `tool_removal` 也因此定在 **turn 之间**。
//!
//! ## ③ 但 turn 内重读 specs 是事实
//!
//! `run_loop → loop { run_iteration → ask_llm → self.tools.specs() }`
//! —— specs **每个 iter 都重读**。
//!
//! ⇒ 如果在 turn 中间改表，**下一个 iter 就会看到新工具**，而 LLM 的上下文里
//! 还带着上一轮基于旧 schema 生成的 tool_calls。这是**错位**。
//!
//! （`exec_tools` 拿到已移除的工具会报「未知工具」而不 panic，所以不会崩 ——
//!  但没人想要这个中间态。）
//!
//! ⇒ **在 TurnStart 对齐，一个 turn 内工具集完全稳定。**
//!
//! # 为什么用 Hook 而不是在 submit 里做
//!
//! `Stage::TurnStart` 的定义是「一轮开头一次 —— 在第一次请求 LLM 之前」，
//! 由 `begin_turn()` 调用，**位置精确**。
//!
//! 而 `Hook::apply(&self, ...)` 是 `&self` ⇒ hook 实例可以持有 `ToolSet` 的
//! clone（内部 `Arc<RwLock<..>>`，共享同一张表）在 turn 开始时修改它。
//!
//! # ⚠️ 失败策略：一个 server 挂了，不该让整个 turn 起不来
//!
//! `Hooks::at` 是「一个 hook 失败就中断」（上游刻意如此，见其注释）。
//!
//! 但**这里不能跟着中断** —— 所以 `apply` 内部把每个 server 的错误收起来，
//! 返回 `Ok`。
//!
//! 判据：**工具少了是「能力缺一块」，turn 起不来是「功能没了」。**
//! 前者可接受（日志里有），后者不可接受。

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ides_core::ctx::TurnCtx;
use ides_core::hook::{Hook, Stage};
use ides_core::tool::{Tool, ToolSet};

use crate::mcp_registry::McpRegistry;
use crate::workbench_tool::{is_mcp_tool, WorkbenchTool};

/// 「这些 server 现在长什么样」—— 注入进来，方便测试替身。
///
/// ⚠️ 用 trait 而不是直接吃 `McpManager`：
/// `McpManager` 在 `legion-core`，而这个 hook 在 `legion-ides`（适配层）。
/// 走 trait 才能让测试不依赖真 manager（单测不该起进程 / 连网）。
pub trait MountSource: Send + Sync {
    /// 造出某个 server 的全部工具执行体。
    ///
    /// ⚠️ 未就绪 ⇒ **`Err`，不是空 `Vec`**。
    /// 空的话调用方只会「少几个工具」，而不知道为什么 —— 假绿灯。
    /// ⚠️ `agent_id` 必须传：挂载是「挂给**谁**」，不是「挂什么」。
    /// TTL 续期要靠它把「用过了」记在正确的 agent 头上（#314 批 3）。
    fn build_tools(&self, agent_id: &str, server_id: &str) -> Result<Vec<Arc<dyn Tool>>, String>;
}

/// turn 开始时按注册表对齐 toolset。
pub struct WorkbenchRefreshHook {
    agent_id: String,
    toolset: ToolSet,
    registry: Arc<Mutex<McpRegistry>>,
    source: Arc<dyn MountSource>,
    last: Arc<Mutex<RefreshReport>>,
}

/// 上次刷新的结果（诊断 / 测试用）。
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RefreshReport {
    /// 这次装了哪些 MCP 工具（**最终名**，如 `mcp_stopwatch__start`）
    pub installed: Vec<String>,
    /// 哪些 server 没挂上（`(server_id, 原因)`）
    pub failed: Vec<(String, String)>,
}

impl WorkbenchRefreshHook {
    pub fn new(
        agent_id: impl Into<String>,
        toolset: ToolSet,
        registry: Arc<Mutex<McpRegistry>>,
        source: Arc<dyn MountSource>,
    ) -> Self {
        Self {
            agent_id: agent_id.into(),
            toolset,
            registry,
            source,
            last: Arc::new(Mutex::new(RefreshReport::default())),
        }
    }

    /// 上一次刷新的结果
    pub fn last_report(&self) -> RefreshReport {
        self.last.lock().unwrap().clone()
    }

    /// 真的干活的函数（`apply` 只是包一层 async）。
    ///
    /// ⚠️ 单独拆出来是为了**能被同步测试**：`apply` 是 async，
    /// 但它干的活全是同步的（改 HashMap）。分开之后测试不用起 runtime。
    pub fn refresh(&self) -> RefreshReport {
        let mut report = RefreshReport::default();

        // ── ① 清掉所有 MCP 工具（平台工具**不动**）──
        //
        // ⚠️ 靠 `mcp_` 前缀，不靠「记下上次装了哪些」——
        //    记一份就多一个要对齐的状态（记录 vs 表里实际有什么），
        //    一旦不同步就是「清了不该清的 / 没清干净」。前缀无第二份真相。
        let stale: Vec<String> = self
            .toolset
            .specs()
            .into_iter()
            .map(|s| s.name)
            .filter(|n| is_mcp_tool(n))
            .collect();
        for name in stale {
            self.toolset.remove(&name);
        }

        // ── ①.5 TTL 扫描（#314 批 3）──
        //
        // ## 为什么放在这里（turn 边界）
        //
        // 整个注册表的设计就是「只在 turn 开始改工具集」—— 别的地方摘了
        // **既不生效也白改**（工具集要等下一个 turn 才重新对齐）。
        // 而且①已经把旧 MCP 工具清掉了，这里摘完直接进②重装，
        // 天然就是「这一 turn 的工具集 = 扫描后的注册表」。
        //
        // ⚠️ 顺序必须是「先扫后装」。反过来的话，过期的那个这一 turn
        // 还会被装进去 —— 摘了个寂寞。
        let expired = self
            .registry
            .lock()
            .unwrap()
            .sweep_expired(crate::mcp_registry::ATTACH_TTL);
        for (agent, server) in &expired {
            // ⚠️ 只报**自己**的 —— 扫的是全局表，但别的 agent 过期跟这个 hook 无关
            if agent == &self.agent_id {
                eprintln!(
                    "[workbench-refresh] agent={agent} 的 {server} 超过 TTL 未使用，已摘掉 \
                     （再要用得重新 attach；server 进程本身不停）"
                );
            }
        }

        // ── ② 按注册表重装 ──
        // ── ② 按注册表重装 ──
        let servers = self.registry.lock().unwrap().servers_of(&self.agent_id);
        for server_id in servers {
            match self.source.build_tools(&self.agent_id, &server_id) {
                Ok(tools) => {
                    for t in tools {
                        report.installed.push(t.spec().name.clone());
                        self.toolset.add(t);
                    }
                }
                // ⚠️ **失败不上抛**（见文件头「失败策略」）
                Err(e) => report.failed.push((server_id.clone(), e)),
            }
        }

        report.installed.sort();
        *self.last.lock().unwrap() = report.clone();
        report
    }
}

#[async_trait]
impl Hook for WorkbenchRefreshHook {
    fn name(&self) -> &str {
        "workbench-refresh"
    }

    fn stage(&self) -> Stage {
        Stage::TurnStart
    }

    async fn apply(&self, _ctx: &mut TurnCtx) -> anyhow::Result<()> {
        let report = self.refresh();

        // ⚠️ 失败了要**看得见**（不是静默吞掉），但不中断 turn
        if !report.failed.is_empty() {
            eprintln!(
                "[workbench-refresh] agent={} 有 {} 个 server 没挂上：{:?}",
                self.agent_id,
                report.failed.len(),
                report.failed
            );
        }
        Ok(())
    }
}

// ═══════════════════════════════════════════════════════════════════════════
// ⭐ **立即挂载**（issue #216）—— 只给 `attach` 用，`detach` 仍走 turn 边界
// ═══════════════════════════════════════════════════════════════════════════
//
// # 为什么 attach 可以立刻生效，detach 不行
//
// 文件头 ③ 说的「turn 内改表会错位」，**只对删工具成立**：
//
// | 动作 | 错位风险 | 为什么 |
// |---|---|---|
// | **detach**（删） | ❌ 真的错位 | LLM 可能调用刚删掉的工具 ⇒「未知工具」 |
// | **attach**（加） | ✅ 零错位 | 旧 schema 生成的 tool_calls **不可能包含它没见过的工具** |
//
// ⇒ 两个动作风险不对称，就不该被同一个闸挡住（对称好看，但不安全）。
//
// # cache 这笔账
//
// | | 重建次数 |
// |---|---|
// | 等 turn 边界 | 下个 turn 第一次请求，重建 **1** 次 |
// | 立即 attach | 下个 iter 请求，重建 **1** 次 |
//
// **总量一样**，差别只是「现在发生」还是「下个 turn 发生」。
// 唯一真实成本：当前 turn 还剩很多 iter 时会提前重建一次 —— 那正是「我要用这工具」的代价。
//
// ⚠️ **没量化**：cache 重建的具体开销取决于当前上下文长度，这里只给结构判断。

/// 「把某个 server 的工具**立刻**装进工具集」——`attach` 的即时通道。
///
/// ⚠️ 用 trait 而不是直接吃 `ToolSet` + `MountSource`：`LegionMcpTool` 在
/// `mcp_manager_tool.rs`，让它认识这两个类型会把「刷新」的细节漏进工具层。
/// 而且测试替身能一行造出来（不用真 manager）。
pub trait MountNow: Send + Sync {
    /// 装上某个 server 的全部工具，返回**装进去的最终工具名**（已排序）。
    ///
    /// ⚠️ 失败必须 `Err`（不是空 `Vec`）—— 空的话调用方只会「少几个工具」，
    /// 而 hint 里说「已生效」就成了假绿灯（issue #216 判据 5）。
    fn mount_now(&self, agent_id: &str, server_id: &str) -> Result<Vec<String>, String>;
}

/// 真实现：`MountSource`（工具从哪来）+ `ToolSet`（装到哪去）。
pub struct ToolsetMounter {
    toolset: ToolSet,
    source: Arc<dyn MountSource>,
}

impl ToolsetMounter {
    pub fn new(toolset: ToolSet, source: Arc<dyn MountSource>) -> Self {
        Self { toolset, source }
    }
}

impl MountNow for ToolsetMounter {
    fn mount_now(&self, agent_id: &str, server_id: &str) -> Result<Vec<String>, String> {
        let _ = agent_id; // 已由 attach 记过起始时间；这里只负责装
                          //    全量重建会把别的 server 的工具先删后装，中间某个 mount 失败就白丢工具。
                          //    attach 一个 server 不该有「顺带影响别人」的能力。
                          //
                          // 重复 attach 幂等：`ToolSet::add` 是同名替换。
        let tools = self.source.build_tools(agent_id, server_id)?;
        let mut names = Vec::with_capacity(tools.len());
        for t in tools {
            names.push(t.spec().name.clone());
            self.toolset.add(t);
        }
        names.sort();
        Ok(names)
    }
}

/// ⭐ 一个把 `McpManager` 包成 `MountSource` 的适配器。
///
/// 放在这里而不是 `legion-core`：`legion-core` 不该认识 `ToolsSet`（ides-core 的类型）。
pub struct ManagerMountSource {
    pub manager: Arc<Mutex<legion_core::McpManager>>,
    pub caller: Arc<dyn legion_core::WorkbenchCaller>,
    /// agent 域注册表 —— **只为 TTL 续期**（#314 批 3）
    pub registry: Arc<Mutex<McpRegistry>>,
}

impl MountSource for ManagerMountSource {
    fn build_tools(&self, agent_id: &str, server_id: &str) -> Result<Vec<Arc<dyn Tool>>, String> {
        let mount = self
            .manager
            .lock()
            .map_err(|e| format!("manager 锁坏了：{e}"))?
            .mount(server_id)
            .map_err(|e| format!("{e:?}"))?;

        // ⭐ 包一层「用过了就续期」（#314 批 3）
        //
        // ## 为什么包在这里，而不是改 `WorkbenchTool`
        //
        // `WorkbenchTool` 在 core 侧只认 `WorkbenchCaller`，它不知道
        // 「注册表 / agent」这些适配层的概念 —— 让它认识就是**越层**。
        // 这里（legion-ides）正好两边都够得着，装饰器是最小切面。
        //
        // ## ⚠️ 续期放在**调用之后**，且不看成败
        //
        // TTL 要回答的是「这段时间你还用它吗」。agent **发起**了一次调用
        // 就说明它还指望这个 server —— 哪怕工具返回业务错、哪怕 server 正好挂了
        // （那说明它更需要，不是更不需要）。
        //
        // 只在成功时续期会得出荒唐结果：**一个一直报错的 server 反而被摘掉**，
        // 而 agent 正在努力用它。
        let touched_caller: Arc<dyn legion_core::WorkbenchCaller> = Arc::new(TouchCaller {
            inner: Arc::clone(&self.caller),
            registry: Arc::clone(&self.registry),
            agent_id: agent_id.to_string(),
        });

        // ⭐ **agent 域过滤**（#314 批 4）
        //
        // `mount` 出来的是**平台域**已经放行过的（硬边界）。
        // 这里再按**这个 agent** 的规则筛一遍 ——
        //
        // ```text
        // agent 实际可见 = 平台域放行的 ∩ agent 域选的
        // ```
        //
        // ⚠️ 规则是**每次现算**（不是快照）：工具面变了、agent 改了 include，
        //    下一 turn 自动跟上，不用重 attach。
        let filter = self
            .registry
            .lock()
            .map_err(|_| "注册表锁中毒，拿不到过滤规则".to_string())?
            .filter_of(agent_id, server_id)
            .cloned()
            .unwrap_or_default();

        let tools: Vec<Arc<dyn Tool>> = WorkbenchTool::from_mount(&mount, touched_caller)
            .into_iter()
            // ⚠️⭐ **用原始名，不用 `spec().name`**（#497）
            //
            // `spec().name` 是 `mcp_<server>__<tool>`（给 agent 看的展示名），
            // 而规则里的模式是**原始名** —— agent 在 `list` / capability / mount
            // 里看到的全是原始名，它写不出前缀。
            //
            // 拿展示名去比 ⇒ **永远匹配不上**：include 筛成空（说筛到了 0 个），
            // exclude 一个都挡不住。两边都不报错，只是静静地做错。
            .filter(|t| filter.allows(t.tool_name()))
            .map(|t| Arc::new(t) as Arc<dyn Tool>)
            .collect();

        Ok(tools)
    }
}

/// ⭐ **「用过了」这个事件** —— 把 TTL 起点刷新到今天（#314 批 3）。
///
/// 它只做一件事：转给注册表。**不做决策**（要不要续、续多久都不在这里判断）。
///
/// ⚠️ 注册表锁中毒时**不 panic**：工具已经调完了，结果必须照常返回 ——
/// 续期失败只是「这次没续上，它可能早一点过期」，不该让一次成功的调用变成失败。
struct TouchCaller {
    inner: Arc<dyn legion_core::WorkbenchCaller>,
    registry: Arc<Mutex<McpRegistry>>,
    agent_id: String,
}

impl legion_core::WorkbenchCaller for TouchCaller {
    fn call_tool(
        &self,
        server_id: &str,
        tool: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, legion_core::domain::mcp::McpError> {
        // ⚠️ 先拿结果，再续期 —— 顺序反了的话，调用 panic 就不会续期，
        //    而「发起过」这件事已经发生了。
        let out = self.inner.call_tool(server_id, tool, args);
        if let Ok(mut reg) = self.registry.lock() {
            reg.touch(&self.agent_id, server_id);
            // ⚠️ 返回值**故意忽略**：`false` = 它本来就没挂着。
            //    那不是错误（能调到工具就说明当时挂着），只是没必要补记。
        }
        out
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    /// 测试替身：按预设返回工具 / 错误
    struct FakeSource {
        tools: std::collections::HashMap<String, Vec<String>>,
        broken: Vec<String>,
    }

    impl MountSource for FakeSource {
        fn build_tools(
            &self,
            _agent_id: &str,
            server_id: &str,
        ) -> Result<Vec<Arc<dyn Tool>>, String> {
            if self.broken.iter().any(|b| b == server_id) {
                return Err(format!("{server_id} 没就绪"));
            }
            let names = self.tools.get(server_id).cloned().unwrap_or_default();
            Ok(names
                .into_iter()
                .map(|n| Arc::new(crate::workbench_tool::FakeTool::new(n)) as Arc<dyn Tool>)
                .collect())
        }
    }

    fn hook(
        agent: &str,
        toolset: &ToolSet,
        registry: &Arc<Mutex<McpRegistry>>,
        source: Arc<dyn MountSource>,
    ) -> WorkbenchRefreshHook {
        WorkbenchRefreshHook::new(agent, toolset.clone(), Arc::clone(registry), source)
    }

    fn names(t: &ToolSet) -> Vec<String> {
        let mut v: Vec<String> = t.specs().into_iter().map(|s| s.name).collect();
        v.sort();
        v
    }

    /// 平台工具**不能**被刷掉
    #[test]
    fn 刷新只清_mcp_工具_平台工具不动() {
        let t = ToolSet::new();
        t.add(Arc::new(crate::workbench_tool::FakeTool::new(
            "legion_account",
        )));
        t.add(Arc::new(crate::workbench_tool::FakeTool::new(
            "mcp_stopwatch__start",
        )));

        let reg = Arc::new(Mutex::new(McpRegistry::new()));
        let h = hook(
            "t1",
            &t,
            &reg,
            Arc::new(FakeSource {
                tools: Default::default(),
                broken: vec![],
            }),
        );
        h.refresh();

        let got = names(&t);
        assert_eq!(got, vec!["legion_account"], "平台工具不该被清掉");
    }

    /// ⭐ 核心：按注册表装
    #[test]
    fn 按注册表装上工具() {
        let t = ToolSet::new();
        let reg = Arc::new(Mutex::new(McpRegistry::new()));
        reg.lock().unwrap().attach(
            "t1",
            "stopwatch",
            legion_core::domain::mcp::ToolFilter::default(),
        );

        let mut tools = std::collections::HashMap::new();
        tools.insert(
            "stopwatch".to_string(),
            vec!["mcp_stopwatch__start".to_string()],
        );

        let h = hook(
            "t1",
            &t,
            &reg,
            Arc::new(FakeSource {
                tools,
                broken: vec![],
            }),
        );
        let r = h.refresh();

        assert_eq!(names(&t), vec!["mcp_stopwatch__start"]);
        assert_eq!(r.installed, vec!["mcp_stopwatch__start"]);
        assert!(r.failed.is_empty());
    }

    /// ⭐⭐ 核心：**两个 agent 各自只拿到自己注册的**
    #[test]
    fn 两个_agent_各拿各的() {
        let ta = ToolSet::new();
        let tb = ToolSet::new();
        let reg = Arc::new(Mutex::new(McpRegistry::new()));
        {
            let mut r = reg.lock().unwrap();
            r.attach(
                "t1",
                "stopwatch",
                legion_core::domain::mcp::ToolFilter::default(),
            );
            r.attach(
                "t2",
                "excalidraw",
                legion_core::domain::mcp::ToolFilter::default(),
            );
        }

        let mut tools = std::collections::HashMap::new();
        tools.insert(
            "stopwatch".to_string(),
            vec!["mcp_stopwatch__start".to_string()],
        );
        tools.insert(
            "excalidraw".to_string(),
            vec!["mcp_excalidraw__create".to_string()],
        );
        let src = Arc::new(FakeSource {
            tools,
            broken: vec![],
        });

        hook("t1", &ta, &reg, src.clone()).refresh();
        hook("t2", &tb, &reg, src).refresh();

        assert_eq!(names(&ta), vec!["mcp_stopwatch__start"]);
        assert_eq!(names(&tb), vec!["mcp_excalidraw__create"]);
    }

    /// ⭐ 关掉 tab 后，下一次刷新工具就没了
    #[test]
    fn 注销之后下一次刷新就卸载了() {
        let t = ToolSet::new();
        let reg = Arc::new(Mutex::new(McpRegistry::new()));
        reg.lock().unwrap().attach(
            "t1",
            "stopwatch",
            legion_core::domain::mcp::ToolFilter::default(),
        );

        let mut tools = std::collections::HashMap::new();
        tools.insert(
            "stopwatch".to_string(),
            vec!["mcp_stopwatch__start".to_string()],
        );
        let src = Arc::new(FakeSource {
            tools,
            broken: vec![],
        });

        let h = hook("t1", &t, &reg, src);
        h.refresh();
        assert_eq!(names(&t), vec!["mcp_stopwatch__start"]);

        reg.lock().unwrap().detach("t1", "stopwatch");
        h.refresh();
        assert!(names(&t).is_empty(), "注销后该卸载");
    }

    /// ⚠️ 一个 server 挂了，不该影响别的，也不该上抛
    #[test]
    fn 单个_server_挂了不影响其他() {
        let t = ToolSet::new();
        let reg = Arc::new(Mutex::new(McpRegistry::new()));
        {
            let mut r = reg.lock().unwrap();
            r.attach(
                "t1",
                "good",
                legion_core::domain::mcp::ToolFilter::default(),
            );
            r.attach(
                "t1",
                "broken",
                legion_core::domain::mcp::ToolFilter::default(),
            );
        }

        let mut tools = std::collections::HashMap::new();
        tools.insert("good".to_string(), vec!["mcp_good__x".to_string()]);
        let h = hook(
            "t1",
            &t,
            &reg,
            Arc::new(FakeSource {
                tools,
                broken: vec!["broken".to_string()],
            }),
        );

        let r = h.refresh();

        assert_eq!(names(&t), vec!["mcp_good__x"], "好的那个要装上");
        assert_eq!(r.failed.len(), 1);
        assert_eq!(r.failed[0].0, "broken");
    }

    /// ⚠️ 反复刷新不能积累（清干净再装）
    #[test]
    fn 反复刷新不会重复累积() {
        let t = ToolSet::new();
        let reg = Arc::new(Mutex::new(McpRegistry::new()));
        reg.lock().unwrap().attach(
            "t1",
            "stopwatch",
            legion_core::domain::mcp::ToolFilter::default(),
        );

        let mut tools = std::collections::HashMap::new();
        tools.insert(
            "stopwatch".to_string(),
            vec!["mcp_stopwatch__start".to_string()],
        );
        let h = hook(
            "t1",
            &t,
            &reg,
            Arc::new(FakeSource {
                tools,
                broken: vec![],
            }),
        );

        for _ in 0..5 {
            h.refresh();
        }
        assert_eq!(names(&t), vec!["mcp_stopwatch__start"], "刷 5 次还是一个");
    }
}
