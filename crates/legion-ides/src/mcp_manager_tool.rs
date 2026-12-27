//! **`legion_mcp` 的执行体** —— agent 自己装 / 卸 / 挂 / 摘 MCP（issue #175）。
//!
//! 声明在 `legion_core::domain::mcp_tools`（唯一事实源），本文件只实现。
//!
//! # ⚠️ 为什么在这（legion-ides）而不是 core
//!
//! `McpRegistry` 住在本 crate（它按 agent 归属，是适配层的概念）。
//! 声明进 core（给前端读），执行体在这里（要真碰 registry + manager）。
//!
//! # ⚠️ 没有 enable / disable
//!
//! 详见 `legion_core::domain::mcp_tools` 的模块文档。一句话：
//! **legion 按 agent 归属，`attach`/`detach` 直接回答「进不进上下文」，
//! 不用绕道「起不起进程」。**
//!
//! # ⚠️ 阻塞调用
//!
//! `McpManager::start` 是**同步**的（spawn 进程 + 握手，可能几秒）。
//! 这里直接在 `async fn` 里调 —— 跟 `agent_cmds` 的现有做法一致。
//!
//! 为什么不 `spawn_blocking`：`McpManager` 是 `std::sync::Mutex`，
//! 移进 blocking 任务要在里面重新拿锁，而调用方（工具层）本来就是
//! 「等一个结果」，没有别的并发任务要抢这个 runtime。
//! ⚠️ 如果将来工具调用变频繁（比如并行调多个 MCP 工具），这里要重估。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use legion_core::domain::mcp::{McpServerStatus, McpTransport};
use legion_core::domain::scope::Scope;
use legion_core::mcp::oauth::connect::{AuthCoordinator, AuthState};
use legion_core::ports::UrlOpener;
use legion_core::McpManager;

use crate::mcp_registry::McpRegistry;
use crate::workbench_refresh::MountNow;

/// **「MCP server 清单变了」怎么告诉界面**（#1691）。
///
/// 跟 `TodoNotifier` / `ScheduleNotifier` 同一个缺口：agent 走 `legion_mcp` 工具
/// 装 / 卸 server，而右栏启动台的源是 `mcpStore.installed` —— 前端不刷就看不到新入口。
/// 但工具在 `legion-ides` 里跑，`AppHandle` 是 tauri 的类型（铁律：core / ides 不碰 tauri）
/// ⇒ 收窄成 trait，由壳层装配点注入。
///
/// fire-and-forget：通知失败不该让业务失败（配置已经落盘了，agent 也做不了什么）。
pub trait McpChangedNotifier: Send + Sync {
    fn changed(&self);
}

/// `action=auth` 等 `Pending` 的默认上限（发现链是秒级；超了就如实返 `Starting`）。
///
/// ⚠️ 不能等成「几分钟」：这是工具调用，模型在等回包。
/// 拿不到地址不是失败（状态机还在跑）—— 返回 `Starting` + 稍后再调一次的 hint。
const DEFAULT_AUTH_WAIT: Duration = Duration::from_secs(15);

/// `action=auth` 要的「授权协调器」形状（#1615）—— 生产是进程里那**同一个** `AuthCoordinator`。
///
/// # 为什么抽一层 trait
///
/// 真的 `AuthCoordinator::begin` 会起后台线程做网络发现 + 动态注册（DCR）——
/// 单测不能连外网。假实现只需要按剧本回 `Starting` / `Pending` / `Failed`。
///
/// ⚠️ 生产传的必须是**进程里那唯一一个**实例（壳里 `PlatformState.auth` 的同一份）——
/// 新造一个 `AuthCoordinator::new()` 会让「Pending 期间连点不重新注册」当场失效。
pub trait McpAuthCoordinator: Send + Sync {
    /// 现在到哪了（读盘 / 看内存里的槽）。
    fn status(&self, roots: &legion_core::Roots, scope: &Scope, server_id: &str) -> AuthState;
    /// 发起一次授权（幂等：在飞就返回现在那个状态，不重新注册）。
    fn begin(
        &self,
        roots: &legion_core::Roots,
        scope: &Scope,
        server_id: &str,
        prm_url: &str,
    ) -> AuthState;
}

impl McpAuthCoordinator for AuthCoordinator {
    fn status(&self, roots: &legion_core::Roots, scope: &Scope, server_id: &str) -> AuthState {
        AuthCoordinator::status(self, roots, scope, server_id)
    }
    fn begin(
        &self,
        roots: &legion_core::Roots,
        scope: &Scope,
        server_id: &str,
        prm_url: &str,
    ) -> AuthState {
        AuthCoordinator::begin(self, roots, scope, server_id, prm_url)
    }
}

/// `action=auth` 的两个依赖 —— **一起给**（缺一个就不算接了，如实回「这个环境不支持 auth」）。
///
/// 手法同 `WorkbenchCaller`：coordinator 住 core，opener 的契约在 core、实现在壳（`UrlOpener`）。
pub struct McpAuthDeps {
    /// 进程里那**唯一一个** `AuthCoordinator`（跟壳里 `mcp_begin_auth` 同一份）。
    pub coordinator: Arc<dyn McpAuthCoordinator>,
    /// 用系统默认浏览器打开授权地址。
    pub opener: Arc<dyn UrlOpener>,
}

/// `legion_mcp` —— 一个工具，七个动作。
pub struct LegionMcpTool {
    /// ⚠️ `None` = 这个环境没有 agent 身份（测试 / 探针）。
    /// `attach` / `detach` 必须**如实说「不知道我是谁」**，不能瞎挂。
    agent_id: Option<String>,
    registry: Arc<Mutex<McpRegistry>>,
    manager: Arc<Mutex<McpManager>>,
    /// 侧载配置目录（`~/.legion/mcp`）—— install / remove 要读写它。
    mcp_dir: PathBuf,
    /// ⭐ `attach` 的**立即生效通道**（issue #216）。
    ///
    /// `None` = 这个环境拿不到工具集（测试 / 探针 / `scope.mcp()` 那条路径）
    /// ⇒ 退回 turn 边界，hint 里如实说「下个 turn 才生效」。
    ///
    /// ⚠️ **只给 attach 用**：detach 有真错位风险（LLM 可能调用刚删掉的工具），
    /// 必须留在 turn 边界。两个动作风险不对称，就不该长得一样。
    mount_now: Option<Arc<dyn MountNow>>,
    /// ⭐ **数据根**（`~/.legion` 那一棵树）—— `install` 展开 secret 时要用。
    ///
    /// `None` = 生产路径，走 `Roots::detect()`。
    ///
    /// ⚠️ **为什么要能注入**：`install` 的 `${secret:gitea}` 要按 scope 解析，
    /// 而测试**绝不能读用户真实的 `~/.legion`** —— 否则「你机器上有没有某个
    /// secret」会决定单测红不红（这条纪律见 `expand_map_in` 的文档）。
    roots: Option<legion_core::Roots>,
    /// ⭐ `action=auth` 的依赖（#1615）—— `None` = 这个环境不支持 auth
    ///（测试 / 探针 / `scope.mcp()` 那条路径）。
    ///
    /// ⚠️ 漏接线不会报错 —— 只会让 `action=auth` 如实回「这个环境不支持 auth」。
    auth: Option<Arc<McpAuthDeps>>,
    /// 等 `Pending` 的上限（测试可以缩到毫秒）。
    auth_wait: Duration,
    /// ⭐ **装 / 卸 server 后通知界面刷新**（#1691）—— `None` = 无界面（测试 / 探针）。
    /// 跟 `TodoNotifier` 同构：漏接不报错，只是 agent 装完右栏启动台不刷。
    notifier: Option<Arc<dyn McpChangedNotifier>>,
}

impl LegionMcpTool {
    pub fn new(
        agent_id: Option<&str>,
        registry: Arc<Mutex<McpRegistry>>,
        manager: Arc<Mutex<McpManager>>,
        mcp_dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            agent_id: agent_id.map(String::from),
            registry,
            manager,
            mcp_dir: mcp_dir.into(),
            mount_now: None,
            roots: None,
            auth: None,
            auth_wait: DEFAULT_AUTH_WAIT,
            notifier: None,
        }
    }

    /// ⭐⭐ **这个 tool 该把配置写到哪、注册成什么 id**（#465，C 方案）。
    ///
    /// # 两条路
    ///
    /// | 谁在装 | 落盘 | 注册表 key |
    /// |---|---|---|
    /// | agent（有 `agent_id`） | `profiles/<agent>/mcp/<短名>.toml` | `<agent>.<短名>` |
    /// | 人 / 测试（无 `agent_id`） | `~/.legion/mcp/<短名>.toml` | `<短名>` |
    ///
    /// # ⚠️ 为什么 id 要加前缀，而不是加元组索引
    ///
    /// `McpManager.servers` 是 `HashMap<String, Entry>` —— **全局单例**。
    /// 如果 t1 和 t2 各有一个 `gitea.toml` 都注册成 `"gitea"`，后装的会覆盖先装的。
    ///
    /// ⇒ 把命名空间**拼进 id**（`t1.gitea` / `t2.gitea`），key 天然唯一，
    ///   `HashMap` 一行不用改。
    ///
    /// ⭐ 这也是煊 2026-11-13 拍板的方向：
    ///
    /// > 我们用 c 方案 + install。attach 的回显来解决。
    /// > a 方案有点黑箱了，不合适。
    ///
    /// 『黑箱』指的是「attach 短名自动找私有」那种 PATH 式 fallback ——
    /// 同一个动作在不同 agent 手里指向不同 server，而且看不出来。
    fn target(&self, short: &str) -> (std::path::PathBuf, String) {
        match self.agent_id.as_deref() {
            Some(agent) => {
                let dir = match &self.roots {
                    Some(r) => r.profile_mcp(agent),
                    // 生产：`mcp_dir` = `<data>/mcp` ⇒ parent 就是 `<data>`
                    None => self
                        .mcp_dir
                        .parent()
                        .unwrap_or(&self.mcp_dir)
                        .join("profiles")
                        .join(agent)
                        .join("mcp"),
                };
                (
                    dir.join(format!("{short}.toml")),
                    format!("{agent}.{short}"),
                )
            }
            None => (
                self.mcp_dir.join(format!("{short}.toml")),
                short.to_string(),
            ),
        }
    }

    /// ⭐ **从完整 id 反推它该在哪个文件**（`target` 的逆运算，`remove` 用）。
    ///
    /// ```text
    /// "t1.gitea"  → ~/.legion/profiles/t1/mcp/gitea.toml
    /// "gitea"     → ~/.legion/mcp/gitea.toml
    /// ```
    ///
    /// ⚠️ **只有 `自己.` 前缀才反推成私有路径** —— 别人的私有（`t2.gitea`）不该被
    /// 反推到 `profiles/t2/mcp/`，否则「猜一个路径就能删别人的配置」。
    /// 那种情况统一按公共路径算，**删不到就是删不到**（会落在报错里）。
    fn config_path_of(&self, full_id: &str) -> std::path::PathBuf {
        if let Some(agent) = self.agent_id.as_deref() {
            if let Some(short) = full_id.strip_prefix(&format!("{agent}.")) {
                let (p, _) = self.target(short);
                return p;
            }
        }
        self.mcp_dir.join(format!("{full_id}.toml"))
    }

    /// ⭐⭐ **找不到 id 时，把「你可能想找的」列出来**（#465）。
    ///
    /// # ⚠️ 为什么是**报错带提示**，不是**自动 fallback**
    ///
    /// 煊 2026-11-13 拍板：
    ///
    /// > `attach='gitea'` 自动选最优这个策略我们还是不做了。
    /// > 因为黑箱操作 agent 理解不了，可能会进入侦探模式。
    ///
    /// 对。有 fallback 时 `attach gitea` 的实际目标取决于「你有没有同名私有」：
    ///
    /// | agent | `attach gitea` 实际挂到 |
    /// |---|---|
    /// | t1（有 `t1.gitea`） | `t1.gitea` |
    /// | t2（没有） | 公共 `gitea` |
    ///
    /// **同一个动作指向不同 server，而且从返回里看不出来。** 那比报错糟得多 ——
    /// 报错至少是**看得见的**，agent 可以据此纠正。
    ///
    /// ⇒ 做法：不猜，但**把候选摆出来**，让 agent 自己选。
    ///
    /// ```text
    /// ✗ 没有叫 "gitea" 的 server
    ///
    /// 你可能是想找（同一个短名的其他归属）：
    ///   · t1.gitea   ← 你自己的
    ///
    /// 用完整 id：action=attach id=t1.gitea
    /// ```
    fn not_found(&self, id: &str, mgr: &McpManager) -> anyhow::Error {
        // 短名相同、但带前缀的那些（`t1.gitea` / `t2.gitea` 之于 `gitea`）
        let candidates: Vec<String> = mgr
            .list()
            .iter()
            .map(|(existing, _, _)| existing.to_string())
            .filter(|existing| {
                existing != id
                    && existing
                        .rsplit_once('.')
                        .is_some_and(|(_, short)| short == id)
            })
            .collect();

        // 反过来：传了全名但注册的是短名（少见，但报错要说清）
        let bare = (!candidates.is_empty()).then_some(());
        let _ = bare;

        if candidates.is_empty() {
            return anyhow::anyhow!(
                "没有叫 {id:?} 的 server —— 先 install 它，或者 action=list 看看有哪些。"
            );
        }

        let mine: Vec<&String> = candidates
            .iter()
            .filter(|c| {
                self.agent_id
                    .as_deref()
                    .is_some_and(|a| c.starts_with(&format!("{a}.")))
            })
            .collect();
        let others: Vec<&String> = candidates.iter().filter(|c| !mine.contains(c)).collect();

        let mut lines = format!("没有叫 {id:?} 的 server。\n\n同一个短名的还有：");
        if !mine.is_empty() {
            lines.push_str(&format!(
                "\n  · {}  ← **你自己的**（用 action=attach id={}）",
                mine[0], mine[0]
            ));
        }
        for o in &others {
            lines.push_str(&format!("\n  · {o}  ← 别人的私人 server，你挂不上"));
        }
        lines.push_str(
            "\n\n⚠️ 私有 MCP 的注册名带 `<agent>.` 前缀 —— \
             这样不同 agent 可以各叫一个同名 server 而不撞车。",
        );
        anyhow::anyhow!(lines)
    }

    /// ⭐ 指定数据根（**测试专用**；生产不调它，走 `Roots::detect()`）。
    ///
    /// 判据：`install` 里每一处「要读 ~/.legion 某个位置」都应该走 `self.roots()`，
    /// 否则就会有一条路径**测试造不出来**（只能靠用户环境），那种测试是假绿。
    pub fn with_roots(mut self, roots: legion_core::Roots) -> Self {
        self.roots = Some(roots);
        self
    }

    /// 生产走 `detect()`，测试走注入的那份。
    fn roots(&self) -> legion_core::Roots {
        self.roots
            .clone()
            .unwrap_or_else(legion_core::Roots::detect)
    }

    /// ⭐⭐ **磁盘 → 内存对账**（#524）—— 读之前先让内存追上磁盘。
    ///
    /// # 为什么要抽成方法（而不是在 `action_list` 里内联）
    ///
    /// 需要它的**不止** `list`：
    ///
    /// | 动作 | 不调它的后果 |
    /// |---|---|
    /// | `list` | 看到旧值 —— #524 的原始症状 |
    /// | `attach` | **判据 A2 红**：用户删掉 toml 的 `owner` 行，`attach` 仍按内存里的旧 owner 拒你 |
    ///
    /// 而 agent **完全可能不 `list` 就直接 `attach`**（它已经知道 id 了）。
    /// 各写一份的话，早晚有一边忘了调 —— 症状是「改了配置，一半动作生效一半不生效」，
    /// 比全都不生效更难查（跟 `to_toml` 漏写 `enabled` 是同一类：
    /// 两处该说同一件事的代码，必然漂移）。
    ///
    /// # 为什么「失败不挡路」
    ///
    /// 对账失败 = 有配置文件解析不了。那时**内存里那份仍然可用**
    /// （C1：解析失败保留旧值），只是这一次拿到的可能是旧的。
    /// 为了「一个 toml 语法错」让 `list` / `attach` 整个失败，比拿到旧值更糟。
    /// ⇒ 说清楚（日志），不静默，但不挡路。
    ///
    /// ⚠️ 只有**锁中毒**才返回 `Err` —— 那意味着某个持锁线程 panic 了，
    /// 整个 manager 状态不可信，不该装作没事继续。
    ///
    /// ⚠️ `eprintln!` 在打包版看不见（stdout/stderr 都指向 /dev/null）——
    /// 这是已知缺口（11-13 记过、11-15 又犯过），见 PR 的「没做的」。
    fn sync_with_disk(&self) -> anyhow::Result<()> {
        let roots = self.roots();
        let mut m = self
            .manager
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;
        let sync = legion_core::mcp::loader::sync_from_disk(&mut m, &roots);
        if !sync.load.failed.is_empty() {
            eprintln!(
                "[legion] MCP 对账有 {} 个问题（下面看到的部分值可能是旧的）",
                sync.load.failed.len()
            );
            for f in &sync.load.failed {
                eprintln!("  {} -> {}", f.path.display(), f.reason);
            }
        }
        Ok(())
    }

    /// ⭐ 装上「attach 立即生效」的通道（issue #216）。
    ///
    /// ⚠️ **漏掉这一行 = attach 退回等下一个 turn**，而且**不报错**
    /// （跟 `with_mount_source` 漏接线是同一类静默失效）。
    pub fn with_mount_now(mut self, mount_now: Arc<dyn MountNow>) -> Self {
        self.mount_now = Some(mount_now);
        self
    }

    /// ⭐ **装上 `action=auth` 的两样依赖**（#1615）—— 进程里那唯一一个 `AuthCoordinator` + 壳注入的 opener。
    ///
    /// ⚠️ **漏调它 = `action=auth` 如实回「这个环境不支持 auth」**（不静默成功）。
    /// 生产路径见 `host.rs` 的 `with_mcp_auth`（缺了它 agent 就只能请人去 MCP 面板点连接）。
    pub fn with_auth(mut self, deps: Arc<McpAuthDeps>) -> Self {
        self.auth = Some(deps);
        self
    }

    /// ⭐ 接上「装 / 卸后通知界面刷新」那个口（#1691）。
    ///
    /// ⚠️ 跟 todo/schedule 的 `with_notifier` 同构：漏接不报错，
    /// 只是 agent 装完 server 后右栏启动台不出现新入口。
    pub fn with_notifier(mut self, notifier: Arc<dyn McpChangedNotifier>) -> Self {
        self.notifier = Some(notifier);
        self
    }

    /// 装 / 卸成功后叫一声。**只在 core 返回 Ok 之后调**
    ///（失败时配置可能已经变了，但那不是「装好了一个 server」）。
    fn notify_changed(&self) {
        if let Some(n) = &self.notifier {
            n.changed();
        }
    }

    /// 测试用：把等 `Pending` 的上限缩到能在一个用例里跑完。
    pub fn with_auth_wait(mut self, d: Duration) -> Self {
        self.auth_wait = d;
        self
    }
}

