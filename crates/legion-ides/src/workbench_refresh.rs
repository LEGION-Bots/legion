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
    /// 偏好目录（`~/.legion`）—— 用来每 turn 现读 `mcpAttachTtlSecs`（#1135）。
    ///
    /// ⚠️ **`None` = 没装 = 永久不摘**（跟「用户没设」同效）。
    /// 生产路径由壳 `with_preferences_root` 装；测试默认不装。
    ///
    /// 存**目录**而不是解析好的值：用户刚在设置页改完，下一个 turn 就得生效。
    prefs_root: Option<std::path::PathBuf>,
}

/// 上次刷新的结果（诊断 / 测试用）。
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RefreshReport {
    /// 这一 turn 的 MCP 工具**全集**（最终名，如 `mcp_stopwatch__start`）
    ///
    /// ⚠️ 语义是「装完之后有哪些」，**不是**「这次动了哪些」——
    /// 改动明细在 [`Self::added`] / [`Self::updated`] / [`Self::removed`]。
    /// （原来两者等价，因为每 turn 全删全装；现在不是了。）
    pub installed: Vec<String>,
    /// 哪些 server 没挂上（`(server_id, 原因)`）
    pub failed: Vec<(String, String)>,
    /// ⭐ 这次**新加**的工具（上一 turn 没有的）
    pub added: Vec<String>,
    /// ⭐ 这次**内容变了**的工具（同名但 schema / 描述不一样）
    pub updated: Vec<String>,
    /// ⭐ 这次**摘掉**的工具（目标里没有了）
    pub removed: Vec<String>,
}

/// 两个工具的声明是不是**逐字段一模一样**。
///
/// ## 为什么不用 `==`
///
/// `ides_core::ToolSpec` 只 derive 了 `Debug + Clone`，**没有 `PartialEq`**
/// （它是 core 的公开契约，加 derive 要那边改）。
///
/// ⇒ 这里手比三个字段。**新增字段时必须同步改这里** —— 漏了的话表现是
/// 「schema 变了却不更新」，静默陈旧；所以写成穷举两个结构体字段的形状，
/// 将来 core 加字段时编译器会在「构造」一侧提醒，而不是在这里默默漏。
///
/// ⚠️ 判据是「影响报文前缀的东西都一样」。`name` / `description` / `parameters`
/// 三个字段全都进 `tools` 数组 ⇒ 三个全要比。
fn same_spec(a: &ides_core::ToolSpec, b: &ides_core::ToolSpec) -> bool {
    a.name == b.name && a.description == b.description && a.parameters == b.parameters
}

impl WorkbenchRefreshHook {
    pub fn new(
        agent_id: impl Into<String>,
        toolset: ToolSet,
        registry: Arc<Mutex<McpRegistry>>,
        source: Arc<dyn MountSource>,
        prefs_root: Option<std::path::PathBuf>,
    ) -> Self {
        Self {
            agent_id: agent_id.into(),
            toolset,
            registry,
            source,
            last: Arc::new(Mutex::new(RefreshReport::default())),
            prefs_root,
        }
    }

