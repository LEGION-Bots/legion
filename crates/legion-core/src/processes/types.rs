//! 后台任务的**纯数据**类型 —— 没有锁、没有逻辑，只有形状。
//!
//! ⚠️ 放在单独文件里的理由：这些类型会被**四个工具 + UI + 前端契约**同时用，
//! 它们是最容易「各写一份、慢慢漂」的地方。单独一个文件，改的时候一眼看得全。

use serde::{Deserialize, Serialize};

/// 一个后台进程的**句柄**。
///
/// ## 为什么不是裸 `u32`（pid）
///
/// pid 有两个问题：
///
/// 1. **会被复用** —— 进程退出后 pid 可能被系统分给别的进程。拿一个过期的
///    pid 去 kill，杀的是**别人**。
/// 2. **不是我们自己的 key** —— 同一个 pid 在「刚 spawn」和「已经退出」两个
///    时刻指向不同的事实。
///
/// ⇒ 我们自己发一个 id，pid 只作为一个**观察值**挂在行上。
///
/// ## 形状
///
/// `proc_<8 位十六进制>` —— 前缀让人一眼看出这是什么（日志里跟 turn_id /
/// call_id 混在一起时尤其有用），后面是计数器，进程内唯一。
///
/// ⚠️ **不保证跨重启唯一** —— 因为表本来就不跨重启（见模块文档「不落库」）。
/// 唯一性只需要在「一次 legion 生命周期内」成立。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProcessId(String);

impl ProcessId {
    /// 从计数器造一个。
    pub fn new(n: u64) -> Self {
        Self(format!("proc_{n:08x}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ProcessId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::str::FromStr for ProcessId {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        if s.starts_with("proc_") && s.len() > 5 {
            Ok(Self(s.to_string()))
        } else {
            Err(format!(
                "不是合法的 ProcessId：{s}（应该形如 proc_0000000a）"
            ))
        }
    }
}

/// 这是**哪一类**后台任务。
///
/// ## ⚠️ 这个枚举是「将来」的地基，现在只填 `Bash`
///
/// 表结构现在就是通用的 —— 加一个新 kind 只是加一个枚举值，
/// **不用动表、不用改迁移**（本来也没有迁移，见模块文档）。
///
/// ## 为什么 kind 不能省（「反正现在只有 bash」）
///
/// UI 要回答的第一个问题是「这行是什么东西」。`command` 字段对 bash 是命令行、
/// 对 cron 是表达式、对 watchdog 是谓词 —— **同一个字段不同 kind 语义不同**。
/// 不带 kind，UI 只能靠猜。
///
/// ⚠️ 更要紧的是：**通知文案不一样**。bash 结束时说「命令完成 / 失败」，
/// cron 说「这次触发跑完了」，watchdog 说「条件达到了」。这个分支必须有地方挂。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessKind {
    /// `bash` 工具起的后台命令（第一个试点）
    Bash,
    /// 条件轮询（规划中）
    Watchdog,
    /// 定时触发（规划中）
    Cron,
    /// 子代理（规划中）
    Subagent,
}

impl ProcessKind {
    /// 给 agent / UI 看的中文名。
    pub fn label(self) -> &'static str {
        match self {
            Self::Bash => "命令",
            Self::Watchdog => "条件轮询",
            Self::Cron => "定时任务",
            Self::Subagent => "子代理",
        }
    }
}

/// 一个后台进程**现在怎么样**。
///
/// ## ⚠️⚠️ 这里的每一个值都是**内核事实**，不是推测
///
/// | 状态 | 怎么得到的 |
/// |---|---|
/// | `Starting` | 我们刚 spawn，还没查过 |
/// | `Running` | `try_wait()` 返回 `Ok(None)` |
/// | `Exited / Failed` | `try_wait()` 返回 `Ok(Some(status))` |
/// | `Killed` | **我们**主动 `kill()` 的（不是它自己退的） |
///
/// ⇒ 判据：**任何时候都能拿 `try_wait` 对账。**
///
/// ## ⚠️ 它**不回答**「它是不是卡死了」
///
/// 「还在正常干活」只能靠**最后一次输出时间**（[`ProcessRow::last_output_at`]）
/// 推 —— 那是**软观测**，跟 status 是两个来源。
///
/// UI 想画「绿点 / 黄点」就得先分得清这两类。用一个绿点表示这两件事，
/// 那个绿点就在说谎。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProcessStatus {
    /// 刚 spawn，还没对过账
    Starting,
    /// 内核说它还活着
    Running,
    /// 自己退出的，带着退出码
    Exited {
        /// 退出码。⚠️ `None` = 被信号杀的（unix）—— 不是「成功」
        code: Option<i32>,
    },
    /// 起不来 / 中途出错（我们这边的错，不是命令的退出码）
    Failed {
        /// 为什么
        reason: String,
    },
    /// **我们**主动停的（`process_stop` 或宿主退出）
    Killed,
}