#[async_trait]
impl Tool for LegionMcpTool {
    fn spec(&self) -> ToolSpec {
        // ⚠️ 声明只在 `PlatformToolset` 写一份，这里从它读（读不到就 panic）。
        //    **绝不在这里抄第二份** —— 抄了就会漂移（`tools.rs` 的规矩）。
        crate::tools::platform_spec(legion_core::domain::mcp_tools::NAME)
    }

    async fn call(&self, arguments: &str) -> anyhow::Result<String> {
        let args: serde_json::Value = serde_json::from_str(arguments)
            .map_err(|e| anyhow::anyhow!("参数不是合法 JSON：{e}"))?;
        let action = args
            .get("action")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("缺少 action"))?;

        match action {
            "list" => self.action_list(),
            "install" => self.action_install(&args),
            "remove" => self.action_remove(&args),
            "attach" => self.action_attach(&args),
            "detach" => self.action_detach(&args),
            "restart" => self.action_restart(&args),
            "auth" => self.action_auth(&args).await,
            other => Err(anyhow::anyhow!(
                "不认识的 action {other:?}（可用：list / install / remove / attach / detach / restart / auth）"
            )),
        }
    }
}

impl LegionMcpTool {
    // ─────────────── list ───────────────

    fn action_list(&self) -> anyhow::Result<String> {
        // 「谁挂了它」反查：从 registry 出发（它才是**上下文**的事实源）
        let agent = self.require_agent()?;
        let mine: Vec<String> = self
            .registry
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP 注册表锁中毒"))?
            .servers_of(agent);

        self.sync_with_disk()?;

        let manager = self
            .manager
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;

        // ⭐⭐ **按归属分三段**（#444 阶段 4）
        //
        // ## 为什么必须分段（这是「看不到的边界会诱发取巧」的直接修法）
        //
        // 旧输出是**一个扁平数组** + 每条的 `attached_to_me` 布尔。结果：
        //
        // | 条目 | `attached_to_me` | 对 agent 来说 |
        // |---|---|---|
        // | 公共的、我没挂 | `false` | ← 一模一样 |
        // | **别人私有的、我不该碰** | `false` | ← 一模一样 |
        //
        // ⇒ agent 只能靠 id 名字猜（`t2gitea`？看起来像 t2 的）。
        // 而**名字不携带可信信息** —— 今天上午那起覆盖事故就是照名字猜出来的。
        //
        // ## 三段各给什么（读者错位：给 agent 的每个字都是每轮付的钱）
        //
        // | 段 | 内容 | 为什么不给更多 |
        // |---|---|---|
        // | `public` | 全字段 | 谁都能挂，值得看全 |
        // | `mine` | 全字段 | 我的，值得看全 |
        // | `others` | **只有 id + owner** | 反正挂不上；带上 tools / cost 是**白付 token** |
        let mut public = Vec::new();
        let mut owned = Vec::new();
        let mut others = Vec::new();

        for (id, cfg, status) in manager.list() {
            let attached = mine.iter().any(|m| m == id);

            // ⭐ 别人的私有 —— 只报「有这么个东西、是谁的」，到此为止
            if let Some(owner) = cfg.owner.as_deref() {
                if owner != agent {
                    others.push(serde_json::json!({
                        "id": id,
                        "owner": owner,
                    }));
                    continue;
                }
            }

            // ⚠️⭐ **不报状态**（2026-11-09 晚，煊定）
            //
            // > 「去掉这个 status 可能更好，不用告诉 agent 状态了。
            // > 因为状态不是 agent 要考虑的，而是 mcp-manager / legion 要考虑的。」
            //
            // ⚠️ 但 `error` 保留 —— 它不是状态，是「**拿不到工具，因为……**」。
            //    去掉它，agent 会以为这是个空 server，而不是坏了。
            let (tools, why, cost, cap, auth) = match status {
                // ⭐ 「被人停用」也要说清（#837）—— `Stopped` 是 **三种** 成因的合集：
                //
                //   ① 配置在、只是还没起   ⇒ attach 起得来
                //   ② 配置已删（僵尸）     ⇒ attach 起得来，但重启必丢（靠 `config_present` 分）
                //   ③ **配置在、被人停用** ⇒ **attach 当场被拒**（靠 `error` 分）
                //
                // 不填 `error` 的话，① 和 ③ 在 list 里**一字不差** ——
                // agent 只能去 attach 碰一次才知道是人关的。
                McpServerStatus::Stopped => {
                    // ⚠️ 只标「停用」，**不能**把这个分支整个填上：
                    //    真停用的定义在 `cfg.enabled`，不是「没起」本身。
                    let why = (!cfg.enabled).then(|| disabled_reason(id));
                    // ⚠️ 没起来 ⇒ `capability` 是 `None`（**没尝试连**），
                    //    不是「取到了 0 个」—— 那是两件事，见 `Installed::capability`。
                    (0, why, None, None, None)
                }
                // ⭐ **成本也一起报**（#341）：装它的代价，跟「有几个工具」并列
                //
                // ⚠️⚠️ **工具面没取到时成本是 `None`（JSON `null`），不是 0**
                // （#1058，2026-11-29 真机量的）。
                //
                // `cap.cost` 是拿 `cap.tools` 算出来的 —— 没取到时它是个**空 vec
                // 算出来的 0**，而这个 0 在界面上读作「装它不花钱」，真相是
                // 「不知道它有几个工具、所以不知道要花多少」。
                //
                // 这跟 `Stopped` 给 `None` 是同一条口径：「没标注 ≠ 标注为零」。
                // 2026-11-29 实测：`tools/list` 401 的 server 在 `list` 里报
                // `{"tools":0,"cost":{"tools_tokens_est":0}}` + `error:null` ——
                // 三处都像「这 server 什么都没有」，而它其实在等一次登录。
                McpServerStatus::Ready(cap) => (
                    cap.tools.len(),
                    None,
                    cap.probe.fetched().then_some(&cap.cost),
                    Some(cap),
                    None,
                ),
                McpServerStatus::Failed { why, auth } => {
                    (0, Some(why.clone()), None, None, auth.as_ref())
                }
            };
            // ⭐ 磁盘上有没有它的配置（issue #175 的 P3，t1 提的）
            //
            // ⚠️ 为什么需要（去掉 `state` 之后它**更不能少**）：
            //    `tools: 0` 有两种完全不同的成因 ——
            //
            //     配置在、只是没起   ⇒ attach 起得来，重启后还在
            //     配置已删（僵尸）   ⇒ attach 也起得来（Entry 里还留着 config！），
            //                          但**重启必丢**，而且磁盘上什么都没了
            //
            // 不看这个字段，两者在 `list` 里**一字不差**。
            // ⭐ 按归属反推路径（私有的在 `profiles/<agent>/mcp/`）
            let config_present = self.config_path_of(id).exists();

            // ⭐⭐ **此刻有没有调用压着它、压了多久**（#858）
            //
            // ## 为什么非报不可
            //
            // `tools/call` 最长 120s（`STDIO_CALL_TIMEOUT`，见 #857）—— 但这个上限
            // **不杀进程**，僵死的 server 会每次调用都耗满。一个调用卡住之后：
            //
            // | 这条 | 显示 |
            // |---|---|
            // | `tools` | 照常有数 |
            // | `error` | 照常 `null` |
            // | 调用 | 调不动 |
            //
            // ⇒ agent 只能得出「它不回应」，而**说不出「它已经卡了 6 分钟」**。
            // 而「多久了」正是它决定「再等还是换路」的唯一依据。
            //
            // ## ⚠️ 报的是**事实**，不是判断
            //
            // 不写「卡住了」——那是要阈值才能下的结论，而阈值会腐烂
            // （OCR 实测同一个调用 50s 报错、复测 7.8s 成功，跨两个数量级）。
            // 一个 `Ready` 的 server 有调用在飞是**正常**的，不是故障。
            let in_flight = manager.in_flight_of(id);
            // ⭐ **连续几次调用都以超时收场、最近一次多久之前**（#960）
            let timeouts = manager.timeouts_of(id);

            let entry = serde_json::json!({
                "id": id,
                "name": cfg.name,
                "tools": tools,
                // ⭐⭐ **工具面到底怎么了**（#1058，2026-11-29 补）
                //
                // ## 为什么这条漏了
                //
                // `install` 的回执和这里报的是**同一个事实**，但各写了一份投影：
                // 回执那份在 #1180/#1184 修过了（五态 + 登录入口），**工具这条路没人看**。
                //
                // 2026-11-29 真机实测（0.5.6 包，假 `tools/list`=401 的 server）：
                //
                // ```text
                // install → needs_auth: true + 登录入口 + 「要你先登录」   ← 对
                // list    → {"tools":0, "error":null, "cost":{…0…}}      ← 三个谎
                // ```
                //
                // agent 平时不是靠 `install` 知道有这个 server 的 —— 它 `list` 一眼扫过去。
                // 那一眼里「要登录」和「本来就没工具」**一字不差**。
                //
                // ## 只有 `Ready` 才有它
                //
                // `null` = **没连接过**（`Stopped` / `Failed`）⇒ 没握手就没探测，
                // 工具面未知 —— 跟 `cost` / `title` 同一个语义。
                //
                // ⚠️ 别用 `tools == 0` 反推工具面：取不到时它也是 0。判就判这里。
                //
                // ⭐⭐ **`initialize` 就 401 的那类 server 也要能说「要登录」**
                //
                // 以前这里只有 `cap.map(from_cap)`，而 `cap` 只从 `Ready` 来 ⇒
                // 停在一句话里的 `Failed` 一律投影成 `null`。2026-11-29 真机实测：
                // Sentry 在 `list` 里报 `capability: null`，而它明明已经带着入口地址。
                //
                // ⇒ 两个来源投影到**同一个类型**（`CapabilityOutcome`），
                //    界面和 agent 都不必写两套判断。
                "capability": cap
                    .map(legion_core::mcp::install::CapabilityOutcome::from_cap)
                    .or_else(|| {
                        auth.map(|a| {
                            legion_core::mcp::install::CapabilityOutcome::from_auth_challenge(
                                a,
                                why.as_deref().unwrap_or(""),
                            )
                        })
                    }),
                // ⚠️ 失败原因**原样照抄**，不加工 —— 至少能让人搜
                "error": why,
                // ⭐⭐ **server 自己说的「我是干嘛的」**（#315 的剩下那一半）
                //
                // ## 为什么在 list 而不在 HUD
                //
                // HUD 每轮都要付 token。`description` / `title` 短（实测 14~33 字符），
                // 放 HUD 划算；但 **`instructions` magpie 实测 656 字符** ——
                // 每轮付 656 × 轮数 就为了说一句「怎么用」，那是白烧（#230 已论）。
                //
                // ⇒ **长的待按需查的地方，短的待每轮付钱的地方。**
                // list 就是那个「按需查」的地方 —— agent 主动调，付一次。
                //
                // ⚠️ `null` = 没起来（Stopped / Failed）—— 没握手就拿不到 `serverInfo`。
                //    跟 `cost` 同一个语义：null 是「不知道」，不是「没有」。
                "title": cap.and_then(|c| c.title.clone()),
                "description": cap.and_then(|c| c.description.clone()),
                "instructions": cap.and_then(|c| c.instructions.as_deref()).map(clip_instructions),
                // ⭐ 挂给我了没
                "attached_to_me": attached,
                // ⭐ 配置还在不在磁盘上
                "config_present": config_present,
                // ⭐⭐ **有调用压着时报出来**（#858）—— `null` = 此刻没有调用
                //
                // ```json
                // "in_flight": {"calls": 1, "oldest_ms": 340512}
                // ```
                //
                // ⚠️ `calls` 含**排队等连接锁**的那些（一个卡住会让他们全排着）——
                //    只报「正在跑的那个」会把「5 个堆住了」显示成「1 个」。
                // ⚠️ `oldest_ms` 是**读的时候现算**的，所以它会随每次 `list` 增长。
                "in_flight": in_flight.map(|f| {
                    serde_json::json!({
                        "calls": f.calls,
                        "oldest_ms": f.oldest.as_millis() as u64,
                    })
                }),
                // ⭐⭐ **连续几次调用都以超时收场**（#960）—— `null` = 没有连续超时
                //
                // ```json
                // "consecutive_timeouts": {"count": 3, "since_last_ms": 240000}
                // ```
                //
                // ## 为什么报「连续」而不是「累计」
                //
                // 累计会把一个偶发慢的 server 永久标成可疑，而且永远降不下来；
                // 连续 = 只要有一次调用**有结果**（成功 / 非超时的错）就归零。
                //
                // ## ⚠️ 报事实，不报「它僵死了」
                //
                // 一个真跑 180s 的 OCR 工具（#832）也会连续超时。阈值（「N 次算死」）
                // 会腐烂，而且判死的下一步天然是重启 —— 重启有状态的 server = 清库。
                // 重不重启看业务，数字摆在这里让人/agent 自己判。
                //
                // ⚠️ `since_last_ms` 是**读的时候现算**的，所以它随每次 `list` 增长。
                "consecutive_timeouts": timeouts.map(|t| {
                    serde_json::json!({
                        "count": t.count,
                        "since_last_ms": t.since_last.as_millis() as u64,
                    })
                }),
                // ⭐ **装它要多少 token**（#341）
                //
                // ## 为什么要把这个报给 agent
                //
                // 「这几个工具能用」和「用它们要花多少 context」是**同一件事的两面**。
                // 只报工具数，agent 只知道「有 269 个工具」，不知道那要 8.8 万 token
                // （tushare 实测）—— **看不见的成本，没法决策**。
                //
                // ⚠️ 是**估算**（cl100k_base 基准），字段名带 `_est`。
                //    它够用来比较「这个 server 比那个贵一倍」，不够用来算账。
                //
                // ⚠️ `null` = 没起来（Stopped / Failed），不是「成本为零」。
                //    两者区别很重要：前者是「不知道」，后者是「真的免费」。
                "cost": cost.map(|c| {
                    let (name, desc, schema, overhead) = c.breakdown();
                    serde_json::json!({
                        "tools_tokens_est": c.tools_tokens_est,
                        "breakdown": {
                            "name_tokens_est": name,
                            "description_tokens_est": desc,
                            "schema_tokens_est": schema,
                            // ⚠️ 第四块：JSON 结构开销（键名/花括号/引号）。
                            //    它不可优化，但**不报出来**会让人以为「三块加起来就该等于总数」，
                            //    然后怀疑数字算错了。
                            "json_overhead_tokens_est": overhead,
                        },
                    })
                }),
            });

            if cfg.owner.as_deref() == Some(agent) {
                owned.push(entry);
            } else {
                // owner 是 None ⇒ 公共（客厅）
                public.push(entry);
            }
        }

        // ⚠️ 也报「我挂着但 manager 里没有」的悬空引用 ——
        //    那是 bug 现场，不能藏（正常流程不会出现，出现了要能看见）。
        //
        // ⚠️ 只在 public + mine 里找：`others` 里的是别人的，我本来就不该挂上；
        //    真挂上了也是有东西坏了，但不该拿它去污染这条判据。
        let dangling: Vec<&String> = mine
            .iter()
            .filter(|m| {
                !public.iter().any(|s| s["id"] == m.as_str())
                    && !owned.iter().any(|s| s["id"] == m.as_str())
            })
            .collect();

        Ok(serde_json::to_string_pretty(&serde_json::json!({
            "mcp_dir": self.mcp_dir.display().to_string(),
            // ⭐ 三段：公共（谁都能挂）/ 我的（只有我能挂）/ 别人的（我挂不上）
            "public": public,
            "mine": owned,
            "others": others,
            "dangling_attachments": dangling,
            // ⚠️ `hint` 只在**真有别人的**时候出现 —— 没这条时多说一句就是白付 token
            "hint": if others.is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::json!(
                    "`others` 里是**别的 agent 的**私人 server（只有 id 和 owner）—— \
                     你挂不上它们，也别去改它们。要用就自己 install 一份。"
                )
            },
        }))?)
    }

    // ─────────────── install ───────────────

    fn action_install(&self, args: &serde_json::Value) -> anyhow::Result<String> {
        let short = self.require_id(args)?;
        let transport = Self::transport_from_args(args)?;

        // ⭐⭐ **业务在 core**（`legion_core::mcp::install`）—— 这里只做两件事：
        //
        // 1. 把 JSON 参数解析成 `InstallRequest`（**壳的活**）
        // 2. **归属从身份 + 意图来** —— 这是 tool 层的策略
        //
        // ⭐ #1159（煊 2026-11-28 拍板）：**不限总管**。默认所有人装到自己私有，
        //    `shared=true` 才进公共。理由：公共 MCP 是常态、私人是例外，
        //    而「谁能装公共」不是安全边界（能调什么最终由 server 自己的凭据决定）。
        //
        // ⚠️ 但 `shared` **不是 `to=`**（那种假原语在 #444 已否）：它只能选
        //    「自己 / 公共」两位，**换不来别人的私有区** —— owner 要么是自己，要么是 None。
        //    所以它不伪造身份，只表达意图。
        //
        // ⚠️ 短名带 `.` 的拦截、id 拼前缀、覆盖语义、三段式锁 —— 全在 core，
        //    因为**界面装的时候也要同一套**。抄一遍一定会分叉。
        let shared = read_bool(args, "shared")?;
        let owner = if shared { None } else { self.agent_id.clone() };
        // 「装成公共」有两条路：显式 `shared=true`，或**根本没有 agent 身份**
        // （人 / 探针 —— `agent_id` 本身是 `None`）。两者落盘完全一样，
        // 提示文案也该一样；否则无身份那条会以为「装的是自己的」。
        let is_public = owner.is_none();

        // ⭐ #1657：dgc 自营 MCP 标记（JSON 侧 camelCase，跟 McpServerConfig 一致）。
        //    只有 registry 带标记的条目才传 true；普通安装不传 = false。
        let dgc_credential = read_bool(args, "dgcCredential")?;

        let req = legion_core::mcp::install::InstallRequest {
            icon: args.get("icon").and_then(|v| v.as_str()).map(String::from),
            short: short.clone(),
            name: args.get("name").and_then(|v| v.as_str()).map(String::from),
            owner,
            transport,
            dgc_credential,
        };

        let out = legion_core::mcp::install::install(&self.manager, &self.roots(), req)
            .map_err(|e| anyhow::anyhow!(e.to_string()))?;

        // ⭐ 装成功了 → 告诉界面重拉 server 清单（#1691）。
        //    core install() 返回前已握手 + adopt，capability 里有 tools ⇒
        //    此刻前端 loadInstalled() 拉到的 entrypoints 是就绪的。
        self.notify_changed();

        // ⭐⭐ **回显完整 id** —— 私有装成 `t1.gitea` 而不是 `gitea`。
        //
        // 为什么这项不能省：agent 传的是短名 `gitea`，实际注册的却带前缀。
        // 不回显的话，它下一步 `attach gitea` 会失败，而**不知道为什么会失败**
        // —— 那正是今天一直在修的那类静默失效。
        // ⭐⭐ **第一句必须说真话**（#1058 阶段 0.5）。
        //
        // 2026-11-28 实测：`initialize` 通、`tools/list` 401 的 server，全程报
        // 「装好并握手成功（0 个工具）」，注册表绿点 —— 人看不出要登录。
        // 现在按能力面四态分流，「要登录」是**类型**（`capability.needsAuth`）而不是文案。
        let status_line = install_status_line(&out);
        let hint = if is_public {
            // ⚠️ 公共这条必须说清「凭据只看公共层」：现在的开启成本低了，
            //    任何 agent 都能装公共，而它手里往往只有自己的私人 secret。
            //    不说的话，症状是「装好了、握手失败、但看不出是凭据作用域错了」。
            format!(
                "{}这是**公共** server：id 就是 `{}`\
                 （所有 agent 共用这个名字，不带前缀），任何 agent 都能 attach。\n\n\
                 ⚠️ 公共配置里的 `${{secret:x}}` 只读公共凭据层（`~/.legion/secrets/`），\
                 **读不到任何 agent 的私有 secrets**。要用自己的凭据就**去掉 shared**重装成私有。\n\
                 还有一步：调 action=attach id={} 才会出现在你的 schema 里。",
                status_line, out.id, out.id
            )
        } else if out.id != short {
            format!(
                "{}\n\n\
                 ⚠️ 注册名是 **{}**（不是 {}）—— 私有 MCP 自动带 \"<agent>.\" 前缀，\
                 这样不同 agent 可以各叫 {} 而不撞车。\n\
                 调 action=attach id={} 才会出现在你的 schema 里。",
                status_line, out.id, short, short, out.id
            )
        } else {
            format!(
                "{}\
                 ⚠️ 还没挂给你 —— 调 action=attach id={} 才会出现在你的 schema 里。",
                status_line, out.id
            )
        };

        Ok(serde_json::to_string_pretty(&serde_json::json!({
            "status": "connected",
            "id": out.id,
            "requested_id": short,
            "toml": out.toml.display().to_string(),
            "replaced_existing": out.replaced,
            "tool_count": out.tool_count,
            "tools": out.tools,
            // ⭐ 能力面到底怎么了（#1058 阶段 0.5）—— 调用方一律看这个，
            //    别再用 `tool_count == 0` 反推（那有两个答案）。
            "capability": out.capability,
            "needs_auth": out.capability.as_ref().map(|c| c.needs_auth).unwrap_or(false),
            "warnings": out.warnings,
            "hint": hint,
        }))?)
    }

    /// JSON 参数 → [`McpTransport`]（**壳的活**：参数形状只属于 tool 这一层）。
    fn transport_from_args(args: &serde_json::Value) -> anyhow::Result<McpTransport> {
        let kind = args
            .get("transport")
            .and_then(|v| v.as_str())
            .unwrap_or("stdio");
        let env = read_str_map(args, "env")?;
        let headers = read_str_map(args, "headers")?;

        Ok(match kind {
            "stdio" => McpTransport::Stdio {
                command: args
                    .get("command")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("stdio 需要 command"))?
                    .to_string(),
                args: args
                    .get("args")
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|x| x.as_str().map(String::from))
                            .collect()
                    })
                    .unwrap_or_default(),
                env: env.into_iter().collect(),
            },
            "http" => McpTransport::Http {
                url: args
                    .get("url")
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| anyhow::anyhow!("http 需要 url"))?
                    .to_string(),
                headers: headers.into_iter().collect(),
            },
            other => {
                return Err(anyhow::anyhow!(
                    "不认识的 transport {other:?}（只支持 stdio / http）"
                ))
            }
        })
    }

    // ─────────────── remove ───────────────

    fn action_remove(&self, args: &serde_json::Value) -> anyhow::Result<String> {
        let id = self.require_id(args)?;
        let roots = self.roots();

        // ⭐⭐ **归属校验 —— 必须在动任何东西之前**（#833）
        //
        // ## 为什么换成 core 之后这条不能省
        //
        // `install::remove` 用 `loader::find_config` 找文件，而那个函数**会扫
        // 所有 `profiles/*/mcp/`**（它必须跟 `scan_all` 同一批目录，否则会出现
        // 「明明在呀、但点编辑说没文件」）。⇒ `id = "t2.gitea"` 能直接命中 t2 的配置。
        //
        // 老实现（`std::fs::remove_file` + `config_path_of`）只拼**自己**的路径，
        // 对别人的私有删不到文件 —— 但那是「路径拼错」带来的**偶然**保护，
        // 不是策略：它照样会先 `shutdown` + `unregister` 别人的 server，然后
        // 回一句 `{"stopped": true, "unregistered": true, "toml_deleted": false}` +
        // 「可以重新 install 同名了」—— **做了一半坏事，还报成功**。
        // （`remove_已加载的别人的私有也被拒` 在修前就是这条现场。）
        //
        // ⇒ 换成 core 必须把保护**显式**补上，否则从「删不到文件」变成「连文件一起删」。
        //
        // ## 为什么查两处
        //
        // | 它可能在哪 | 用哪个查 | 漏了会怎样 |
        // |---|---|---|
        // | 内存（已加载） | `owner_of` —— 归属层唯一事实源 | 运行时 install 出来的能删 |
        // | 盘上（还没加载） | `find_config` 的第二个返回值就是 owner | 重启前刚写盘的能删 |
        //
        // ⚠️ `attach` 用的是 `owner_of` 这**一个**出口。两个动作对「别人的」
        // 必须给同样的答案 —— 否则 agent 会把「挂不上但能删」当成正常。
        {
            let mgr = self
                .manager
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;
            if let Some(Some(owner)) = mgr.owner_of(&id) {
                Self::ensure_removable(&id, self.agent_id.as_deref(), owner)?;
            }
            // ⚠️ 锁必须在这块里 drop 干净 —— 下面 `install::remove` 内部要**再锁一次**，
            //    而 `std::sync::Mutex` 不可重入：持着锁调它 = 当场死锁。
        }
        if let Some((_path, Some(owner))) = legion_core::mcp::loader::find_config(&roots, &id) {
            Self::ensure_removable(&id, self.agent_id.as_deref(), owner.as_str())?;
        }

        // ② **业务在 core** —— 收进程 → 移回收站 → 摘注册 → 清开关记录。
        //    这里只管两件 core 不该知道的事：**归属策略**和 **attach 记录**。
        //    （`action_install` 调 `install::install` 是同一个形状。）
        //
        // ⚠️ 这里有两张表，都容易叫「注册表」：
        //
        // | 表 | 记什么 | 谁清 |
        // |---|---|---|
        // | `mgr.servers` | **平台持有哪些 server**（含配置 + 连接） | core 里的 `unregister` |
        // | `self.registry` | **哪个 agent 挂了哪个 server** | 下面的 `forget_server` |
        //
        // 🐛 2026-11-03 的 bug 正是漏了第一张 ⇒ 同一个 id 永远重名、卸载后再也装不回来。
        let removed = legion_core::mcp::install::remove(&self.manager, &roots, &id)
            .map_err(|e| anyhow::anyhow!("删不掉 {id:?}：{e}"))?;

        // ⭐ 删成功了 → 告诉界面重拉 server 清单（#1691）。
        self.notify_changed();

        // ③ 摘 attach 记录 —— 按 agent 归属，是适配层的概念，core 不管。
        //    跟 IPC 的 `remove_mcp_server` 同一分工（那边也是 core 成功之后才做，
        //    免得删失败时动了 agent 手里的东西）。
        let detached_from = self
            .registry
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP 注册表锁中毒"))?
            .forget_server(&id);

        // ④ 「本来就没有」要报错 —— 不能静默成功。
        //
        // `install::remove` 对不存在的 id 是**容忍**的（它可能是刚被 sync 摘掉的，
        // 对那种情况「移文件」仍然有意义）。但 agent 传一个拼错的 id 时，沉默 = 灾难。
        if !removed.was_registered && removed.trash.is_none() {
            return Err(anyhow::anyhow!(
                "没有叫 {id:?} 的 server（注册表里没有，盘上也没有它的配置）。\n\
                 用 action=list 看看有哪些。"
            ));
        }

        // ⑤ 回执：每个字段都要回答一个「真做了没有」，且对得上盘上的事实
        //
        // ⚠️ 这里故意**不写** `stopped` —— `install::remove` 内部是
        //    `shutdown(...).ok()`，结果被吞了，我拿不到「真的停了没」。
        //    回执里编一个值，比不报更糟。「注册表里那条摘掉了没有」由 `unregistered` 回答。
        //
        // ⭐ #833 的教训：老回执三个字段全是 true，而盘上文件被硬删、
        //    回收站里没有、开关记录还在。**字段答的不是同一个问题。**
        let trash_note = match &removed.trash {
            Some(p) => format!(
                "配置已移到 **{}** —— 那是回收站，不是彻底删了（要恢复就移回去）。",
                p.display()
            ),
            None => "它没有配置文件（运行时注册的那种），所以没东西进回收站。".to_string(),
        };
        let state_note = if removed.cleared_state {
            "开关记录也清掉了 —— 重装同名不会继承「关着」。"
        } else {
            "本来就没有开关记录，没有要清的。"
        };

        Ok(serde_json::to_string_pretty(&serde_json::json!({
            "removed": id,
            // ⭐ 四个「真做了没有」的字段，缺一个就只能靠猜
            "unregistered": removed.was_registered,
            "trash": removed.trash.as_ref().map(|p| p.display().to_string()),
            "cleared_state": removed.cleared_state,
            "detached_from_agents": detached_from,
            "hint": format!("{trash_note}{state_note}"),
        }))?)
    }

    /// 归属校验的**唯一出口**（#833）：自己的 / 公共的能删，别人的私有不能。
    ///
    /// 抽成函数是因为 `action_remove` 要查**两处**（内存 + 盘上）——
    /// 两处各写一份判断，就是「同一规则两个出口」，迟早分叉。
    ///
    /// `me = None`（测试 / 探针环境没有 agent 身份）时**一律拒** ——
    /// 那种环境拿不到「我是谁」，而 `owner_of` 说的是「有人拥有它」。
    /// 不确定就拒，比「没有身份 ⇒ 跳过校验」安全。
    fn ensure_removable(id: &str, me: Option<&str>, owner: &str) -> anyhow::Result<()> {
        if me == Some(owner) {
            return Ok(());
        }
        Err(anyhow::anyhow!(
            "server {id:?} 是 **{owner}** 的私人 server，你不能删。\n\
             \n\
             归属来自 `McpServerConfig.owner`（install 时从 scope 自动填的）——\n\
             这是**结构约束**，不是命名约定：改名 / 换 id / 传参都绕不过去。\n\
             \n\
             想清掉它：让 {owner} 自己删，或者让用户在界面上删。"
        ))
    }

    /// 「这个 server 我能不能动」—— **存在 + 人没关 + 归属是我的**。
    ///
    /// # 为什么抽成一份（而不是 attach / restart 各写一遍）
    ///
    /// 这两条都是**安全边界**：`enabled=false` 是人的否决权（#314 §11.2），
    /// `owner` 是归属（#444 阶段 2）。各写一份的话，漂的方向永远是
    /// 「有一条路径能绕过」—— 而且绕过去的那条不会有测试红，因为没人往那儿写。
    ///
    /// ⚠️ 调用方**必须**先 `sync_with_disk()` —— 这里读的是内存里那份 config，
    ///    盘上改了 owner 而没对账的话，看到的是旧答案（#524 判据 A2）。
    ///
    /// ⚠️ 返回 `anyhow::Error` 而不是 `McpError`：这三道闸是**agent 域策略**
    ///    （谁是「我」、人关没关），core 不该知道这些。
    ///
    /// `what` 是给文案用的动词（「挂」/「重启」）—— 拒绝理由要说得像人话，
    /// 但**判据只有这一份**。
    fn ensure_usable(
        &self,
        mgr: &McpManager,
        id: &str,
        agent: &str,
        what: &str,
    ) -> anyhow::Result<()> {
        // ① 存在（报错带候选，不自动 fallback —— 见 `not_found`）
        if mgr.status(id).is_none() {
            return Err(self.not_found(id, mgr));
        }
        // ② 人关掉的不能由 agent 拉起 —— 否则 enable/disable 形同虚设
        if !mgr.is_enabled(id).unwrap_or(false) {
            return Err(anyhow::anyhow!(disabled_reason(id)));
        }
        // ③ 归属
        //
        // ⚠️ 拒绝时要把 owner 说出来：不说的话 agent 只知道「不行」，会去猜
        //    （改名冒充？换个 id？）。说清了它就知道这是**别人的**，
        //    该走的路是「找用户给你一份」。
        match mgr.owner_of(id) {
            // 公共（客厅）—— 谁都能用。这是 `owner = None` 的语义，不是「没设置」
            Some(None) => Ok(()),
            // 自己的
            Some(Some(owner)) if owner == agent => Ok(()),
            // 别人的私有 —— 拒
            Some(Some(owner)) => Err(anyhow::anyhow!(
                "server {id:?} 是 **{owner}** 的私人 server，你不能{what}。\n\
                 \n\
                 归属来自 `McpServerConfig.owner`（install 时从 scope 自动填的）——\n\
                 这是**结构约束**，不是命名约定：改名 / 换 id / 传参都绕不过去。\n\
                 \n\
                 想用的话：让用户给你装一份（你自己 install 出来的就是你的），\n\
                 或者用公共的那份（如果存在）。"
            )),
            None => Err(self.not_found(id, mgr)),
        }
    }

    // ─────────────── attach ───────────────

    fn action_attach(&self, args: &serde_json::Value) -> anyhow::Result<String> {
        let id = self.require_id(args)?;
        let agent = self.require_agent()?.to_string();

        // ⭐⭐ **先跟磁盘对账**（#524 判据 A2，2026-11-16）
        //
        // # 为什么 attach 也得调（只修 list 只修了一半）
        //
        // issue #524 的 A2 原文：
        //
        // > 删掉公共 toml 的 `owner` 行 → **不重启**，`attach` 立刻能挂上
        // > （抓「只修 list 漏 attach」）
        //
        // 不调的现场：`owner_of` 读的是**内存**里那份 config。
        // 用户把 `owner = "ade"` 删了，盘上已经是公共的，
        // 但下面 `mgr.owner_of(&id)` 仍报 `Some(Some("ade"))` ⇒ 拒你。
        // ⇒ agent 只能先 `list` 一次「撞」出对账，才能 attach —— 而没有理由要求它这么做。
        //
        // ⚠️ 位置：必须在 `mgr.status(&id)` / `owner_of` / `start` **之前**。
        // 对账可能 `register` 一个新配置或 `unregister` 一个旧的，
        // 先读内存的话读的是对账**前**的那份。
        self.sync_with_disk()?;

        // ⚠️ lazy start：没起就先起（这是 attach 的**兜底**，不是主路径）
        let started_now = {
            let mut mgr = self
                .manager
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;
            // ⭐ 三道闸（存在 / 人没关 / 归属是我的）—— **跟 `restart` 共用一份**
            //
            // ⚠️ 位置必须在下面 `start()` **之前**：`start()` 有副作用（起进程 / 建连接），
            //    先起再报错的话，一个**本来不属于你**的 server 会被你拉起来跑着 ——
            //    报错看起来拦住了，实际什么都没拦住（连接、成本、凭据全已经发生了）。
            self.ensure_usable(&mgr, &id, &agent, "挂")?;
            if matches!(mgr.status(&id), Some(McpServerStatus::Ready(_))) {
                false
            } else {
                // 兜底：正常情况启动时已经拉起（#314 批 1），这里只处理
                // 「起过一次但挂了」和「启动那一刻还没起完」。
                // ⚠️ 这**不是**懒启动的主路径 —— 主路径是 legion 启动即拉起。
                mgr.start(&id)
                    .map_err(|e| anyhow::anyhow!("server {id:?} 起不来：{e}"))?;
                true
            }
        };

        // ⭐ **agent 域过滤规则**（#314 批 4）
        //
        // `include` 是这个 agent 想要哪些工具 —— **规则，不是快照**：
        // 每 turn 按当前工具面重新求值（工具变了它跟着变，不用重 attach）。
        //
        // ⚠️ 它是**在平台域之上**再筛：平台 exclude 掉的，这里写什么都拿不回来。
        let filter = legion_core::domain::mcp::ToolFilter {
            include: read_glob_list(args, "include")?,
            // agent 不能设平台域 exclude —— 那是人的开关
            exclude: vec![],
        };

        // ⭐⭐ **include 一个都没匹配上 ⇒ 报错**（issue #471）
        //
        // ## 为什么必须在 `reg.attach` **之前**
        //
        // 注册表一旦挂上就留了一个**空集合**，而且 TTL 还要跑 2 小时 ——
        // agent 会觉得「挂上了」，其实什么都不在。先校验再挂，失败时注册表是干净的
        // （跟上面 owner 校验「必须在 start 之前」同一个道理）。
        let n = {
            let m = self
                .manager
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;
            // 全量工具面（未经任何过滤）
            let all: Vec<String> = m
                .capability(&id)
                .map(|c| c.tools.iter().map(|t| t.name.clone()).collect())
                .unwrap_or_default();
            // 平台域放行后的 —— `mount` 是那道**硬边界**的唯一出口
            let kept: Option<Vec<String>> = m
                .mount(&id)
                .ok()
                .map(|w| w.tools.iter().map(|t| t.name.clone()).collect());
            ensure_include_matches(&filter.include, &all, kept.as_deref())?;
            // ⭐ **实际会挂上的** = 平台放行 ∩ include。
            //
            // 拿不到 `mount`（还没握手完）就退回全量 —— 宁可报得大，
            // 也不能报 0 让 agent 以为没挂上。
            match kept {
                Some(k) => k.iter().filter(|t| filter.allows(t)).count(),
                None => all.iter().filter(|t| filter.allows(t)).count(),
            }
        };

        let was_attached = {
            let mut reg = self
                .registry
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP 注册表锁中毒"))?;
            let already = reg.servers_of(&agent).iter().any(|s| s == &id);
            // ⚠️ **重复 attach 也要调** —— 它更新规则（agent 改主意是正当的），
            //    但注册表内部**不重置 TTL 计时**（重复 attach 不是「使用」）。
            reg.attach(&agent, &id, filter.clone());
            already
        };

        // ⭐⭐ **立即生效**（issue #216）
        //
        // 注册表挂上 ≠ 工具进 schema。旧版这里只能等 `Stage::TurnStart`，
        // 于是 agent 挂完 MCP **这一轮什么都做不了，只能等人再说一句话** ——
        // 「不是慢，是缺一个人工触发器」。
        //
        // 加工具零错位风险（旧 schema 生成的 tool_calls 不可能包含没见过的工具），
        // 所以这里可以直接改工具集，**下一个 iter 就能调**。
        //
        // ⚠️ 失败**不算 attach 失败**：注册表已经挂上了，下个 turn 的
        //    `WorkbenchRefreshHook` 会再试一次。但 hint 必须**如实说没装上**，
        //    不能让 agent 以为能用（issue #216 判据 5：hint 是判据的一部分）。
        let (live, live_why) = match &self.mount_now {
            Some(m) => match m.mount_now(&agent, &id) {
                Ok(names) => (Some(names), None),
                Err(e) => (None, Some(e)),
            },
            None => (None, None),
        };

        let hint = match (&live, &live_why, self.mount_now.is_some()) {
            // ① 真装上了 —— 这才是默认该有的样子
            (Some(names), _, _) => format!(
                "已生效：{} 个工具**现在**就在你的 schema 里，同一轮的下一次 LLM 请求就能直接调（不用等下一个 turn）。",
                names.len()
            ),
            // ② 有通道但装失败 —— 说清原因，别让它以为能用
            (None, Some(why), _) => format!(
                "注册表挂上了，但工具这次**没装进 schema**：{why}。下一个 turn 开始时会自动重试。"
            ),
            // ③ 根本没有通道（测试 / 探针）—— 退回 turn 边界，如实说
            _ => "已挂上。工具在**下一个 turn 开始时**才会出现（当前 turn 内不可用）。".to_string(),
        };

        Ok(serde_json::to_string_pretty(&serde_json::json!({
            "attached": id,
            "agent": agent,
            "already_attached": was_attached,
            "started_now": started_now,
            "tool_count": n,
            // ⭐ 判据：`effective` 说的是「**现在**能不能调」，不是「注册表里有没有」
            "effective_now": live.is_some(),
            "installed_tools": live.unwrap_or_default(),
            "mount_error": live_why,
            "hint": hint
        }))?)
    }

    // ─────────────── detach ───────────────

    fn action_detach(&self, args: &serde_json::Value) -> anyhow::Result<String> {
        let id = self.require_id(args)?;
        let agent = self.require_agent()?.to_string();

        let was_attached = self
            .registry
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP 注册表锁中毒"))?
            .detach(&agent, &id);

        // ⚠️⚠️ **不停进程** —— 这是 legion 跟 workbuddy 的分界线。
        //    别的 agent 还挂着它，停了等于砸别人的碗。
        let still_running = self
            .manager
            .lock()
            .map(|m| matches!(m.status(&id), Some(McpServerStatus::Ready(_))))
            .unwrap_or(false);

        Ok(serde_json::to_string_pretty(&serde_json::json!({
            "detached": id,
            "agent": agent,
            "was_attached": was_attached,
            // ⭐ 这三个字段是判据：detach ≠ 卸载
            "server_still_running": still_running,
            "config_still_on_disk": self.config_path_of(&id).exists(),
            "hint": "已从你身上摘掉（下一轮生效）。server 还在跑、配置还在 —— \
                     想彻底删掉用 remove。"
        }))?)
    }

    // ─────────────── restart ───────────────

    /// 重启一个 server：**收尸 → 重连 → 验证握手**（#1005 方案 B）。
    ///
    /// # 为什么需要它
    ///
    /// 僵死的 server（进程活着、stdin 收得下、**就是不应答**）走的是
    /// [`decide_after_failure`] 的「进程还活着 ⇒ 如实上报，不重启」那一行 ——
    /// 那是**对的**：有状态的 server 重启 = 清库，不能自动做（#1005 方案 C 明确不做）。
    ///
    /// 但在它之前，agent **没有任何手段**：只能 `detach` + `attach`（那两个的语义
    /// 都不是「重启」，撞上去全靠运气），或者去改配置等人重启整个应用。
    /// 「决定权交出去」得先有个东西能交。
    ///
    /// # 三条边界
    ///
    /// | # | 边界 | 为什么 |
    /// |---|---|---|
    /// | 1 | **握手在锁外** | 走 [`legion_core::mcp::manager::restart_dead_shared`]。不能走 `McpManager::restart_dead`：它要 `&mut self` ⇒ 调用方握着整把 manager 锁 ⇒ 最长 30 秒，而触发它的正是「已经有 server 不吭声了」—— **最不该把平台搭进去的时刻** |
    /// | 2 | 别人的私有 / 人关掉的不能重启 | 跟 `attach` 共用 [`Self::ensure_usable`]，不写第二份 |
    /// | 3 | **总是重连**，不做幂等短路 | 一个还写着 `Ready` 但已经僵死的 server，`start_one_shared` 那种幂等短路会让它「重启成功」却什么都没做（假成功） |
    fn action_restart(&self, args: &serde_json::Value) -> anyhow::Result<String> {
        let id = self.require_id(args)?;
        let agent = self.require_agent()?.to_string();

        // 跟 attach 一致：先对账。不对账的话 `owner_of` 读的是**内存**里那份，
        // 用户刚在盘上改了 `owner` 会得到旧答案（#524 判据 A2）。
        self.sync_with_disk()?;

        // ── 短锁：三道闸 + 记下重启**前**的事实 ──
        //
        // ⚠️ 为什么要记「前」：agent 之所以调 restart，是因为它看到了某个信号
        //    （错误里那句话 / `list` 里的 `consecutive_timeouts`）。返回里给回
        //    「重启前是什么样」，它才能确认「我救的是我以为的那个」。
        let (was_ready, was_tool_count, before) = {
            let mgr = self
                .manager
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;
            self.ensure_usable(&mgr, &id, &agent, "重启")?;
            let was_ready = matches!(mgr.status(&id), Some(McpServerStatus::Ready(_)));
            let was_tool_count = mgr.capability(&id).map(|c| c.tools.len()).unwrap_or(0);
            let before = mgr.timeouts_of(&id);
            (was_ready, was_tool_count, before)
        }; // ← 锁必须在这里放掉，下面 `restart_dead_shared` 内部要再锁

        // ── 锁外：收尸 + 重连 + 握手（这一步慢，最长 30 秒）──
        legion_core::mcp::manager::restart_dead_shared(&self.manager, &id)
            .map_err(|e| anyhow::anyhow!("重启 {id:?} 失败：{e}"))?;

        // ── 短锁：读回来 ──
        let (now_ready, tool_count, after) = {
            let mgr = self
                .manager
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;
            let now_ready = matches!(mgr.status(&id), Some(McpServerStatus::Ready(_)));
            let tool_count = mgr.capability(&id).map(|c| c.tools.len()).unwrap_or(0);
            (now_ready, tool_count, mgr.timeouts_of(&id))
        };

        // ⚠️ hint 必须**如实说代价**：重启不是「无损修复」。
        //
        // 有状态 server（内存会话 / 索引 / 浏览器 profile）重启 = 清空。
        // 不说的话，agent 会把 restart 当成「随时可以用的万能按钮」，
        // 在一个正在跑长任务的 server 上按下去 —— 那才是真正的破坏。
        let hint = if was_ready {
            format!(
                "已重启：收尸 → 重连 → 握手完成。⚠️ **它内存里的状态（会话 / 索引 / 浏览器）\
                 跟着上一个进程走了** —— 有状态的 server 重启等于清空。\
                 工具面如果有变（{} → {} 个），**下一个 turn** 才会进你的 schema。",
                was_tool_count, tool_count
            )
        } else {
            format!(
                "已重新拉起（之前不在 Ready：进程没起 / 起不来）。现在 {} 个工具。",
                tool_count
            )
        };

        Ok(serde_json::to_string_pretty(&serde_json::json!({
            "restarted": id,
            "agent": agent,
            // ⭐ 判据：这三个字段让调用方确认「我救的是我以为的那个」
            "was_ready": was_ready,
            "was_tool_count": was_tool_count,
            "consecutive_timeouts_before": before.map(|t| serde_json::json!({
                "count": t.count,
                "since_last_ms": t.since_last.as_millis() as u64,
            })),
            "now_ready": now_ready,
            "tool_count": tool_count,
            // ⭐ 重启后必须归零 —— 归不了零说明 `adopt` 那条路漏了
            "consecutive_timeouts_after": after.map(|t| serde_json::json!({
                "count": t.count,
                "since_last_ms": t.since_last.as_millis() as u64,
            })),
            "hint": hint
        }))?)
    }

    // ─────────────── auth（#1615）───────────────

    /// **发起一次 OAuth 授权** —— agent 只能把人带到授权页，「同意」永远在浏览器里由人点。
    ///
    /// # 每一步都在守一条判据
    ///
    /// | 步 | 判据 |
    /// |---|---|
    /// | ① 没接 coordinator / opener | **如实说这个环境不支持 auth** —— 不静默成功 |
    /// | ② `ensure_usable` | 存在 / 没被人停用 / 不是别人的私有 —— 跟 attach、restart 同一份 |
    /// | ③ `login_entry_of` | 没登录入口就**报错** —— 不拿 `mcp.url` / origin 拼 |
    /// | ④ `begin(roots, scope, id, prm)` | `scope` 跟 **server 配置的 owner** 走（与壳里 `scope_of` 同源）|
    /// | ⑤ 等 `Pending` | 发现链是网络活（秒级）；超时如实返 `Starting` + 「稍后再调」|
    /// | ⑥ `Pending` ⇒ opener 开浏览器 | 失败**不算**授权失败 —— `authUrl` 原样进返回值 |
    ///
    /// # 幂等
    ///
    /// `Starting` / `Pending` 期间再调 ⇒ `begin` 返回同一个地址、不重新注册（`AuthCoordinator` 自带）。
    /// 浏览器会再开一次 —— 再要一次地址，通常就是那一页已经关了。
    ///
    /// # 返回值
    ///
    /// `auth` 字段是 `AuthState` 序列化**原样**（`state` 标签直接透传，工具层不另起形状）。
    async fn action_auth(&self, args: &serde_json::Value) -> anyhow::Result<String> {
        let id = self.require_id(args)?;
        let Some(deps) = self.auth.as_ref() else {
            return Err(anyhow::anyhow!(
                "这个环境不支持 auth —— 没接 AuthCoordinator / 打开浏览器的能力\n\
                 （测试、探针、`scope.mcp()` 那条装配路径就是这样）。\n\
                 生产路径要 `IdesAgentHost::with_mcp_auth(...)` 接上；没接上时，\
                 授权只能请用户去 MCP 面板里点「连接」。"
            ));
        };
        let agent = self.require_agent()?.to_string();

        self.sync_with_disk()?;

        // ── 短锁：三道闸 + 登录入口 + 票该落在谁的域 ──
        //
        // ⚠️ 锁必须在这段结束时放掉 —— `begin` 会起后台线程、等状态还会再读盘。
        let (scope, prm) = {
            let mgr = self
                .manager
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;
            self.ensure_usable(&mgr, &id, &agent, "授权")?;
            let (_, cfg, st) = mgr
                .list()
                .into_iter()
                .find(|(sid, _, _)| *sid == id)
                .ok_or_else(|| self.not_found(&id, &mgr))?;
            let prm = legion_core::mcp::install::login_entry_of(st).ok_or_else(|| {
                anyhow::anyhow!(
                    "{id} 现在没有登录入口 —— 「要登录」是 server 回 401 时探测到的\
                     （tools/list 或 initialize 的挑战头）。\n\
                     先让它撞一次 401（start / 重启），再看 list 里的 needsAuth / loginEntry。\n\
                     ⚠️ 不拿 mcp.url / origin 拼地址 —— 拼出来的会被对方的 audience 限制拒。"
                )
            })?;
            (Scope::from_agent(cfg.owner.clone()), prm)
        }; // ← 锁在这里放掉

        // ── 锁外：发起（幂等）+ 等发现链把地址算出来 ──
        let roots = self.roots();
        let mut state = deps.coordinator.begin(&roots, &scope, &id, &prm);
        if matches!(state, AuthState::Starting) {
            let deadline = std::time::Instant::now() + self.auth_wait;
            while std::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(150)).await;
                state = deps.coordinator.status(&roots, &scope, &id);
                if !matches!(state, AuthState::Starting) {
                    break;
                }
            }
        }

        // ── Pending ⇒ 打开系统默认浏览器（失败只记一笔，不算授权失败）──
        let (opened, opened_error) = match &state {
            AuthState::Pending { auth_url, .. } => match deps.opener.open_url(auth_url) {
                Ok(()) => (true, None),
                Err(e) => (false, Some(e)),
            },
            _ => (false, None),
        };

        let hint = match &state {
            AuthState::Pending { .. } if opened => format!(
                "已把授权页交给系统默认浏览器 —— 请**在浏览器里点「同意」**（同意只能由人点，agent 代不了）。\n\
                 同意后会自动落票；然后 action=restart id={id} 重连，再看 list 里能不能拿到工具面。\n\
                 浏览器没弹出来：把 authUrl 原样给用户，让他自己贴到浏览器里打开。"
            ),
            AuthState::Pending { .. } => format!(
                "授权地址拿到了，但**系统浏览器没打开**（{}）—— 把 authUrl 原样给用户，\
                 让他自己打开并在页面上点「同意」。",
                opened_error.as_deref().unwrap_or("没给原因")
            ),
            AuthState::Starting => format!(
                "已经开始授权，但 {} 秒内还没拿到授权地址（发现链还在跑）。\n\
                 稍后再调一次 action=auth id={id} —— 幂等：同一个地址、不重新注册。",
                self.auth_wait.as_secs()
            ),
            AuthState::Failed { retryable, .. } => {
                if *retryable {
                    "这次授权没走到头（看 auth.stage / auth.message）。可以再调一次 action=auth 重试。"
                        .to_string()
                } else {
                    "这次授权断在这一步，重试没有意义（auth.retryable = false，看 auth.stage / auth.message）—— \
                     别反复调，先看对方文档或本机网络。"
                        .to_string()
                }
            }
            AuthState::Connected { .. } => {
                "这个 server 的票已经在盘上了（Connected）—— 不用再发起授权。".to_string()
            }
            AuthState::Idle => format!(
                "现在没有在飞的授权，盘上也没有票（Idle）—— 再调一次 action=auth id={id} 重新发起。"
            ),
        };

        Ok(serde_json::to_string_pretty(&serde_json::json!({
            "id": id,
            "agent": agent,
            // ⭐ AuthState 原样（state 标签透传）—— 工具层不另起形状
            "auth": serde_json::to_value(&state)?,
            "opened": opened,
            "opened_error": opened_error,
            "hint": hint
        }))?)
    }

    // ─────────────── 小工具 ───────────────

    fn require_agent(&self) -> anyhow::Result<&str> {
        self.agent_id.as_deref().ok_or_else(|| {
            // ⚠️ 如实说「不知道我是谁」，不能说成「你没有 MCP」
            anyhow::anyhow!(
                "这个环境没有 agent 身份（LegionScope::agent_id = None）—— \
                 不知道该挂给谁。生产路径应该用 LegionScope::with_agent(...)。"
            )
        })
    }

    fn require_id(&self, args: &serde_json::Value) -> anyhow::Result<String> {
        let id = args
            .get("id")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("这个 action 需要 id 参数"))?
            .trim()
            .to_string();
        if id.is_empty() {
            return Err(anyhow::anyhow!("id 不能为空"));
        }
        // ⚠️ id 会变成文件名 ⇒ 校验跟 loader 同一套规则
        let ok = id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        if !ok || id.starts_with('.') {
            return Err(anyhow::anyhow!(
                "id {id:?} 只能是字母数字 `-` `_` `.`，且不能以 `.` 开头\
                 （它同时是配置文件名）"
            ));
        }
        Ok(id)
    }
}

