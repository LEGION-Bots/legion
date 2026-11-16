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
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use ides_core::tool::{Tool, ToolSpec};
use legion_core::domain::mcp::{McpServerConfig, McpServerStatus, McpTransport};
use legion_core::McpManager;

use crate::mcp_registry::McpRegistry;
use crate::workbench_refresh::MountNow;

/// `legion_mcp` —— 一个工具，五个动作。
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
            other => Err(anyhow::anyhow!(
                "不认识的 action {other:?}（可用：list / install / remove / attach / detach）"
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
            let (tools, why, cost, cap) = match status {
                McpServerStatus::Stopped => (0, None, None, None),
                // ⭐ **成本也一起报**（#341）：装它的代价，跟「有几个工具」并列
                McpServerStatus::Ready(cap) => (cap.tools.len(), None, Some(&cap.cost), Some(cap)),
                McpServerStatus::Failed { why } => (0, Some(why.clone()), None, None),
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

            let entry = serde_json::json!({
                "id": id,
                "name": cfg.name,
                "tools": tools,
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
        let id = self.require_id(args)?;
        let transport_kind = args
            .get("transport")
            .and_then(|v| v.as_str())
            .unwrap_or("stdio");

        // ── 构造配置（内存里先成形，别急着落盘）──
        let env = read_str_map(args, "env")?;
        let headers = read_str_map(args, "headers")?;

        let transport = match transport_kind {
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
        };

        // ⚠️⚠️ **别传前缀**：`install id=t1.gitea` 会变成 `t1.t1.gitea`。
        //
        // 这条不是防恶意（agent 给自己加前缀无害），是防**静默的双前缀** ——
        // 那样它会得到一个 `t1.t1.gitea`，然后 `attach t1.gitea` 找不到，
        // 而报错里只有「没有叫 t1.gitea 的 server」，看不出是双前缀造成的。
        if let Some(agent) = self.agent_id.as_deref() {
            if id.starts_with(&format!("{agent}.")) {
                let short = id.strip_prefix(&format!("{agent}.")).unwrap_or(&id);
                return Err(anyhow::anyhow!(
                    "id 不用带 \"{agent}.\" 前缀 —— 私有 MCP 会自动加。\n\n直接传短名：action=install id={short}\n\n（传 \"{id}\" 会变成 \"{agent}.{id}\"，多一层前缀，之后 attach 找不到）"
                ));
            }
        }

        // ⭐ 先算「写到哪、注册成什么」—— 后面的 config 和 start 都要用
        let (path, full_id) = self.target(&id);
        let dir = path.parent().unwrap_or(&self.mcp_dir).to_path_buf();

        let config = McpServerConfig {
            enabled: true,
            // ⭐ 注册表 key = 完整 id（私有带 `<agent>.` 前缀，见 `target`）
            id: full_id.clone(),
            name: args
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(&id)
                .to_string(),
            // ⚠️ agent install 不带平台域过滤（那只有人能定）。
            // 平台域是**硬边界** —— agent 能给自己设就等于没有边界。
            tools_filter: legion_core::domain::mcp::ToolFilter::default(),
            // ⭐⭐ **归属层**（#444）—— 从 scope 自动填，**不开 `to` 参数**
            //
            // | 谁在 install | owner | 含义 |
            // |---|---|---|
            // | agent（有 LegionScope） | `Some(自己)` | 私人房间 |
            // | 没 scope（人 / 测试 / 探针） | `None` | 公共（客厅） |
            //
            // ⚠️ **为什么不开参数**：带 `to=` 的原语是假原语 ——
            //    t1 写 `to=t2` 就当场失效，而且比没有更糟（多一层假安全）。
            //    归属必须跟身份一样从 LegionScope 来：构造时绑定，agent 不能自称。
            owner: self.agent_id.clone(),
            transport,
        };

        // ⚠️ 明文密钥警告（照 ides）—— 只警告不拦，因为临时调试有正当用法
        let warnings = warn_plaintext_secrets(&config);

        // ── 写 toml（临时文件 + 原子改名）──
        //
        // ⚠️ 为什么原子改名：写到一半崩了会留半残 toml，
        //    下次启动加载就报一个看不懂的解析错。
        std::fs::create_dir_all(&dir)
            .map_err(|e| anyhow::anyhow!("建不了 {}：{e}", dir.display()))?;
        // ⚠️ 这个字段问的是**注册表里原本有没有同名条目**，不是「磁盘上文件在不在」。
        //
        // 🐛 之前写成 `path.exists()` —— 覆盖安装时文件本来就在（马上就重写），
        //    所以它恒为 true，**永远反映不了「替换了旧注册」这件事**（t1 指出）。
        let replaced = self
            .manager
            .lock()
            .map(|m| m.list().iter().any(|(existing, _, _)| *existing == full_id))
            .unwrap_or(false);

        // ⚠️⚠️ **落盘用引用形式，注册用展开后的** —— 两者不能是同一份
        //
        // | 位置 | 该是什么 | 为什么 |
        // |---|---|---|
        // | 磁盘 toml | `"${secret:t1gitea}"` | 配置可以到处飞，真值只留在原地 |
        // | 内存 config | 真值 | 起进程要真值，它是 `Command::env()` 的参数 |
        //
        // 🐛 2026-11-13：这里原来只写了一行 `write_toml_atomic(&path, &config)`，
        //    然后拿**同一份** `config` 去 `register` —— 磁盘对了，内存错了。
        //    后果：进程 env 里是字面量 `${secret:t1gitea}`（17 字符），
        //    gitea-mcp 报 `invalid token`，**必须重启 legion 才好**
        //    （重启走 `load_one`，它天然会展开）。
        //
        // ⚠️ 展开失败（secret 文件不存在 / 名字不合法 / 展开后还是占位符）
        //    必须**在写盘之前**就报错 —— 否则磁盘上留一份装不起来的配置，
        //    而 agent 只看到「注册失败」，不知道该去修哪里。
        // ⭐⭐ **按装它的那个 agent 的域解析 secret**（#444 阶段 5）
        //
        // 这是「agent 能用自己的凭据」的最后一块：
        // `env: {GITEA_ACCESS_TOKEN: "${secret:gitea}"}` 在 t1 手里读
        // `profiles/t1/secrets/gitea`（t1 自己的），不是全局那份。
        //
        // ⚠️ 没有 agent 身份（人 / 测试 / 探针）⇒ 根域，只看 `~/.legion/secrets/`。
        //
        // ⚠️ 落盘**仍然**用未展开的 `config`（引用形式）——
        //    这条纪律在阶段 0 立的，展开只喂给 `register`。
        let scope = legion_core::domain::scope::Scope::from_agent(self.agent_id.clone());
        let runtime_config =
            legion_core::mcp::loader::expand_secrets_scoped(&config, &self.roots(), &scope)
                .map_err(|e| {
                    anyhow::anyhow!(
                        "env / headers 里的引用展开失败，**没有写盘**：{e}\n\
                 \n\
                 ⚠️ `${{secret:名字}}` 读的是 `~/.legion/secrets/名字`。\n\
                 先确认那个文件在、内容非空，再重试 install。"
                    )
                })?;

        write_toml_atomic(&path, &config)?;

        // ══════════════════════════════════════════════════════════════
        // 注册 + 起进程 —— ⭐ **三段式，中间那段绝不持锁**（issue #464）
        //
        // ## 为什么不能像原来那样「一把锁包住注册 + 握手」
        //
        // 原来是这样：
        //
        // ```text
        // let mut mgr = self.manager.lock()?;   ← 上锁
        // ...
        // match mgr.start(&id) { ... }          ← 握手（最长 30 秒）一直握着
        // ```
        //
        // `start(&mut self)` 要 `&mut self` ⇒ 必然持锁，而连接是最慢的一步
        // （spawn + 握手，`CONNECT_TIMEOUT_SECS` = 30 秒上限）。
        //
        // 后果**不只是这个 turn 卡住**：这份 manager 是全平台共享的，
        // 卡住期间 `list` / HUD 态势 / 别的 agent 的 attach **全部排队**。
        // ⇒ 「装一个坏 server」= 整个 MCP 子系统冻结 30 秒，
        //    而用户按 STOP 也没用（abort 是协作式的，`select!` 里
        //    `call_one` 不返回 Pending 就永远轮不到 abort 分支）。
        //
        // ## 正确形态就在同一个 crate 里：`start_all` 早就这么写了
        //
        // ```text
        // ① 挑（短锁）        ← 锁放掉
        // ② 并发连            ← 锁外，各自 spawn + 握手
        // ③ 收编（短锁）
        // ```
        //
        // 而且 `connect_one` 自己的文档就写着：
        // 「⚠️ 单独抽出来是为了**并发**…它**不需要 `&mut McpServerConfig`**」
        //
        // ⇒ 全仓只有这一处「握着锁调 connect_one」，改掉它就齐了。
        // ══════════════════════════════════════════════════════════════

        // ── ① 短锁：替换 + 注册 + 取一份配置 ──
        //
        // ⚠️ 连的配置要**先 clone 出来**，不能留借用 —— 下一步要放锁。
        let connect_config = {
            let mut mgr = self
                .manager
                .lock()
                .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;

            // ⚠️⚠️ **覆盖语义**：install 的意思是「装成这个样子」，同名就要能覆盖。
            //
            // 🐛 之前这里只调了 `shutdown` —— 那只停进程、**Entry 还在**，
            //    于是下一行 `register` 仍然撞 "server id 重了"，**永远装不回去**。
            //    必须 shutdown（停）+ unregister（忘）**两件都做**。
            // ⚠️ 用 `full_id`（私有 MCP 带 `<agent>.` 前缀，#467）——
            //    注册 / 覆盖 / 报错里说到的都必须是**同一个名字**，
            //    否则 agent 拿短名去 remove 会失败，而不知道错在哪。
            if replaced {
                mgr.shutdown(&full_id).ok();
                mgr.unregister(&full_id);
            }
            let cfg = runtime_config.clone();
            mgr.register(runtime_config).map_err(|e| {
                // ⚠️ 这里失败时配置**已经写盘了** —— 必须说清文件在哪，
                //    否则 agent 只看到「注册失败」+ 磁盘上一个它不知道的残留文件
                //    （t1 2026-11-03 指出：之前这条消息里没提路径）
                anyhow::anyhow!(
                    "注册失败：{e}\n\
                     \n\
                     配置已写到：{}\n\
                     不想要了就 remove id={full_id}。",
                    path.display()
                )
            })?;
            cfg
        }; // ← ⭐ 锁在这里放掉。下面握手最长 30 秒，**全平台都不再被它堵住**。

        // ── ② 锁外：连接（慢的那一步，也是可能卡的那一步） ──
        //
        // ⚠️ 这里**绝不能**出现 `.lock()` —— 判据就是这条。
        let connected = legion_core::mcp::manager::connect_one(&connect_config);

        // ── ③ 短锁：收编（把结果写回注册表） ──
        let mut mgr = self
            .manager
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;
        // ⚠️ 收编用 `full_id`（#467 私有 MCP 带前缀）——
        //    跟 ① 段注册用的名字必须一致。
        match mgr.adopt(&full_id, connected) {
            Ok(()) => {
                let n = mgr.capability(&full_id).map(|c| c.tools.len()).unwrap_or(0);
                let tool_names: Vec<String> = mgr
                    .capability(&full_id)
                    .map(|c| c.tools.iter().map(|t| t.name.clone()).collect())
                    .unwrap_or_default();
                Ok(serde_json::to_string_pretty(&serde_json::json!({
                    "status": "connected",
                    // ⭐⭐ **回显完整 id** —— 私有装成 `t1.gitea` 而不是 `gitea`。
                    //
                    // 为什么这项不能省：agent 传的是短名 `gitea`，实际注册的却带前缀。
                    // 不回显的话，它下一步 `attach gitea` 会失败，而**不知道为什么会失败**
                    // —— 那正是今天一直在修的那类静默失效。
                    "id": full_id,
                    "requested_id": id,
                    "toml": path.display().to_string(),
                    "replaced_existing": replaced,
                    "tool_count": n,
                    "tools": tool_names,
                    "warnings": warnings,
                    "hint": if full_id != id {
                        format!(
                            "装好并握手成功（{n} 个工具）。\n\n\
                             ⚠️ 注册名是 **{full_id}**（不是 {id}）—— 私有 MCP 自动带 \"<agent>.\" 前缀，\
                             这样不同 agent 可以各叫 {id} 而不撞车。\n\
                             调 action=attach id={full_id} 才会出现在你的 schema 里。"
                        )
                    } else {
                        format!(
                            "装好并握手成功（{n} 个工具）。\
                             ⚠️ 还没挂给你 —— 调 action=attach id={full_id} 才会出现在你的 schema 里。"
                        )
                    }
                }))?)
            }
            Err(e) => {
                // 状态已经记成 Failed（manager 内部干的），HUD 会显示
                let why = e.to_string();
                Err(anyhow::anyhow!(
                    "装上了配置但**握手失败**：{why}\n\
                     \n\
                     配置文件留着：{}\n\
                     \n\
                     常见原因：\n\
                     · 命令不在 PATH（`which <command>` 看看有没有输出）\n\
                     · token 没设（`echo $YOUR_TOKEN` 看空不空）\n\
                     · 网络不通 / 端口被占\n\
                     \n\
                     修好之后**再调一次 install 会覆盖**这份配置；不想要了就 remove。",
                    path.display()
                ))
            }
        }
    }

    // ─────────────── remove ───────────────

    fn action_remove(&self, args: &serde_json::Value) -> anyhow::Result<String> {
        let id = self.require_id(args)?;

        // ⚠️⚠️ **顺序不能反**：先停进程 → 再摘注册表 → 最后删文件。
        //
        // 反了会怎样：先删文件 ⇒ 还在跑的 server 变成孤儿（进程活着、
        // 配置没了、下次启动不知道它是谁）。
        //
        // ## ⚠️⚠️ 这里有**两张**表，都容易叫「注册表」，别搞混
        //
        // | 表 | 在哪 | 记什么 | 谁清 |
        // |---|---|---|---|
        // | `mgr.servers` | `McpManager` 内 | **平台持有哪些 server**（含配置 + 连接） | `mgr.unregister` |
        // | `self.registry` | `McpRegistry` | **哪个 agent 挂了哪个 server** | `forget_server` |
        //
        // 🐛 **2026-11-03 的 bug 正是漏了第一张**：只清了挂载表，
        //    `mgr.servers` 里那条 Entry 永远留着 ⇒ 同一个 id 永远重名，
        //    **卸载后再也装不回来**（t1 在慢通道里实测出来的）。
        let mut mgr = self
            .manager
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP manager 锁中毒"))?;

        let existed = mgr.list().iter().any(|(existing, _, _)| *existing == id);

        // ① 停进程（幂等：没起也不报错）
        let stopped = mgr.shutdown(&id).is_ok();

        // ② ⭐ **从平台注册表里摘掉**（不是「停」，是「忘」）
        let unregistered = mgr.unregister(&id).is_some();

        // ③ 从所有 agent 的**挂载表**里清掉（⚠️ 不只是「我」——
        //    删一个 server 是全局动作，留着别人的悬空引用就是 bug）
        let detached_from = self
            .registry
            .lock()
            .map_err(|_| anyhow::anyhow!("MCP 注册表锁中毒"))?
            .forget_server(&id);
        drop(mgr);

        // ④ 删文件（⭐ 路径按归属反推 —— 私有的在 `profiles/<agent>/mcp/`）
        let path = self.config_path_of(&id);
        let file_removed = if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|e| anyhow::anyhow!("删不了 {}：{e}", path.display()))?;
            true
        } else {
            false
        };

        if !existed && !file_removed {
            return Err(anyhow::anyhow!(
                "没有叫 {id:?} 的 server（注册表里没有，{} 也不存在）",
                path.display()
            ));
        }

        // ⚠️ `unregistered: false` 但 `existed: true` 是**异常信号** ——
        //    说明 list 能看到、remove 却摘不掉（内部不一致）。
        //    不报错（remove 的语义是「让它可以重装」，文件删了就算达成），
        //    但要在返回里露出来，别让人以为一切正常。
        Ok(serde_json::to_string_pretty(&serde_json::json!({
            "removed": id,
            "stopped": stopped,
            // ⭐ 三个「真做了没有」的字段，缺一个就只能靠猜
            "unregistered": unregistered,
            "detached_from_agents": detached_from,
            "toml_deleted": file_removed,
            // ⚠️ 这条是给 agent 看的：摘干净了才敢说能重装
            "hint": if unregistered || file_removed {
                "已从平台注册表和所有 agent 的挂载里摘掉。可以重新 install 同名了。"
            } else {
                "⚠️ 既没摘掉注册表条目、也没删到文件 —— 这个 id 可能仍然重名，\
                 再 install 会失败。请报告这个现象。"
            }
        }))?)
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
            let Some(status) = mgr.status(&id) else {
                // ⭐ 报错带候选（不自动 fallback，见 `not_found`）
                return Err(self.not_found(&id, &mgr));
            };
            // ⚠️ **人关掉的不能 attach**（#314 §11.2 进程层）
            //
            // 不挡的话，下面那行 `start` 会把一个**人明确 disable 的** server
            // 拉起来 ⇒ enable/disable 形同虚设（agent 绕过人的开关 = 提权）。
            if !mgr.is_enabled(&id).unwrap_or(false) {
                return Err(anyhow::anyhow!(
                    "server {id:?} 已被停用（enabled = false）—— \
                     这是**人的**开关，agent 改不了；要用来得让用户先启用它"
                ));
            }

            // ⭐⭐ **归属校验**（#444 阶段 2）—— 别人私有的不能挂
            //
            // ## ⚠️⚠️ 位置很关键：必须在 `start()` **之前**
            //
            // `start()` 有副作用（起进程 / 建连接）。先起再报错的话，
            // 一个**本来不属于你**的 server 会被你拉起来跑着 ——
            // 报错看起来拦住了，实际什么都没拦住（连接、成本、凭据全已经发生了）。
            //
            // ## 为什么拒绝时要把 owner 说出来
            //
            // 不说的话，agent 只知道「挂不上」，会去猜（改名冒充？换个 id？）。
            // 说清了它就知道这是**别人的**，该走的路是「找用户给你一份」。
            match mgr.owner_of(&id) {
                // 公共（客厅）—— 谁都能挂。这是 `owner = None` 的语义，不是「没设置」
                Some(None) => {}
                // 自己的
                Some(Some(owner)) if owner == agent => {}
                // 别人的私有 —— 拒
                Some(Some(owner)) => {
                    return Err(anyhow::anyhow!(
                        "server {id:?} 是 **{owner}** 的私人 server，你不能挂。\n\
                         \n\
                         归属来自 `McpServerConfig.owner`（install 时从 scope 自动填的）——\n\
                         这是**结构约束**，不是命名约定：改名 / 换 id / 传参都绕不过去。\n\
                         \n\
                         想用的话：让用户给你装一份（你自己 install 出来的就是你的），\n\
                         或者用公共的那份（如果存在）。"
                    ));
                }
                // 没有这个 server
                None => {
                    return Err(self.not_found(&id, &mgr));
                }
            }
            if matches!(status, McpServerStatus::Ready(_)) {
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

/// 写 toml：临时文件 + 原子改名。
fn write_toml_atomic(path: &Path, config: &McpServerConfig) -> anyhow::Result<()> {
    let tmp = path.with_extension("toml.tmp");
    let body = to_toml(config);
    std::fs::write(&tmp, body).map_err(|e| anyhow::anyhow!("写不了 {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| anyhow::anyhow!("改名不了 {}: {e}", path.display()))?;
    Ok(())
}

/// [`McpServerConfig`] → 磁盘上的扁平 toml 形状。
///
/// ⚠️ **实现在 `legion-core::mcp::loader::to_toml`**（2026-11-14 搬过去的）——
/// 因为**两个调用方**要写配置：这里的 `install`，和界面的 enable/disable。
/// 留两份迟早写出不同形状，而症状是「写进去的读不回来」，只有重启才发现。
///
/// 这个 `use` 是**故意的**：让本文件里的 `to_toml(...)` 调用点一个字都不用改，
/// 同时结构上保证只有一份实现。
use legion_core::mcp::loader::to_toml;

/// 明文密钥检测（照 ides）—— 只**警告**不拦。
fn warn_plaintext_secrets(config: &McpServerConfig) -> Vec<String> {
    let mut out = Vec::new();
    let looks_secret = |k: &str, v: &str| -> bool {
        let ku = k.to_uppercase();
        let key_is_secret = ku.contains("TOKEN")
            || ku.contains("KEY")
            || ku.contains("SECRET")
            || ku.contains("PASSWORD");
        // ⚠️ `${VAR}` 引用是**正确**写法，不算明文
        key_is_secret && !v.contains("${") && !v.is_empty()
    };

    match &config.transport {
        McpTransport::Stdio { env, .. } => {
            for (k, v) in env {
                if looks_secret(k, v) {
                    out.push(format!(
                        "环境变量 {k} 看起来是明文密钥 —— 建议改成 \"${{{k}}}\" \
                         并在环境里 export"
                    ));
                }
            }
        }
        McpTransport::Http { headers, .. } => {
            for (k, v) in headers {
                let vl = v.to_lowercase();
                if looks_secret(k, v) || vl.contains("bearer ") {
                    out.push(format!(
                        "请求头 {k} 看起来是明文密钥 —— 建议改成 \"${{VAR}}\" 引用"
                    ));
                }
            }
        }
        McpTransport::InProcess { .. } => {}
    }
    out
}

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
/// ⭐ **`include` 一个都没匹配上就报错** —— 不静默（issue #471）。
///
/// ## 为什么必须报错
///
/// `attach` 返回成功 + `tool_count: 0` 是**最难查的形态**：注册表挂上了、
/// hint 说「已生效」，而 agent 下一轮发现自己一个工具都没有 ——
/// 它**分不清是名字写错还是被策略挡了**，只能反复试名字。
///
/// ## 为什么要分两种「空」
///
/// | 成因 | agent 该做什么 |
/// |---|---|
/// | include 在全量工具面里**就没沾边** | 改名字（它能自己解决）|
/// | 沾边了，但被**平台域 exclude** 挡掉 | 找用户（它写什么都拿不回来）|
///
/// 混成一句「没匹配上」会让 agent 在第二种上白折腾 —— 那是硬边界。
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
    let hit = |names: &[String]| {
        names
            .iter()
            .any(|t| include.iter().any(|p| glob_match(p, t)))
    };

    if !hit(all) {
        return Err(anyhow::anyhow!(
            "include {:?} 一个工具都没匹配上 —— 什么都没挂上。\n\n\
             它现在有这 {} 个工具：\n  {}\n\n\
             （glob 只支持 `*` 和 `?`；多个模式用逗号分隔）",
            include,
            all.len(),
            preview_tool_names(all),
        ));
    }

    if let Some(kept) = platform_kept {
        if !hit(kept) {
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
    #[test]
    fn install_没有scope时装成公共() {
        use std::sync::{Arc, Mutex};

        use legion_core::McpManager;

        let dir =
            std::env::temp_dir().join(format!("legion-install-noscope-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let tool = super::LegionMcpTool::new(
            None,
            Arc::new(Mutex::new(super::McpRegistry::new())),
            Arc::new(Mutex::new(McpManager::new())),
            &dir,
        );

        let args = serde_json::json!({
            "id": "probe-public",
            "transport": "stdio",
            "command": "/bin/true",
        });
        let _ = tool.action_install(&args);

        let written =
            std::fs::read_to_string(dir.join("probe-public.toml")).expect("配置应该已经写盘");
        assert!(
            !written.contains("owner"),
            "没 scope 就不该有归属（省略=公共）：{written}"
        );

        let _ = std::fs::remove_dir_all(&dir);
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
}