impl ProcessStatus {
    /// 是不是「已经结束」—— 结束的不会再有输出，也不用再对账。
    pub fn is_terminal(&self) -> bool {
        !matches!(self, Self::Starting | Self::Running)
    }

    /// 给 agent 看的一句话。
    pub fn label(&self) -> String {
        match self {
            Self::Starting => "启动中".to_string(),
            Self::Running => "运行中".to_string(),
            Self::Exited { code: Some(0) } => "已完成".to_string(),
            Self::Exited { code: Some(c) } => format!("已退出（code {c}）"),
            Self::Exited { code: None } => "已退出（被信号终止）".to_string(),
            Self::Failed { reason } => format!("失败：{reason}"),
            Self::Killed => "已停止".to_string(),
        }
    }
}

/// 表里的一行 —— **给 agent 和 UI 看的快照**。
///
/// ## ⚠️ 它不含输出
///
/// 输出走另一个通道（阶段 ③ 的双游标）：
///
/// | 消费者 | 接口 | 语义 |
/// |---|---|---|
/// | agent | `output(since)` | **增量、消费性**（读了就推进游标） |
/// | UI | `snapshot()` | **只读、可反复看** |
///
/// ⚠️⚠️ **两个消费者不能共用一个游标** —— UI 如果用错接口，会静默偷走
/// 模型永远看不到的字节。
///
/// ## ⚠️ `rename_all = "camelCase"` **必须有**
///
/// 前端契约是 camelCase，Rust 字段是 snake_case。少了这行，前端拿到的是
/// `started_at` 而 TS 声明 `startedAt` ⇒ **类型检查全绿、运行值是 `undefined`**
/// （`platform::OsInfo` 的注释里记着同一个坑，那边的测试
/// `serializes_to_camel_case` 就是钉这个的）。
///
/// `row_serializes_to_json` 是本文件的对应测试。
///
/// ## ⚠️ 它也不含 `Child` / `ProcessGroup`
///
/// 那些是**能杀进程的句柄**，只住在 [`super::registry`] 内部。快照能随便传、
/// 能序列化给前端；句柄不能。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProcessRow {
    /// 句柄（agent 和 UI 都认这个）
    pub id: ProcessId,
    /// ⭐ **归属** —— 哪个 agent 起的。
    ///
    /// ## 为什么是字符串不是外键
    ///
    /// agent 会被删，而记录要留住「当时是谁起的那条」。外键会跟着级联，
    /// **历史就丢了**。
    ///
    /// ⚠️ 注意：这个理由跟 `todo.assignee` **没关系**。todo 在 legion 只是
    /// 一个普通待办清单工具（不是 agent 的 plan todo），它的 `assignee` 表示
    /// 「这条待办归谁管」，不表示「进程归哪个 agent」—— **类比不成立**
    /// （见 #495 的评论）。
    pub agent: String,
    /// 哪一类（bash / watchdog / cron / subagent）
    pub kind: ProcessKind,
    /// 默认取命令首行 —— UI 一行放不下完整命令
    pub name: String,
    /// ⭐ **人话名** —— agent 起任务时自己填的（issue #883）。
    ///
    /// ## 为什么不能拿 `name` 顶替
    ///
    /// `name` 是**命令摘要**：同一个 `npm run dev` 起三次，三行一模一样。
    /// 而人要靠这一行决定「该不该停掉它」—— 停掉是整棵进程树一起杀，
    /// agent 那边的活就没了。`npm run dev -- --port 1433` 对人不说明「在干嘛」。
    ///
    /// ## `None` 与空串
    ///
    /// `None` = **agent 没填**（UI 必须显式说「未说明用途」，不能假装命令就是说明）。
    /// 空白串在登记时就被收敛成 `None`（见 [`super::registry::short_title`]）。
    pub title: Option<String>,
    /// **完整**命令行 —— kill 确认框要重述它，截断了就不可信了
    pub command: String,
    /// 起在哪个目录
    pub cwd: String,
    /// 进程 pid（⚠️ 只是观察值，不是我们的 key）
    pub pid: Option<u32>,
    /// 什么时候起的（RFC3339）
    pub started_at: String,
    /// 什么时候结束的（`None` = 还在跑）
    pub ended_at: Option<String>,
    /// 现在怎么样
    pub status: ProcessStatus,
    /// ⭐ **最后一次输出是什么时候**（软观测）
    ///
    /// 「还在正常干活」只能靠这个推 —— status 只回答「活着没」。
    /// `None` = 还没出过任何输出。
    pub last_output_at: Option<String>,
}