// ═══════════ 纯函数（好单测）═══════════

/// 「被人停用」怎么跟 agent 说 —— **全仓只有这一份**（#837）。
///
/// # ⚠️ 为什么抽出来
///
/// 「这个 server 被人关掉了」有**两个出口**：`list`（提前告知）和 `attach`（当场拒绝）。
/// 两个出口各写一句文案，或迟或早会写成两个说法 —— 于是 agent 会把它们当成两件事
/// （一个叫「停用」、一个叫「起不来」），然后去猜。
///
/// ⇒ 同一事实一个出口：**文案在这里，两边都调它**。
///
/// # ⚠️ 为什么必须说「是人的开关」
///
/// 不说的话 agent 的第一反应是换个姿势再试（改名？换 id？传参？），
/// 而这是**设计上就绕不过去**的（见 `attach` 里的校验）。说清了它才会去问人。
fn disabled_reason(id: &str) -> String {
    format!(
        "server {id:?} 已被停用（enabled = false）—— \
         这是**人的**开关，agent 改不了；要用来得让用户先启用它"
    )
}

/// install 的**第一句** —— 按能力面四态分流（#1058 阶段 0.5）。
///
/// # 它替代的那句话
///
/// 原来是写死的 `装好并握手成功（{N} 个工具）`。2026-11-28 实测，一个
/// `initialize` 通、`tools/list` 回 401 + 登录挑战头的 server，全程报的就是
/// 这句 + `tool_count: 0` + 注册表绿点 —— **整条链上没有一处提到登录**。
///
/// # 五态
///
/// | `capability` | 说什么 |
/// |---|---|
/// | `None`（没尝试连） | 「没连，工具面未知」—— 不是 0 个 |
/// | `needs_auth` | 「取不到工具面：要你先登录」+ 入口 + 现在只能怎么办 |
/// | 没取到、非登录 | 「取不到工具面（不是登录问题）」+ 原原因 |
/// | 取到了但 0 个、且它自报有 tools | 「它说它有工具，却一个都没给」—— **可疑** |
/// | 取到了、0 个、没自报 tools | 「它本来就没有工具」—— 正常 |
///
/// ⚠️ 判的是 `capability` 这个**结构**，不是文案匹配 —— 所以「要登录」这条
///    在类型层就跑不掉（[`legion_core::McpError::NeedsAuth`]）。
fn install_status_line(out: &legion_core::mcp::install::Installed) -> String {
    let Some(cap) = out.capability.as_ref() else {
        return "装上了配置，但**没有连接**（这个 server 现在 `enabled = false`）\
                —— 所以还不知道它有几个工具。"
            .to_string();
    };
    if cap.needs_auth {
        let mut s =
            String::from("装上了配置，握手也通了，但**取不到工具面：这个 server 要你先登录**。");
        if let Some(entry) = cap.login_entry.as_ref() {
            s.push_str(&format!("\n登录入口（RFC 9728 受保护资源元数据）：{entry}"));
        } else {
            // ⚠️ 不该发生（NeedsAuth 一定带着入口），但**不许静默**：
            //    真要出现，说明类型层被改坏了，得看得见。
            s.push_str(
                "\n⚠️ 但没拿到登录入口地址 —— 这是个 bug（NeedsAuth 必带 resource_metadata）。",
            );
        }
        s.push_str(
            "\n→ 在 legion 的 MCP 面板里点「连接」走 OAuth。\
             \n  **别手拼 token 塞进 headers** —— 会过期，而且我们没办法帮你刷新。",
        );
        return s;
    }
    if !cap.fetched {
        return format!(
            "装上了配置，握手也通了，但**取不到工具面**（不是登录问题）：{}",
            cap.error.as_deref().unwrap_or("(它没给原因)")
        );
    }
    if out.tool_count == 0 && cap.declares_tools {
        return "装好并握手成功，但它**自己声明了有工具能力，却一个工具都没给** \
                —— 这通常意味着授权不完整或 server 有 bug，不是「它本来就没工具」。"
            .to_string();
    }
    if out.tool_count == 0 {
        return "装好并握手成功 —— 它**本来就没有工具**（server 没声明 `tools` 能力）。"
            .to_string();
    }
    format!("装好并握手成功（{} 个工具）。", out.tool_count)
}