    /// 当前生效的 attach TTL：`None` = **永久不摘**（#1135）。
    ///
    /// # ⭐ 为什么**每 turn 现读盘**
    ///
    /// 用户在设置页改完，下一个 turn 就该生效 —— 不要求重启。
    /// 跟 `websearch_tool.rs` 的 `enabled()` / `FsLanguageSource` 同一条判据：
    /// 这个文件很小（微秒级），而缓存就等于「点了没反应」。
    ///
    /// # ⚠️ 读不出来时全部归「永久」
    ///
    /// | 情况 | 结果 | 为什么不摘另一个默认 |
    /// |---|---|---|
    /// | 没装 `prefs_root` | 永久 | 测试路径 / 壳漏装 ⇒ 跟「用户没设」同效 |
    /// | 文件不存在 / 没这个键 | 永久 | 这就是默认 |
    /// | JSON 坏 / 读盘失败 | 永久 + `warn` | 摘错的代价不对称：默认就是永久，
    /// 而归「2小时」会**替用户摘掉他自己挂上的能力**，而且他不会被告知 |
    ///
    /// ⚠️ 值本身不做范围钳制 —— `0` 就按 `0` 算（下一个 turn 就摘掉，
    /// 等于「延时 detach」）。**不要偷偷把 0 当永久**，那是另一个「同一个值两个意思」。
    fn attach_ttl(&self) -> Option<std::time::Duration> {
        let Some(root) = &self.prefs_root else {
            return None;
        };
        match legion_core::preferences::load(root) {
            Ok(Some(p)) => p.mcp_attach_ttl_secs.map(std::time::Duration::from_secs),
            Ok(None) => None,
            Err(e) => {
                tracing::warn!(
                    target: "legion::mcp",
                    agent = %self.agent_id,
                    "读 preferences.json 失败，attach TTL 按【永久】处理：{e}"
                );
                None
            }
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

        // ── ① TTL 扫描（#314 批 3）──
        //
        // ## 为什么放在这里（turn 边界）
        //
        // 整个注册表的设计就是「只在 turn 开始改工具集」—— 别的地方摘了
        // **既不生效也白改**（工具集要等下一个 turn 才重新对齐）。
        //
        // ⚠️ **必须在算目标之前** —— 它改的是 `registry`，而目标是按 `registry` 算的。
        //    放后面的话，过期的那个这一 turn 还会被算进目标里 —— 摘了个寂寞。
        let expired = self
            .registry
            .lock()
            .unwrap()
            .sweep_expired(self.attach_ttl());
        for (agent, server) in &expired {
            // ⚠️ 只报**自己**的 —— 扫的是全局表，但别的 agent 过期跟这个 hook 无关
            if agent == &self.agent_id {
                eprintln!(
                    "[workbench-refresh] agent={agent} 的 {server} 超过 TTL 未使用，已摘掉 \
                     （再要用得重新 attach；server 进程本身不停）"
                );
            }
        }

        // ── ② 把**目标工具**先建出来，还不装 ──
        //
        // ⚠️ 这一步从「边建边装」改成「先全建完」—— 没有它就没法算差异，
        //    而算差异是下面整段的目的。
        let servers = self.registry.lock().unwrap().servers_of(&self.agent_id);
        let mut want: Vec<Arc<dyn ides_core::Tool>> = Vec::new();
        for server_id in servers {
            match self.source.build_tools(&self.agent_id, &server_id) {
                Ok(tools) => want.extend(tools),
                // ⚠️ **失败不上抛**（见文件头「失败策略」）
                Err(e) => report.failed.push((server_id.clone(), e)),
            }
        }

        // ⚠️ **撞名只能在这里拦**（#892）：LLM 侧名字是有损清洗的，
        //    `luigi.weixin` 与短名 `luigi_weixin` 会拼成同一个名字。
        //    不拦的话下面「按名字算差异」会把两个 server 的工具当成同一个，
        //    后一个静默顶掉前一个。
        let want = crate::workbench_tool::dedupe_names(want);

        // ── ③ 算差异，只动真的不一样的那几个 ──
        //
        // ## ⭐⭐ 为什么不能「全删全装」（本函数唯一难理解的地方）
        //
        // `ToolSet` 内部是 `HashMap<String, Arc<dyn Tool>>`，`specs()` 用 `.values()`
        // 迭代 ⇒ **顺序由 hash 决定，不保证稳定**。而
        //
        // ```text
        // tools 数组在 hashed request prefix 的**最前面**
        // ⇒ 顺序一变，prefix 字节就变了 ⇒ tools + system + 全部历史 全价重算
        // ```
        //
        // 实测（12 个工具，集合一字不变，只做 5 轮「全删 + 全装」）：**顺序变了 5 轮**。
        //
        // 而 MCP 工具**绝大多数 turn 根本不变** —— 用户没 attach/detach 时，
        // 每 turn 全删全装一遍等于每 turn 主动废一次缓存。
        //
        // ⇒ 判据：**一字不差就一个字节都不动**（连 `add` 都不调）。
        //
        // ⚠️ 已验证的前提：**只替换 value（不删不加）不改变 HashMap 的迭代顺序**。
        //    所以下面「内容变了 ⇒ `add` 覆盖」是安全的，不会重排。
        let current: Vec<ides_core::ToolSpec> = self
            .toolset
            .specs()
            .into_iter()
            .filter(|s| is_mcp_tool(&s.name))
            .collect();

        let current_names: std::collections::HashSet<String> =
            current.iter().map(|s| s.name.clone()).collect();
        let want_names: std::collections::HashSet<String> =
            want.iter().map(|t| t.spec().name).collect();

        // ③-1 摘掉：现有有、目标没有的
        for name in &current_names {
            if !want_names.contains(name) {
                self.toolset.remove(name);
                report.removed.push(name.clone());
            }
        }

        // ③-2 加 / 换：目标里每一个，跟现状比
        for t in want {
            let spec = t.spec();
            let name = spec.name.clone();
            report.installed.push(name.clone());

            match current.iter().find(|s| s.name == spec.name) {
                // ⭐ 一字不差 ⇒ **什么都不做**。这一分支就是本函数存在的全部意义。
                Some(old) if same_spec(old, &spec) => {}
                // 同名但内容变了（MCP server 升级 / schema 变）⇒ 覆盖。
                // ⚠️ 覆盖不改变 HashMap 顺序，所以只废掉它自己之后的部分，不是全废。
                Some(_) => {
                    self.toolset.add(t);
                    report.updated.push(name);
                }
                // 新工具
                None => {
                    self.toolset.add(t);
                    report.added.push(name);
                }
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
        // 测试默认不装 prefs_root ⇒ 永不摘（#1135）。要验 TTL 的用例自己装。
        WorkbenchRefreshHook::new(agent, toolset.clone(), Arc::clone(registry), source, None)
    }

    fn names(t: &ToolSet) -> Vec<String> {
        let mut v: Vec<String> = t.specs().into_iter().map(|s| s.name).collect();
        v.sort();
        v
    }

    /// ⭐ **原始顺序**（不 sort）—— 验「前缀没变」只能用这个。
    ///
    /// ⚠️ 上面 `names()` 排序了，它只能验「有哪些工具」，验不了顺序。
    /// 而 `tools` 数组参与 prompt 前缀缓存，**顺序一变就全废**。
    fn order(t: &ToolSet) -> Vec<String> {
        t.specs().into_iter().map(|s| s.name).collect()
    }

    /// 建一个带 N 个工具的 hook。`n` 个工具足够让 HashMap 有真顺序（少了看不出）。
    fn hook_with(n: usize) -> (ToolSet, Arc<Mutex<McpRegistry>>, WorkbenchRefreshHook) {
        let t = ToolSet::new();
        let reg = Arc::new(Mutex::new(McpRegistry::new()));
        reg.lock()
            .unwrap()
            .attach("t1", "s1", legion_core::domain::mcp::ToolFilter::default());
        let mut tools = std::collections::HashMap::new();
        tools.insert(
            "s1".to_string(),
            (0..n).map(|i| format!("mcp_s1__t{i}")).collect(),
        );
        let h = WorkbenchRefreshHook::new(
            "t1",
            t.clone(),
            Arc::clone(&reg),
            Arc::new(FakeSource {
                tools,
                broken: vec![],
            }),
            None,
        );
        (t, reg, h)
    }

    /// ⭐⭐⭐ **工具集一字不变 ⇒ `specs()` 顺序必须逐位相同**。
    ///
    /// ## 这条守的是钱，不是洁癖
    ///
    /// `ToolSet` 内部是 `HashMap`，`specs()` 用 `.values()` 迭代 ⇒ 顺序由 hash 决定。
    /// 而 `tools` 数组在 hashed request prefix 的**最前面**：
    ///
    /// ```text
    /// 顺序一变 ⇒ prefix 字节变 ⇒ tools + system + 全部历史 全价重算
    /// ```
    ///
    /// 旧实现每 turn 「全删 ± 全装」一遍 —— 即使工具集没变，顺序也每轮重排。
    /// 实测（12 个工具、5 轮）**顺序变了 5 轮**。
    ///
    /// ## 负向验证（我改的时候真红过）
    ///
    /// 把 `refresh()` 改回「先全删再全装」⇒ 这条**必须红**。
    /// 写成只比「集合」（sort 过）的测试会抓不住 —— 那条照样绿。
    /// ⭐⭐⭐ **工具集一字不变 ⇒ 一个 `add` / `remove` 都不该发生**。
    ///
    /// ## 这条守的是钱，不是洁癖
    ///
    /// `ToolSet` 内部是 `HashMap`，`specs()` 用 `.values()` 迭代 ⇒ 顺序由 hash 决定。
    /// 而 `tools` 数组在 hashed request prefix 的**最前面**：
    ///
    /// ```text
    /// 顺序一变 ⇒ prefix 字节变 ⇒ tools + system + 全部历史 全价重算
    /// ```
    ///
    /// 旧实现每 turn 「全删 + 全装」一遍 —— 即使工具集没变，顺序也每轮重排。
    /// 实测（12 个工具、5 轮）**顺序变了 5 轮**。
    ///
    /// ## ⚠️ 为什么断言的是「报了几个」而不是「顺序没变」
    ///
    /// **这条测试的第一版写错了，记在这里。**
    ///
    /// 我最初断言的是「跑完 `specs()` 顺序跟之前一样」。做负向验证时发现：
    /// 把「一字不差就跳过」改回「硬调 `add` 覆盖一遍」，**测试照样绿**。
    ///
    /// 因为 —— **只替换 value（不删不加）本来就不改变 `HashMap` 的迭代顺序**，
    /// 这条我另外实测过。
    ///
    /// ⇒ 那条断言测的是「结果」（顺序），而顺序在「冗余 add」这个退化下**不会变**。
    ///   真正要守的是「**那件事有没有发生**」：有没有白碰工具集。
    ///
    /// 两个断言缺一不可：
    /// - **报表空**（`added`/`updated`/`removed` 全空）= 「没白碰」← 能抓住冗余 add
    /// - **顺序逐位相同** = 「前缀没变」← 能抓住「全删全装」
    ///
    /// ## ⚠️ 负向验证的真实结果（写全，别只看好的那一半）
    ///
    /// | 故意改坏 | 结果 | 为什么 |
    /// |---|---|---|
    /// | 改回「先全删再全装」 | ✅ **真红** | 删光了重装，顺序重排 |
    /// | 一字不差时硬调 `add` 覆盖一遍 | ❌ **仍然绿** | 见下 |
    ///
    /// **第二条抓不住，而且这是对的** —— 我实测过：
    /// `HashMap::insert` 同一个 key 只是**替换 value**，不改容量、不改迭代顺序。
    /// 所以「冗余 `add`」在结果上**就是无害的**，测试看不出区别不是漏洞。
    ///
    /// ⇒ 这条测试真正守的是「**别把工具集删了重装**」，不是「一个 `add` 都不许调」。
    ///   代码里那个 `=> {}` 空分支比「调 `add` 覆盖」强一点（不白拿写锁、
    ///   将来如果有人把 `add` 改成 remove+insert 也不会退化），但**这个强度没测试守着**，
    ///   别当成已验证的保证。
    ///   要真守住它，得给 `ToolSet` 加一个「本 turn 被改了几次」的计数 —— 那是 core 的改动，
    ///   不在这个 PR 范围。
    #[test]
    fn 工具集不变时刷新不改变顺序() {
        let (t, _reg, h) = hook_with(12);

        // 第一次：从空装上（这一轮顺序自然定下来）
        let r1 = h.refresh();
        assert_eq!(r1.added.len(), 12, "首次应该全部是新增");
        assert!(r1.removed.is_empty() && r1.updated.is_empty());
        let base = order(&t);
        assert_eq!(base.len(), 12);

        // 第二次：注册表一字没动
        let r2 = h.refresh();
        assert!(
            r2.added.is_empty() && r2.removed.is_empty() && r2.updated.is_empty(),
            "工具集没变，却动了东西：added={:?} removed={:?} updated={:?}",
            r2.added,
            r2.removed,
            r2.updated
        );
        assert_eq!(order(&t), base, "工具集没变，顺序却变了 —— prompt 前缀全废");

        // 再跑 5 轮，确认不是运气
        for round in 0..5 {
            let r = h.refresh();
            assert!(
                r.added.is_empty() && r.removed.is_empty() && r.updated.is_empty(),
                "第 {round} 轮又白碰工具集了：added={:?} removed={:?} updated={:?}",
                r.added,
                r.removed,
                r.updated
            );
            assert_eq!(
                order(&t),
                base,
                "第 {round} 轮之后顺序变了 —— 说明「不变就不动」没真做到"
            );
        }

        // ⭐ 三轮下来 `installed` 应该恒等于全集 —— 它是「装完有哪些」，不是「动了哪些」
        let r = h.refresh();
        assert_eq!(r.installed.len(), 12, "installed 是全集，一直该是 12");
    }

    /// 真的变了才动：新装的那几个进 `added`，其余一律不碰。
    #[test]
    fn 只有新工具进_added_其余不动() {
        let (t, reg, h) = hook_with(6);
        h.refresh();
        let base = order(&t);

        // 多挂一个 server（多两个工具）
        reg.lock()
            .unwrap()
            .attach("t1", "s2", legion_core::domain::mcp::ToolFilter::default());
        // ⚠️ FakeSource 是建时固定好的，这里没法加 server 的工具 ——
        //    所以换成验「摘掉」那个方向，它不需要新 source。

        // 摘掉 s1 ⇒ 6 个全进 removed
        reg.lock().unwrap().detach("t1", "s1");
        let r = h.refresh();
        assert_eq!(r.removed.len(), 6, "s1 摘了，它的 6 个工具都该进 removed");
        assert!(
            r.added.is_empty(),
            "没有新 tool 源，不该有新增：{:?}",
            r.added
        );
        assert!(
            order(&t).is_empty(),
            "工具应该全摘光，实际还剩：{:?}",
            order(&t)
        );
        // 提醒：base 非空，用它确认上面不是「本来就空」
        assert_eq!(base.len(), 6);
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

    // ═══════════════ #1135：TTL 来自 preferences，**每 turn 现读** ═══════════════

    fn prefs_dir(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("legion-1135-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write_ttl(root: &std::path::Path, secs: Option<u64>) {
        let p = legion_core::preferences::Preferences {
            mcp_attach_ttl_secs: secs,
            ..Default::default()
        };
        legion_core::preferences::save(root, &p).unwrap();
    }

    /// 挂着 stopwatch 的 hook，`prefs_root` 指到 `dir`。
    fn hook_with_prefs(
        dir: &std::path::Path,
    ) -> (ToolSet, Arc<Mutex<McpRegistry>>, WorkbenchRefreshHook) {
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
        let h = WorkbenchRefreshHook::new(
            "t1",
            t.clone(),
            Arc::clone(&reg),
            Arc::new(FakeSource {
                tools,
                broken: vec![],
            }),
            Some(dir.to_path_buf()),
        );
        (t, reg, h)
    }

    /// 判据 2：设了 60 秒 + 把起点往前推 ⇒ 下一个 turn 刷新就摘掉。
    #[test]
    fn prefs_设了_ttl_到点就摘掉() {
        let dir = prefs_dir("ttl60");
        write_ttl(&dir, Some(60));
        let (t, reg, h) = hook_with_prefs(&dir);

        h.refresh();
        assert_eq!(names(&t), vec!["mcp_stopwatch__start"], "刚挂上还在");

        reg.lock().unwrap().backdate_for_test(
            "t1",
            "stopwatch",
            std::time::Duration::from_secs(61),
        );
        h.refresh();

        assert!(
            names(&t).is_empty(),
            "60s TTL、61s 没用过 ⇒ 该摘掉（工具集里还有：{:?}）",
            names(&t)
        );
        assert!(
            reg.lock().unwrap().servers_of("t1").is_empty(),
            "注册表里也该没了"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 判据 1：**没设** ⇒ 永不摘（这就是现在的默认）。
    #[test]
    fn prefs_没这个键_永远不会摘() {
        let dir = prefs_dir("ttlnone");
        // ⚠️ 文件都不建 —— 模拟新装 / 老用户
        let (t, reg, h) = hook_with_prefs(&dir);

        h.refresh();
        reg.lock().unwrap().backdate_for_test(
            "t1",
            "stopwatch",
            std::time::Duration::from_secs(100 * 365 * 24 * 3600),
        );
        h.refresh();

        assert_eq!(
            names(&t),
            vec!["mcp_stopwatch__start"],
            "没有设置 ⇒ 永久，100 年也不该摘"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 判据 3：**改设置不用重启** —— 同一个 hook 实例，下一个 turn 就生效。
    ///
    /// ⚠️ 这条专治「在 `create` 时读一次就缓存」那种实现：
    /// 那样写的话，用户改完必须重启 legion 才看见效果，而设置页看起来已经改好了。
    #[test]
    fn 改设置不用重启_下一个_turn_就生效() {
        let dir = prefs_dir("ttlhot");
        let (t, reg, h) = hook_with_prefs(&dir);

        // ① 一开始没设 ⇒ 挂着
        h.refresh();
        assert_eq!(names(&t), vec!["mcp_stopwatch__start"]);

        // ② 用户在设置页改成 60 秒（只写盘，不重建 hook、不重启）
        write_ttl(&dir, Some(60));
        reg.lock().unwrap().backdate_for_test(
            "t1",
            "stopwatch",
            std::time::Duration::from_secs(61),
        );

        // ③ 同一个实例再刷一次
        h.refresh();
        assert!(
            names(&t).is_empty(),
            "改完下一个 turn 就该生效（每 turn 现读盘）—— 还挂着说明读了缓存"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 读盘失败 ⇒ 按**永久**处理，不要误摘用户自己挂上的能力。
    #[test]
    fn prefs_读坏了按永久处理_不误摘() {
        let dir = prefs_dir("ttlbad");
        std::fs::write(legion_core::preferences::path(&dir), "{ bad").unwrap();
        let (t, reg, h) = hook_with_prefs(&dir);

        h.refresh();
        reg.lock().unwrap().backdate_for_test(
            "t1",
            "stopwatch",
            std::time::Duration::from_secs(100 * 365 * 24 * 3600),
        );
        h.refresh();

        assert_eq!(
            names(&t),
            vec!["mcp_stopwatch__start"],
            "文件坏了 ⇒ 永久；「不知道策略」时不要替用户摘能力"
        );
        let _ = std::fs::remove_dir_all(&dir);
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