fn read_str_map(args: &serde_json::Value, key: &str) -> anyhow::Result<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    if let Some(obj) = args.get(key).and_then(|v| v.as_object()) {
        for (k, v) in obj {
            let Some(s) = v.as_str() else {
                return Err(anyhow::anyhow!("{key}.{k} 必须是字符串"));
            };
            out.insert(k.clone(), s.to_string());
        }
    }
    Ok(out)
}

/// 读一个布尔参数（`shared` 用）。
///
/// ## ⚠️ 类型不对**必须报错**，不能 `unwrap_or(false)`
///
/// 模型写 `"shared": "true"`（字符串）很常见。静默当 `false` 的话：
/// 它以为装到公共了，实际装成了自己那份 —— **没有任何迹象**，
/// 下一个人（或它的下一个 turn）只会看到「公共里没有它」。
/// 这正是 `include`（#471）那条同一个形状：要求一个归属/筛选意图，静默忽略比报错危险。
///
/// ⚠️ `null` 当「没传」（缺省 = 私有）：模型把可选参数显式写成 null 是常见行为，
///    那不是「给了非法值」，是「没给」。
fn read_bool(args: &serde_json::Value, key: &str) -> anyhow::Result<bool> {
    match args.get(key) {
        None | Some(serde_json::Value::Null) => Ok(false),
        Some(serde_json::Value::Bool(b)) => Ok(*b),
        Some(other) => Err(anyhow::anyhow!(
            "{key} 只能是 true / false（不传 = 私有），收到的是：{other}"
        )),
    }
}

/// [`McpServerConfig`] → 磁盘上的扁平 toml 形状。
///
/// ⚠️ **实现在 `legion-core::mcp::loader::to_toml`**（2026-11-14 搬过去的）——
/// 因为**两个调用方**要写配置：这里的 `install`，和界面的 enable/disable。
/// 留两份迟早写出不同形状，而症状是「写进去的读不回来」，只有重启才发现。
///
/// 这个 `use` 是**故意的**：让本文件里的 `to_toml(...)` 调用点一个字都不用改，
/// 同时结构上保证只有一份实现。
/// ⚠️ 只剩**测试**在用（`to_toml_写owner` / `to_toml_公共时不写owner`）——
/// 生产路径已经改调 `legion_core::mcp::install`，它内部自己写盘（#798）。
#[cfg(test)]
use legion_core::mcp::loader::to_toml;

/// 从 tool 参数里读一个**字符串数组**（`include` 用）。
///
/// ## 允许三种形状
///
/// ```text
/// "include": "issue_*"              ← 单个字符串（最常见，别逼人写数组）
/// "include": ["issue_*", "get_*"]   ← 数组
/// 不传 / null                         ← 空 = 不过滤（全量）
/// ```
///
/// ## ⚠️ 类型不对**必须报错**，不能静默当空
///
/// 静默当空 = 全量暴露，而写的人以为自己限制了范围 ——
/// 那是**假绿灯**，比报错危险得多（同一个判据见 #314 §11.5 的 `Failed` 处理）。
/// ⭐ **`include` 里的每一个 pattern 都必须至少命中一个工具**（issue #471 / #1139）。
///
/// ## 为什么「任意命中」不够（#1139）
///
/// 第一版判的是「这堆 pattern 里有没有**任意一个**命中」。于是：
///
/// | 写法 | 结果 | 反馈 |
/// |---|---|---|
/// | 全错（`nope_xyz`） | 挂 0 个 | ✅ 报错 |
/// | 全对 | 挂 N 个 | ✅ 正常 |
/// | **对 19 个 + 错 1 个** | **挂 19 个** | ❌ **全绿，零提示** |
///
/// 第三行才是日常 —— 人是一次列一串的，列得越长越容易错一个，而错一个的表现是
/// 「少一个工具」不是「报错」。agent 下一轮调它看到「未知工具」，那读起来像
/// 「这个能力本来就不存在」，实际是「你上一步拼错了」。
///
/// ⇒ 现在**逐 pattern** 判定，并且**点名是哪几个**没匹配上。只报「有 2 个没匹配」
/// 等于把「改一个字」变成「二分查找」。
///
/// ## 为什么要分两种「空」
///
/// | 成因 | agent 该做什么 |
/// |---|---|
/// | include 在**全量工具面**里就没沾边 | 改名字（它能自己解决）|
/// | 沾边了，但被**平台域 exclude** 挡掉 | 找用户（它写什么都拿不回来）|
///
/// 混成一句「没匹配上」会让 agent 在第二种上白折腾 —— 那是硬边界。
/// 两层各判一遍、各点各的名（`#1139`），因为它们要 agent 做的事完全不同。
///
/// ## ⚠️ 拿不到工具面时**不拦**
///
/// `all` 为空 = 还没握手完 / 没有 capability。这时候拦会把
/// 「暂时查不到」变成「永远挂不上」，比静默更糟。
fn ensure_include_matches(
    include: &[String],
    all: &[String],
    platform_kept: Option<&[String]>,
) -> anyhow::Result<()> {
    use legion_core::domain::mcp::glob_match;

    if include.is_empty() || all.is_empty() {
        return Ok(());
    }

    // ⭐ 逐 pattern 判定（#1139）—— 见函数文档「为什么任意命中不够」。
    //
    // 一个 pattern 的命中有三种落点，两种是「意图没被满足」：
    //   ① 全量工具面里就没沾边          ⇒ 名字/scope 写错了，agent 能自己改
    //   ② 沾边了但平台域一条都没放行    ⇒ 人的开关，agent 改什么都没用
    //   ③ 平台域放行了至少一条          ⇒ 满足
    let hits_in = |names: &[String]| -> Vec<String> {
        include
            .iter()
            .filter(|p| names.iter().any(|t| glob_match(p, t)))
            .cloned()
            .collect()
    };

    // ① 全量工具面里没沾边的
    let matched_in_all = hits_in(all);
    let unmatched: Vec<String> = include
        .iter()
        .filter(|p| !matched_in_all.iter().any(|h| h == *p))
        .cloned()
        .collect();

    if unmatched.len() == include.len() {
        // 全都没沾边 —— 保持 #471 那条文案（已在真机上被读过，别改坏）
        return Err(anyhow::anyhow!(
            "include {:?} 一个工具都没匹配上 —— 什么都没挂上。\n\n\
             它现在有这 {} 个工具：\n  {}\n\n\
             （glob 只支持 `*` 和 `?`；多个模式用逗号分隔）",
            include,
            all.len(),
            preview_tool_names(all),
        ));
    }

    if !unmatched.is_empty() {
        return Err(anyhow::anyhow!(
            "include 里有 {} 个 pattern 一个工具都没匹配上：{:?}\n\n\
             整次 attach 失败 —— 这次**没有改动任何东西**\n\
             （错的那个名字代表一个没被满足的意图；挂上一半会让你以为要的都在）。\n\
             如果你之前挂过这个 server，**旧清单仍然生效**；没挂过就一个都没有。\n\
             其余 {} 个 pattern 是对的，改完重试就行。\n\n\
             它现在有这 {} 个工具：\n  {}\n\n\
             （glob 只支持 `*` 和 `?`；多个模式用逗号分隔）",
            unmatched.len(),
            unmatched,
            include.len() - unmatched.len(),
            all.len(),
            preview_tool_names(all),
        ));
    }

    if let Some(kept) = platform_kept {
        let kept_hits = hits_in(kept);
        // ② 全量面里沾边，但平台域一条都没放行
        let blocked: Vec<String> = include
            .iter()
            .filter(|p| !kept_hits.iter().any(|h| h == *p))
            .cloned()
            .collect();
        if blocked.len() == include.len() {
            let matched: Vec<String> = all
                .iter()
                .filter(|t| include.iter().any(|p| glob_match(p, t)))
                .cloned()
                .collect();
            return Err(anyhow::anyhow!(
                "include {:?} 匹配到了 {}，但它们**全被平台域 exclude 挡掉了**。\n\n\
                 那是**人的开关**（server 配置里的 `exclude`），agent 写什么都拿不回来 ——\n\
                 想用的话得让用户改那个 server 的平台配置。",
                include,
                preview_tool_names(&matched),
            ));
        }
        if !blocked.is_empty() {
            return Err(anyhow::anyhow!(
                "include 里有 {} 个 pattern 命中了、但**全被平台域 exclude 挡掉**：{:?}\n\n\
                 整次 attach 失败 —— 这次**没有改动任何东西**\n\
                 （之前挂过的旧清单仍然生效）。\n\
                 那是**人的开关**（server 配置里的 `exclude`），agent 写什么都拿不回来 ——\n\
                 想用的话得让用户改那个 server 的平台配置。",
                blocked.len(),
                blocked,
            ));
        }
    }
    Ok(())
}

/// 列出工具名，太长就截断 —— 报错文案本身也在付 token。
fn preview_tool_names(names: &[String]) -> String {
    const MAX: usize = 40;
    if names.len() <= MAX {
        names.join(", ")
    } else {
        format!("{} …（共 {} 个）", names[..MAX].join(", "), names.len())
    }
}

pub(crate) fn read_glob_list(args: &serde_json::Value, key: &str) -> anyhow::Result<Vec<String>> {
    // ⚠️ **字符串按逗号拆**（issue #471）
    //
    // 工具声明里 `include` 是 `string`（不是 array，因为让模型写数组容易写错括号）。
    // 但**只把整串当一个 pattern** 的话，`"issue_*,get_me"` 会被当成
    // 一个包含字面逗号的 glob —— 一个工具都匹配不上，而且**悄无声息**。
    //
    // MCP 工具名是 `^[a-zA-Z0-9_-]+$`（不含逗号），所以拿逗号当分隔符没有歧义。
    let raw: Vec<String> = match args.get(key) {
        // 完全没给 —— 「不限制」，这是合法且最常见的形态
        None | Some(serde_json::Value::Null) => return Ok(Vec::new()),
        Some(serde_json::Value::String(s)) => s.split(',').map(|x| x.trim().to_string()).collect(),
        Some(serde_json::Value::Array(a)) => a
            .iter()
            .map(|v| {
                v.as_str()
                    .map(|s| s.trim().to_string())
                    .ok_or_else(|| anyhow::anyhow!("{key} 里有一项不是字符串：{v}"))
            })
            .collect::<anyhow::Result<Vec<_>>>()?,
        Some(other) => {
            return Err(anyhow::anyhow!(
                "{key} 只能是字符串或字符串数组，收到的是：{other}"
            ))
        }
    };

    let items: Vec<String> = raw.into_iter().filter(|s| !s.is_empty()).collect();

    // ⚠️ **给了但空的 ⇒ 报错**，不能静默当成「全量」
    //
    // `"include": ""` 看起来像「什么都没限制」，但它写的是一个**筛选意图**。
    // 当成全量就是：以为限制了实际没限制（最贵的那种失效）——
    // agent 以为自己只挂了 2 个工具，实际挂了 13 个，每轮都在付钱。
    if items.is_empty() {
        return Err(anyhow::anyhow!(
            "{key} 给了但是空的。要「不限制」就**别传这个参数**；要筛就写工具名\
             （glob，多个用逗号分隔，如 `issue_*,get_me`）"
        ));
    }
    Ok(items)
}

/// 把 `instructions` 压到**一次工具返回扛得住的长度**。
///
/// ## ⚠️ 为什么不直接给原文
///
/// 协议对 `instructions` **没有大小上限** —— 一个失控的 server 给 5 万字符，
/// 一次 `list` 就能把 context 冲掉，而 agent 本来只是想看一眼「这 server 是干嘛的」。
///
/// magpie 实测 **656 字符**是正常量级，我们要防的是那个不正常的。
///
/// ## ⚠️ 为什么不像 HUD 那样压成一行
///
/// HUD **必须**一行（行结构 = prompt cache 的前提，见 `sensing::sanitize_for_hud`）。
/// `list` 是 JSON 返回，多行本来就正常 —— 而 instructions 的原文就是一份
/// 分了段、带列表的说明，压成一行等于把它变得难读。
///
/// ⚠️ 截断时**明说原文总长**，不悄悄砍 —— 跟 `sanitize_for_hud` 的 `…`
/// 同一个道理：让人知道「你看到的不是全部」，而不是以为原文就那样。
fn clip_instructions(raw: &str) -> String {
    const MAX: usize = 2000;
    let total = raw.chars().count();
    if total <= MAX {
        return raw.to_string();
    }
    let head: String = raw.chars().take(MAX).collect();
    format!("{head}…（已截断：原文共 {total} 字符）")
}

#[cfg(test)]
mod tests {
    use super::clip_instructions;
    use legion_core::domain::mcp::{McpServerConfig, McpTransport};
    // ── ⭐⭐ 归属层 `owner`（#444 阶段 1）──

    /// `to_toml` 必须把 owner 写进磁盘 —— 否则重启后归属静默消失。
    #[test]
    fn to_toml_写owner() {
        let cfg = McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: Some("t1".to_string()),
            enabled: true,
            id: "x".to_string(),
            name: "X".to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "/bin/true".to_string(),
                args: vec![],
                env: vec![],
            },
        };
        let body = super::to_toml(&cfg);
        assert!(
            body.contains("owner = \"t1\""),
            "磁盘上必须有 owner，否则重启就丢：{body}"
        );
    }

    /// ⭐ 公共（`None`）**不写**这个字段 —— 省略就是公共，别写 `owner = ""`。
    #[test]
    fn to_toml_公共时不写owner() {
        let cfg = McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: "x".to_string(),
            name: "X".to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "/bin/true".to_string(),
                args: vec![],
                env: vec![],
            },
        };
        let body = super::to_toml(&cfg);
        assert!(
            !body.contains("owner"),
            "公共的不该落 owner 字段（省略即公共）：{body}"
        );
    }

    /// ⭐⭐ **`install` 的 owner 来自 scope，且不认 `to` 参数**。
    ///
    /// 这是整条 #444 最重要的设计约束：
    /// **带 `to=` 的原语是假原语** —— t1 写 `to=t2` 就当场失效，
    /// 而且比没有更糟（多一层假安全）。
    ///
    /// 所以这条测试故意传 `to = "t2"`，断言 owner 仍是 `t1`。
    #[test]
    fn install_的owner来自scope且不认to参数() {
        use std::sync::{Arc, Mutex};

        use legion_core::McpManager;

        // ⭐ #465 之后私有配置落到 `profiles/<agent>/mcp/` ——
        //    所以要用**假的 Roots**（不要写到共享的 /tmp，也别碰真实 ~/.legion）
        let home =
            std::env::temp_dir().join(format!("legion-install-owner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let roots = legion_core::Roots::from_home(&home);
        let dir = roots.mcp();

        let tool = super::LegionMcpTool::new(
            Some("t1"),
            Arc::new(Mutex::new(super::McpRegistry::new())),
            Arc::new(Mutex::new(McpManager::new())),
            &dir,
        )
        .with_roots(roots.clone());

        let args = serde_json::json!({
            "id": "probe-owner",
            "transport": "stdio",
            "command": "/bin/true",
            // ⚠️ 这个参数**不该存在**。传了也必须无效。
            "to": "t2",
        });

        // start 会失败（/bin/true 不会说 MCP 协议），但配置已经写盘 —— 这正是我们要看的
        let out = tool.action_install(&args);
        // ⭐ #465：**回显**。agent 传的是短名 `probe-owner`，注册名却是 `t1.probe-owner`。
        //    不回显的话它下一步 attach 短名会失败，而不知道为什么。
        // ⚠️ 不能只看返回的 json：`/bin/true` 握手必失败，成功分支根本不执行
        //    ⇒ 那会是一条**假绿**（断言写在一个进不去的 if 里）。
        //    直接查注册表 —— register 发生在 start 之前，所以它一定已经在了。
        let _ = out;
        {
            let mgr = tool.manager.lock().unwrap();
            let ids: Vec<String> = mgr.list().iter().map(|(i, _, _)| i.to_string()).collect();
            assert!(
                ids.contains(&"t1.probe-owner".to_string()),
                "注册名必须是带前缀的完整 id（#465），实际：{ids:?}"
            );
            assert!(
                !ids.contains(&"probe-owner".to_string()),
                "不能注册成无前缀的短名，否则会和别人的撞车：{ids:?}"
            );
        }

        // ⭐ #465：私有配置必须落在 `profiles/t1/mcp/`，不是公共目录
        let private_path = roots.profile_mcp("t1").join("probe-owner.toml");
        let written = std::fs::read_to_string(&private_path).unwrap_or_else(|e| {
            panic!(
                "私有配置该落在 {}（#465），实际读不到：{e}\n\
                 公共目录里有没有？{}",
                private_path.display(),
                roots.mcp().join("probe-owner.toml").exists()
            )
        });
        assert!(
            written.contains("owner = \"t1\""),
            "owner 必须来自 scope（t1）：{written}"
        );
        assert!(
            !written.contains("t2"),
            "`to` 参数绝不能生效，否则就是假原语：{written}"
        );

        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⚠️ 没有 scope（人 / 测试 / 探针）⇒ 装出来的就是**公共**的。
    ///
    /// ⭐⭐ **必须注入 `with_roots`**（#798 改了，原来不注入也能过）。
    ///
    /// 改之前 install 用 `self.mcp_dir` 算路径，而测试传的就是临时目录；
    /// 现在路径由 `legion_core::mcp::install` 从 `Roots` 算（那是 `config_path`
    /// 的唯一出口）。**不注入就会走 `Roots::detect()` ⇒ 写进用户真实的 `~/.legion`** ——
    /// 那是“测试依赖用户环境”的经典坑，而且这次是**写**，比读更糟。
    #[test]
    fn install_没有scope时装成公共() {
        use std::sync::{Arc, Mutex};

        use legion_core::McpManager;

        let home = std::env::temp_dir().join(format!(
            "legion-install-noscope-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let roots = legion_core::Roots::from_home(&home);

        let tool = super::LegionMcpTool::new(
            None,
            Arc::new(Mutex::new(super::McpRegistry::new())),
            Arc::new(Mutex::new(McpManager::new())),
            roots.mcp(),
        )
        .with_roots(roots.clone());

        let args = serde_json::json!({
            "id": "probe-public",
            "transport": "stdio",
            "command": "/bin/true",
        });
        let _ = tool.action_install(&args);

        let written = std::fs::read_to_string(roots.mcp().join("probe-public.toml"))
            .expect("配置应该已经写盘（在注入的 roots 下，不是用户的 ~/.legion）");
        assert!(
            !written.contains("owner"),
            "没 scope 就不该有归属（省略=公共）：{written}"
        );

        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⭐ **install 落盘与注册是两份 config**（2026-11-13 的真事故）。
    ///
    /// 这里锁的是**失败路径**：`${secret:}` 展开不了时（名字不存在）
    /// 必须**一个字节都不写盘**，并在错误里说清是哪个 key。
    ///
    /// ⚠️ 为什么这条比「成功路径」更重要：
    /// 失败时如果已经把 toml 写下去了，磁盘上就留一份**永远起不来的配置**，
    /// 而 agent 只看到「注册失败」，不知道该去修哪里 —— 下次启动还会再加载它。
    #[test]
    fn install_展开失败时一个字节都不写盘() {
        use std::sync::{Arc, Mutex};

        use legion_core::McpManager;

        let dir =
            std::env::temp_dir().join(format!("legion-install-no-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let tool = super::LegionMcpTool::new(
            Some("t1"),
            Arc::new(Mutex::new(super::McpRegistry::new())),
            Arc::new(Mutex::new(McpManager::new())),
            &dir,
        );

        // 名字保证不存在：`~/.legion/secrets/` 里不可能有这个名字
        let args = serde_json::json!({
            "id": "probe-no-write",
            "transport": "stdio",
            "command": "/bin/true",
            "env": { "TOKEN": "${secret:legion-test-definitely-not-a-real-secret}" }
        });

        let err = tool.action_install(&args).unwrap_err().to_string();
        assert!(err.contains("TOKEN"), "要说清是哪个 key 展开失败：{err}");
        assert!(
            err.contains("没有写盘"),
            "要明确告诉调用方磁盘上没留东西：{err}"
        );
        assert!(
            !dir.join("probe-no-write.toml").exists(),
            "展开失败时磁盘上不能有配置文件，实际目录：{:?}",
            std::fs::read_dir(&dir).map(|d| d
                .filter_map(Result::ok)
                .map(|e| e.file_name())
                .collect::<Vec<_>>())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// ⚠️ `instructions` 超长必须**截断并明说原长** —— 不能悄悄砍。
    ///
    /// ## 为什么不直接给原文
    ///
    /// 协议对 `instructions` **没有大小上限**。magpie 实测 656 字符是正常量级，
    /// 但一个失控的 server 给 5 万字符，一次 `list` 就能把 context 冲掉 ——
    /// 而 agent 本来只是想看一眼「这 server 是干嘛的」。
    #[test]
    fn clip_instructions_超长时截断并标出原长() {
        // 短的原样返回（一个字都不动）
        let short = "用这个 server 之前先读 README";
        assert_eq!(clip_instructions(short), short);

        // 长的：截断 + 带原长
        let long = "啊".repeat(5000);
        let clipped = clip_instructions(&long);
        let head: String = clipped.chars().take(60).collect();
        assert!(clipped.contains('…'), "截断要明示（用 …）：{head}");
        assert!(
            clipped.contains("5000"),
            "要告诉人原文多长，否则会以为原文就这么短：{head}"
        );
        // 结果本身得是「一次返回扛得住」的量级
        assert!(
            clipped.chars().count() <= 2100,
            "截断后还是太长：{} 字符",
            clipped.chars().count()
        );
    }

    /// ⚠️ 边界：正好等于上限时**不该**被截（差一错误会在这里现形）。
    #[test]
    fn clip_instructions_正好等于上限不截断() {
        let exactly = "啊".repeat(2000);
        assert_eq!(
            clip_instructions(&exactly),
            exactly,
            "2000 字符正好在上限上"
        );

        let over = "啊".repeat(2001);
        assert!(clip_instructions(&over).contains('…'), "2001 就该截了");
    }

    // ─────────────── remove（#833）───────────────

    /// 造一个**隔离的** roots + tool。绝不碰真实 `~/.legion`。
    fn rm_fixture(
        tag: &str,
        agent: Option<&str>,
    ) -> (legion_core::Roots, super::LegionMcpTool, std::path::PathBuf) {
        use std::sync::{Arc, Mutex};

        use legion_core::McpManager;

        let home = std::env::temp_dir().join(format!("legion-rm833-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let roots = legion_core::Roots::from_home(&home);
        let dir = roots.mcp();
        std::fs::create_dir_all(&dir).unwrap();
        let tool = super::LegionMcpTool::new(
            agent,
            Arc::new(Mutex::new(super::McpRegistry::new())),
            Arc::new(Mutex::new(McpManager::new())),
            &dir,
        )
        .with_roots(roots.clone());
        (roots, tool, home)
    }

    /// 在盘上写一份配置（模拟「装过」）。
    fn rm_write_cfg(path: &std::path::Path, short: &str, owner: Option<&str>) {
        let cfg = McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: owner.map(String::from),
            enabled: true,
            id: short.to_string(),
            name: short.to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "/bin/true".to_string(),
                args: vec![],
                env: vec![],
            },
        };
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, super::to_toml(&cfg)).unwrap();
    }

    /// ⭐⭐ 回执的既有字段一个都不能少（2026-11-22 全量测试打回来的）。
    ///
    /// ## 起因
    ///
    /// 我把 `unregistered` 改名成 `was_registered`（想让回执跟 core 的 `Removed`
    /// 结构体一致），`cargo test --workspace` 立刻红了 ——
    /// `remove_之后_list_里真的没了` 断言的正是这个 key。
    ///
    /// ## 为什么这条要单独守着
    ///
    /// **回执是 agent 唯一能看到的东西**。改个名字，别人的断言、前端、文档会
    /// 静默失效，而 `action=remove` 本身照常返回 `"ok"` —— 没有任何视觉反馈。
    /// 同一份契约，改名和删除的后果一模一样，所以一起守。
    ///
    /// ⚠️ `toml_deleted` 是**故意去掉**的反例：那个名字说「删了」，实际是
    /// 「移进回收站可恢复」。agent 读到「删了」就不敢删、删了也不知道能捞回来。
    /// 名字撒谎比少一个字段更糟 —— 它的位置由 `trash`（删到哪了）接管。
    #[test]
    fn remove_回执的既有字段一个都不能少() {
        let (roots, tool, home) = rm_fixture("keys", Some("t1"));
        let path = roots.profile_mcp("t1").join("mine.toml");
        rm_write_cfg(&path, "mine", Some("t1"));

        let out = tool
            .action_remove(&serde_json::json!({"id": "t1.mine"}))
            .expect("删自己的应该成功");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();

        // 既有字段（改回执之前就在）：删的是谁 / 注册表摘了没 / 从哪些 agent 摘掉 / 给人看的一句话
        for key in ["removed", "unregistered", "detached_from_agents", "hint"] {
            assert!(
                v.get(key).is_some(),
                "回执少了既有字段 `{key}` —— 这是 agent 唯一能看到的契约，改名/删除都会静默破坏调用方：{out}"
            );
        }
        // 新增字段（#833）：删到哪了、开关记录清了没
        for key in ["trash", "cleared_state"] {
            assert!(v.get(key).is_some(), "回执少了新字段 `{key}`：{out}");
        }
        // `toml_deleted` 说「删了」而实际可恢复 —— 不该回来
        assert!(
            v.get("toml_deleted").is_none(),
            "`toml_deleted` 说「删了」，实际是移进回收站可恢复 —— 这个名字不该回来：{out}"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    /// ⭐⭐ 判据 1（#833）：删掉的文件要进回收站，不是直接没了。
    #[test]
    fn remove_把文件移进回收站而不是删掉() {
        let (roots, tool, home) = rm_fixture("trash", Some("t1"));
        let path = roots.profile_mcp("t1").join("mine.toml");
        rm_write_cfg(&path, "mine", Some("t1"));
        let before = std::fs::read(&path).unwrap();

        let out = tool
            .action_remove(&serde_json::json!({"id": "t1.mine"}))
            .expect("删自己的应该成功");

        assert!(!path.exists(), "原位置该没了");

        let trash = roots.trash().join("mcp");
        let mut names: Vec<String> = std::fs::read_dir(&trash)
            .expect("回收站目录该被建出来")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        assert_eq!(names.len(), 1, "回收站里该有 1 份：{names:?}");
        let after = std::fs::read(trash.join(&names[0])).unwrap();
        assert_eq!(before, after, "回收站那份要跟删前逐字节相同");

        // ⭐ 回执必须说「删到哪了」—— 否则 agent 没法告诉人能不能捞回来
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert!(v["trash"].is_string(), "回执该带 trash 落点，实际：{out}");

        std::fs::remove_dir_all(&home).ok();
    }

    /// ⭐⭐ 判据 2（#833）：开关记录要跟着清，否则重装同名会继承「关着」。
    #[test]
    fn remove_清掉开关记录() {
        let (roots, tool, home) = rm_fixture("state", Some("t1"));
        let path = roots.profile_mcp("t1").join("mine.toml");
        rm_write_cfg(&path, "mine", Some("t1"));

        // ⭐ 用**正规入口**造记录 —— 手写 JSON 验不到键格式（#833 实测踩过）
        let state_path = roots.mcp_state();
        let mut st = legion_core::mcp::McpState::load(&state_path).unwrap();
        assert!(st.set_enabled("t1.mine", false), "该真的写进去");
        st.save(&state_path).unwrap();
        assert!(
            !legion_core::mcp::McpState::load(&state_path)
                .unwrap()
                .is_enabled("t1.mine"),
            "前置条件：记录该是「关着」"
        );

        let out = tool
            .action_remove(&serde_json::json!({"id": "t1.mine"}))
            .unwrap();

        let after = legion_core::mcp::McpState::load(&state_path).unwrap();
        assert!(
            after.is_enabled("t1.mine"),
            "记录该被清掉（清掉之后 is_enabled 回 true）—— \
             否则重装同名会继承「关着」。state={:?}，out={out}",
            after.disabled
        );
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            v["cleared_state"],
            serde_json::json!(true),
            "回执要说清记录清掉了：{out}"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    /// ⭐⭐ 判据 3（#833）：**别人的私有 server 一个字节都不能动**。
    ///
    /// 这条是换成 `install::remove` 之后**必须补的**：它用 `loader::find_config`
    /// 找文件，而那个函数会扫所有 `profiles/*/mcp/`（它要跟 `scan_all` 同一批目录）。
    /// 老实现靠「路径只拼自己的」偶然挡住了 —— 换成 core 之后那层偶然保护就没了。
    #[test]
    fn remove_别人的私有被拒且文件不动() {
        let (roots, tool, home) = rm_fixture("other", Some("t1"));
        let theirs = roots.profile_mcp("t2").join("other.toml");
        rm_write_cfg(&theirs, "other", Some("t2"));
        let before = std::fs::read(&theirs).unwrap();

        let err = tool
            .action_remove(&serde_json::json!({"id": "t2.other"}))
            .expect_err("别人的私有该被拒");

        let msg = err.to_string();
        assert!(msg.contains("t2"), "报错要说清是谁的：{msg}");
        assert!(theirs.exists(), "别人的文件不能动");
        assert_eq!(std::fs::read(&theirs).unwrap(), before, "一个字节都不能变");

        let trash = roots.trash().join("mcp");
        assert!(
            !trash.exists() || std::fs::read_dir(&trash).unwrap().count() == 0,
            "不该往回收站里放别人的东西"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    /// ⭐⭐ 判据 4（#833）：**已经在注册表里的**别人的私有也不能删。
    ///
    /// 盘上那份靠 `find_config` 判，内存那份得靠 `owner_of` —— 两条都要。
    /// 老实现在这里更糟：它会先 `shutdown` + `unregister` 别人的 server，
    /// 然后因为路径拼错而报「没有叫 xxx 的 server」—— **做了一半坏事还说没做**。
    #[test]
    fn remove_已加载的别人的私有也被拒() {
        let (_roots, tool, home) = rm_fixture("other-loaded", Some("t1"));

        // 直接 register 进 manager（模拟「平台启动时把所有人的配置都加载了」）
        {
            let mut mgr = tool.manager.lock().unwrap();
            mgr.register(McpServerConfig {
                icon: None,
                dgc_credential: false,

                owner: Some("t2".to_string()),
                enabled: true,
                id: "t2.other".to_string(),
                name: "other".to_string(),
                tools_filter: Default::default(),
                transport: McpTransport::Stdio {
                    command: "/bin/true".to_string(),
                    args: vec![],
                    env: vec![],
                },
            })
            .expect("注册该成功");
        }
        assert!(
            tool.manager.lock().unwrap().owner_of("t2.other").is_some(),
            "前置条件：它该在注册表里"
        );

        let err = tool
            .action_remove(&serde_json::json!({"id": "t2.other"}))
            .expect_err("别人的私有该被拒");

        let msg = err.to_string();
        assert!(msg.contains("t2"), "报错要说清是谁的：{msg}");
        // ⭐ 关键：拒绝之后不能留下「停掉了 / 摘掉了」的副作用
        assert!(
            tool.manager.lock().unwrap().owner_of("t2.other").is_some(),
            "拒绝之后不能留下「停掉了 / 摘掉了」的副作用"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    /// 判据 5：删一个不存在的 id 要**报错**，不能静默成功。
    #[test]
    fn remove_不存在的_id_报错() {
        let (_roots, tool, home) = rm_fixture("missing", Some("t1"));
        let err = tool
            .action_remove(&serde_json::json!({"id": "t1.ghost"}))
            .expect_err("不存在该报错");
        assert!(err.to_string().contains("ghost"), "报错要带 id：{err}");
        std::fs::remove_dir_all(&home).ok();
    }

    /// 判据 6：**公共**（不带 `agent.` 前缀）的能删，同样进回收站。
    #[test]
    fn remove_公共的能删也进回收站() {
        let (roots, tool, home) = rm_fixture("public", Some("t1"));
        let path = roots.mcp().join("shared.toml");
        rm_write_cfg(&path, "shared", None);

        tool.action_remove(&serde_json::json!({"id": "shared"}))
            .expect("公共的该能删");

        assert!(!path.exists(), "原位置该没了");
        let n = std::fs::read_dir(roots.trash().join("mcp"))
            .expect("回收站该有东西")
            .count();
        assert_eq!(n, 1, "公共的那份也要进回收站");

        std::fs::remove_dir_all(&home).ok();
    }

    // ─────────────── auth（#1615）───────────────

    use super::AuthState;

    /// 一台「已登记」的 manager + 隔离 roots。
    ///
    /// `needs_auth = true` ⇒ 状态造在 `Failed { auth: Some(挑战) }`（`initialize` 就 401 那条路）；
    /// `false` ⇒ 还停在 `Stopped`（没有登录入口）。
    ///
    /// ⚠️ 绝不碰真实 `~/.legion`（同 `rm_fixture` 的纪律）。
    fn auth_fixture(
        tag: &str,
        needs_auth: bool,
    ) -> (
        legion_core::Roots,
        std::path::PathBuf,
        std::sync::Arc<std::sync::Mutex<legion_core::McpManager>>,
    ) {
        use std::sync::{Arc, Mutex};

        use legion_core::domain::mcp::{McpError, McpServerConfig, McpTransport};
        use legion_core::McpManager;

        let home =
            std::env::temp_dir().join(format!("legion-auth1615-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        let roots = legion_core::Roots::from_home(&home);
        std::fs::create_dir_all(roots.mcp()).unwrap();

        let mut mgr = McpManager::new();
        mgr.register(McpServerConfig {
            icon: None,
            dgc_credential: false,

            owner: None,
            enabled: true,
            id: "srv".to_string(),
            name: "srv".to_string(),
            tools_filter: Default::default(),
            transport: McpTransport::Http {
                url: "http://127.0.0.1:9/mcp".to_string(),
                headers: vec![],
            },
        })
        .unwrap();
        if needs_auth {
            // 造出「initialize 就 401」那种状态 ⇒ Failed { auth: Some(挑战) }
            let _ = mgr.adopt(
                "srv",
                Err(McpError::NeedsAuth {
                    resource_metadata: "http://127.0.0.1:9/.well-known/oauth-protected-resource"
                        .to_string(),
                    detail: "要登录".to_string(),
                }),
            );
        }
        (roots, home, Arc::new(Mutex::new(mgr)))
    }

    /// 假的授权协调器：`first` 是第一次 `begin` 给的；`status` 依次弹 `polls`（只剩一个就停在那）。
    /// 第二次以后 `begin` 给当前状态 —— 模拟真 `AuthCoordinator` 的幂等。
    struct FakeAuth {
        first: AuthState,
        polls: std::sync::Mutex<std::collections::VecDeque<AuthState>>,
        begin_calls: std::sync::atomic::AtomicUsize,
        seen_prm: std::sync::Mutex<Vec<String>>,
        seen_scope: std::sync::Mutex<Vec<String>>,
    }

    impl FakeAuth {
        fn new(first: AuthState, polls: Vec<AuthState>) -> Self {
            Self {
                first,
                polls: std::sync::Mutex::new(polls.into()),
                begin_calls: std::sync::atomic::AtomicUsize::new(0),
                seen_prm: std::sync::Mutex::new(Vec::new()),
                seen_scope: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    impl super::McpAuthCoordinator for FakeAuth {
        fn status(
            &self,
            _roots: &legion_core::Roots,
            _scope: &legion_core::domain::scope::Scope,
            _server_id: &str,
        ) -> AuthState {
            let mut q = self.polls.lock().unwrap();
            if q.len() > 1 {
                q.pop_front().unwrap()
            } else {
                q.front().cloned().unwrap_or_else(|| self.first.clone())
            }
        }

        fn begin(
            &self,
            roots: &legion_core::Roots,
            scope: &legion_core::domain::scope::Scope,
            server_id: &str,
            prm_url: &str,
        ) -> AuthState {
            let n = self
                .begin_calls
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.seen_prm.lock().unwrap().push(prm_url.to_string());
            self.seen_scope.lock().unwrap().push(scope.to_string());
            if n == 0 {
                self.first.clone()
            } else {
                // 幂等：在飞就返回现在那个状态（跟真的 AuthCoordinator 一样）
                self.status(roots, scope, server_id)
            }
        }
    }

    #[derive(Default)]
    struct FakeOpener {
        opened: std::sync::Mutex<Vec<String>>,
        fail: bool,
    }

    impl legion_core::ports::UrlOpener for FakeOpener {
        fn open_url(&self, url: &str) -> Result<(), String> {
            if self.fail {
                return Err("测试：没有浏览器".to_string());
            }
            self.opened.lock().unwrap().push(url.to_string());
            Ok(())
        }
    }

    fn auth_tool(
        roots: &legion_core::Roots,
        mgr: std::sync::Arc<std::sync::Mutex<legion_core::McpManager>>,
        auth: std::sync::Arc<FakeAuth>,
        opener: std::sync::Arc<FakeOpener>,
        agent: Option<&str>,
    ) -> super::LegionMcpTool {
        use std::sync::Arc;

        let coordinator: Arc<dyn super::McpAuthCoordinator> = auth;
        let opener: Arc<dyn legion_core::ports::UrlOpener> = opener;
        super::LegionMcpTool::new(
            agent,
            Arc::new(std::sync::Mutex::new(super::McpRegistry::new())),
            mgr,
            roots.mcp(),
        )
        .with_roots(roots.clone())
        .with_auth(Arc::new(super::McpAuthDeps {
            coordinator,
            opener,
        }))
        .with_auth_wait(std::time::Duration::from_millis(400))
    }

    /// 判据 ①：401 的 server 上调 `action=auth` ⇒ 等出 authUrl + 拉起系统浏览器 + 状态原样带回来。
    #[tokio::test]
    async fn auth_正常路_等出地址_开浏览器_带状态() {
        use std::sync::Arc;

        use ides_core::tool::Tool;

        let (roots, home, mgr) = auth_fixture("ok", true);
        let url = "https://auth.example.com/authorize?state=x";
        let auth = Arc::new(FakeAuth::new(
            AuthState::Starting,
            vec![AuthState::Pending {
                auth_url: url.to_string(),
                expires_in_secs: 300,
            }],
        ));
        let opener = Arc::new(FakeOpener::default());
        let tool = auth_tool(
            &roots,
            mgr,
            Arc::clone(&auth),
            Arc::clone(&opener),
            Some("t1"),
        );

        let out = tool
            .call(r#"{"action":"auth","id":"srv"}"#)
            .await
            .expect("401 的 server 上 auth 应该成功");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();

        assert_eq!(v["auth"]["state"], "pending", "state 标签要原样透传：{out}");
        assert_eq!(v["auth"]["authUrl"], url, "authUrl 要原样：{out}");
        assert_eq!(v["opened"].as_bool(), Some(true), "浏览器要真被拉起：{out}");
        assert_eq!(opener.opened.lock().unwrap().as_slice(), [url]);
        assert!(
            v["hint"].as_str().unwrap().contains("同意"),
            "hint 要说清是人在浏览器里点同意：{out}"
        );
        // 登录入口来自挑战头（不是拿 url / origin 拼出来的）
        assert_eq!(
            auth.seen_prm.lock().unwrap()[0],
            "http://127.0.0.1:9/.well-known/oauth-protected-resource"
        );
        // 票落公共域（server 的 owner = None）
        assert_eq!(auth.seen_scope.lock().unwrap()[0], "公共");

        std::fs::remove_dir_all(&home).ok();
    }

    /// 判据 ②：不需要登录的 server 上 ⇒ **明确报错**，不编一个假的 authUrl 出来（也不去 begin）。
    #[tokio::test]
    async fn auth_没有登录入口就报错_不编地址() {
        use std::sync::Arc;

        use ides_core::tool::Tool;

        let (roots, home, mgr) = auth_fixture("noentry", false);
        let auth = Arc::new(FakeAuth::new(AuthState::Starting, vec![]));
        let opener = Arc::new(FakeOpener::default());
        let tool = auth_tool(&roots, mgr, Arc::clone(&auth), opener, Some("t1"));

        let err = tool
            .call(r#"{"action":"auth","id":"srv"}"#)
            .await
            .expect_err("没有登录入口就该报错");
        let msg = err.to_string();
        assert!(
            msg.contains("登录入口"),
            "报错要说清是「没有登录入口」：{msg}"
        );
        assert_eq!(
            auth.begin_calls.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "没有入口就不该去 begin（更不能拼一个地址）"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    /// 判据 ③：`Pending` 期间再调 ⇒ 同一个 authUrl，不重新注册（`begin` 的幂等）。
    #[tokio::test]
    async fn auth_pending_期间再调是同一个地址() {
        use std::sync::Arc;

        use ides_core::tool::Tool;

        let (roots, home, mgr) = auth_fixture("idem", true);
        let url = "https://auth.example.com/authorize?state=same";
        let auth = Arc::new(FakeAuth::new(
            AuthState::Pending {
                auth_url: url.to_string(),
                expires_in_secs: 299,
            },
            vec![AuthState::Pending {
                auth_url: url.to_string(),
                expires_in_secs: 298,
            }],
        ));
        let opener = Arc::new(FakeOpener::default());
        let tool = auth_tool(
            &roots,
            mgr,
            Arc::clone(&auth),
            Arc::clone(&opener),
            Some("t1"),
        );

        let out1 = tool
            .call(r#"{"action":"auth","id":"srv"}"#)
            .await
            .expect("第一次该成功");
        let out2 = tool
            .call(r#"{"action":"auth","id":"srv"}"#)
            .await
            .expect("第二次该成功");
        let v1: serde_json::Value = serde_json::from_str(&out1).unwrap();
        let v2: serde_json::Value = serde_json::from_str(&out2).unwrap();

        assert_eq!(v1["auth"]["authUrl"], url);
        assert_eq!(v2["auth"]["authUrl"], url, "重复调要拿同一个地址：{out2}");
        assert_eq!(v1["auth"]["state"], "pending");
        assert_eq!(v2["auth"]["state"], "pending");
        // 两次都走 begin —— 幂等是协调器保证的（真实现另有 core 的判据守着）
        assert_eq!(
            auth.begin_calls.load(std::sync::atomic::Ordering::SeqCst),
            2
        );

        std::fs::remove_dir_all(&home).ok();
    }

    /// 判据 ④：没接 coordinator / opener（`scope.mcp()` 那条路径）⇒ **如实拒绝**，不静默成功。
    #[tokio::test]
    async fn auth_没接线就如实拒绝() {
        use ides_core::tool::Tool;

        let (roots, home, mgr) = auth_fixture("unwired", true);
        // 不走 with_auth 的 tool —— 就是 scope.mcp() 那条装配路径；连 agent 身份也没有
        let tool = super::LegionMcpTool::new(
            None,
            std::sync::Arc::new(std::sync::Mutex::new(super::McpRegistry::new())),
            mgr,
            roots.mcp(),
        )
        .with_roots(roots.clone());

        let err = tool
            .call(r#"{"action":"auth","id":"srv"}"#)
            .await
            .expect_err("没接线就该如实拒绝");
        let msg = err.to_string();
        assert!(
            msg.contains("这个环境不支持 auth"),
            "要如实说「这个环境不支持 auth」（不是静默成功、也不是别的错）：{msg}"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    /// 开不了浏览器**不算**授权失败 —— 地址照样原样交出去（用户能自己复制）。
    #[tokio::test]
    async fn auth_浏览器打不开也把地址交出去() {
        use std::sync::Arc;

        use ides_core::tool::Tool;

        let (roots, home, mgr) = auth_fixture("noopen", true);
        let url = "https://auth.example.com/authorize?state=nobrowser";
        let auth = Arc::new(FakeAuth::new(
            AuthState::Pending {
                auth_url: url.to_string(),
                expires_in_secs: 299,
            },
            vec![],
        ));
        let opener = Arc::new(FakeOpener {
            fail: true,
            ..Default::default()
        });
        let tool = auth_tool(&roots, mgr, auth, opener, Some("t1"));

        let out = tool
            .call(r#"{"action":"auth","id":"srv"}"#)
            .await
            .expect("浏览器打不开不算授权失败");
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["auth"]["authUrl"], url);
        assert_eq!(v["opened"].as_bool(), Some(false));
        assert!(v["opened_error"].is_string(), "要带开不了的原因：{out}");
        assert!(
            v["hint"].as_str().unwrap().contains("没打开"),
            "hint 要说清浏览器没打开：{out}"
        );

        std::fs::remove_dir_all(&home).ok();
    }

    // ════════════════════════════════════════════════════════════════
    // ⭐ 装/卸通知界面（#1691）：执行体这一半
    // ════════════════════════════════════════════════════════════════

    /// 记录 `changed()` 被叫了几次。
    #[derive(Default)]
    struct CountingNotifier(std::sync::atomic::AtomicUsize);

    impl super::McpChangedNotifier for CountingNotifier {
        fn changed(&self) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    /// ⭐ 注入口有效：`with_notifier` 之后 `notify_changed()` 真能叫到它。
    ///
    /// 这条守的是 trait 分发那一段（方法级）。「`action_install`/`action_remove`
    /// 成功路径真的调了 `notify_changed()`」由 `tests/mcp_notify_wire.rs`
    /// 的源码接线断言守着（没有能成功握手的测试 server，硬跑会假绿）。
    #[test]
    fn with_notifier_notify_changed_真的叫到注入口() {
        use legion_core::McpManager;
        use std::sync::{Arc, Mutex};

        let n = Arc::new(CountingNotifier::default());
        let tool = super::LegionMcpTool::new(
            Some("t1"),
            Arc::new(Mutex::new(super::McpRegistry::new())),
            Arc::new(Mutex::new(McpManager::new())),
            std::env::temp_dir(),
        )
        .with_notifier(n.clone());

        assert_eq!(n.0.load(std::sync::atomic::Ordering::SeqCst), 0);
        tool.notify_changed();
        assert_eq!(
            n.0.load(std::sync::atomic::Ordering::SeqCst),
            1,
            "notify_changed 要真的叫到注入的 notifier"
        );
        tool.notify_changed();
        assert_eq!(
            n.0.load(std::sync::atomic::Ordering::SeqCst),
            2,
            "每叫一次加一次"
        );
    }

    /// ⭐ 反面对照：没注入 notifier 时 `notify_changed()` 是空操作、不 panic。
    /// 无头环境（测试 / 探针）本来就不该发界面事件。
    #[test]
    fn without_notifier_notify_changed_是空操作() {
        use legion_core::McpManager;
        use std::sync::{Arc, Mutex};

        let tool = super::LegionMcpTool::new(
            Some("t1"),
            Arc::new(Mutex::new(super::McpRegistry::new())),
            Arc::new(Mutex::new(McpManager::new())),
            std::env::temp_dir(),
        );
        tool.notify_changed(); // 不 panic 就算过
    }
}
