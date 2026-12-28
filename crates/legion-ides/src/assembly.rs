//! 装配层：把 ides-core 的三个部件拼成一个能跑的 agent。
//!
//! # 这里放什么、不放什么
//!
//! **放**：装配顺序、类型转换、路径落到 `Store` 上。
//! **不放**：任何业务判断（该不该提炼、记忆保留多久、什么算重要）——
//! 那些都在 `GnmMemory` 里，legion 不碰。
//!
//! # 为什么 legion 不用自己实现 `Memory`
//!
//! `GnmMemory` 已经是 ides-core 的标配记忆（rem/raw/self 提炼、canon 图谱、热力统计）。
//! 重写一遍等于把 gnm 整个复刻 —— 没有任何理由。
//!
//! ⭐ **唯一的空间变量是「库放哪儿」**：`GnmMemory` 里一行路径都没有（纯依赖注入），
//! 它要的是 `Arc<dyn Store>`，而 `RedbStore::open(path)` 才吃路径。
//! ⇒ legion 的全部工作就是**挑一条路径**，然后把链子接上。

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use ides_core::gnm::RedbStore;
use ides_core::tool::ToolSet;
use ides_core::{Agent, AgentRuntime, GnmMemory, LlmClient};

use crate::chat_adapter::ChatAdapter;

/// **一个 LlmClient 是给谁用的** —— 这决定了它该怎么配。
///
/// # 为什么要分成两个（不是优化，是隔离）
///
/// 同一个 client 干两件事，会带来三个具体问题（都不是理论担忧）：
///
/// | 问题 | 后果 |
/// |---|---|
/// | **effort 分不开** | 对话要 `high`（想得深）、提炼要 `low`（快、别写小作文）—— 一个 client 只能二选一 |
/// | **连接池互相占** | 提炼是长请求，会占住共享连接 ⇒ **主对话排队等它**（hermes-rs-ides #516 的事故记录） |
/// | **超时不同** | 对话可以短（用户等着），提炼得长（跑完才准） |
///
/// ⚠️ 2026-10-24 实测（DeepSeek `deepseek-v4-pro`）：**不显式设 effort ≠ 默认档，
///    而是最重档**。同一道题，不传 = reasoning 169 字符；设 `low` = 86 字符。
///    所以提炼**必须显式设 low**，否则「慢 + 写小作文 + 卡代谢队列」。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LlmRole {
    /// 跟用户对话：要思考深度、要流式。
    Chat,
    /// gnm 记忆提炼：要快、要省钱、要避免写小作文。
    ///
    /// ⚠️ 它是 tick 驱动的**后台低频任务**，跑慢会卡住代谢队列。
    Refine,
}

/// 记忆库文件名 —— 一个 profile 一个库。
///
/// ⚠️ **一个 profile 一个库不是惯例，是硬约束**：redb 自己有文件锁，
/// 同一路径开两次会 `Database already open`。legion 一个 agent 一个 profile，
/// 天然对得上，所以这条既是约束也是加分项。
pub const MEMORY_DB_FILE: &str = "memory.redb";

/// 算某个 agent 的记忆库路径（纯函数，不碰磁盘）。
///
/// 约定：`<profile_dir>/memory.redb`，
/// 而 `profile_dir` 应当来自 `legion_core::paths::Roots::profile(agent)`
/// （= `~/.legion/profiles/<agent>`）。
///
/// ⚠️ 这里刻意只接 `profile_dir` 而不依赖 `legion_core::Roots` ——
/// 让本函数可测、也让 legion-ides 不必为了算个路径去依赖整个 core。
pub fn memory_db_path(profile_dir: impl AsRef<Path>) -> std::path::PathBuf {
    profile_dir.as_ref().join(MEMORY_DB_FILE)
}

/// 确定性验证 `memory.redb` 的独占锁**此刻已经释放**（#1523 返工）。
///
/// # 为什么需要它
///
/// 移除一个 agent 的最后一步是把它的 profile 目录 rename 进废纸篓。Windows 上
/// 只要目录里的 `memory.redb` 还被持有句柄，整目录 rename 就会被拒（`os error 5`）。
/// 卸载逻辑（shutdown + drop 句柄）做完之后，**不能想当然地认为锁已经放了** ——
/// shi 在 ides-core #94 里写明「shutdown_ref 返回 ≠ 文件可 rename」。原来直接返回
/// Ok，把「锁没放」静默藏成 rename 时的 `os error 5`。
///
/// # 判据（不是猜测）
///
/// redb 对同一路径的独占是底层文件锁机械保证的（ides-gnm
/// `redb_is_exclusive_per_path` 钉住：第二把开同路径必 Err，drop 后又能开）。
/// 所以「能不能再独占 open 一次」就是锁有没有放的**权威判据** —— 不数 Arc、不看时序。
///
/// # 两个坑（都踩过）
///
/// 1. 用 `open_without_maintenance` 而非 `open`：后者会自动 maintain_disk
///    （purge + compact，真正改写整库）。前者省掉了这个大副作用；它内部仍有
///    一次 `begin_write` + 建已存在的表 + `commit` 的空事务 —— 对**即将被删除**的
///    库无害，但别对外声称探针「完全只读」。
/// 2. 探针**开成功必须立刻 drop**：它自己也是独占句柄；留着 = 刚放掉的锁又被
///    探针占上，rename 照样失败。
///
/// # 返回
///
/// - 库文件不存在（agent 从没预热过）⇒ Ok：没有锁要放，也没造出库文件。
/// - 能独占打开并立即 drop ⇒ Ok：锁确认释放。
/// - 打不开 ⇒ Err：锁仍被持有，错误信息带路径和底层原因，调用方据此定位。
pub fn assert_memory_db_unlocked(profile_dir: impl AsRef<Path>) -> Result<(), String> {
    let db_path = memory_db_path(profile_dir);
    // 从没预热过就没有库文件 —— 不探测，更不能用 open 凭空造一个出来。
    if !db_path.exists() {
        return Ok(());
    }
    match RedbStore::open_without_maintenance(&db_path) {
        Ok(probe) => {
            drop(probe); // ⚠️ 立刻放掉探针自己的独占句柄
            Ok(())
        }
        Err(e) => Err(format!("{} 仍被占用（锁未释放）—— {e}", db_path.display())),
    }
}

/// 装配出来的三件套。
///
/// ⚠️ `memory` 必须同时给 `agent` 和 `runtime` —— 三处引用**同一份**记忆。
/// 「怎么造 turn 开始的刷新 hook」—— 原料，不是成品。
///
/// ⚠️ 为什么不直接传 `Arc<dyn Hook>`：hook 必须持有**这个函数内部造的**
/// 那个 `toolset` 的 clone。调用方拿不到那个实例 ⇒ 只能传原料，在这儿造。
///
/// 判据：**hook 和 toolset 必须是同一个实例**，否则它改的是另一张表。
pub struct RefreshSpec {
    pub agent_id: String,
    pub registry: Arc<std::sync::Mutex<crate::mcp_registry::McpRegistry>>,
    pub source: Arc<dyn crate::workbench_refresh::MountSource>,
    /// 偏好目录（`~/.legion`）—— hook 每 turn 现读 attach TTL（#1135）。
    ///
    /// ⚠️ 这里放**目录**而不是读好的值：装配发生在 `create` 时，而用户改设置
    /// 发生在之后。存目录 = 「每次问一遍」，存值 = 「装配那一刻的快照」，
    /// 后者会让设置页改成「必须重启」。
    ///
    /// `None` = 没装（测试路径 / 壳漏装）⇒ 永久不摘。
    pub prefs_root: Option<std::path::PathBuf>,
}

/// 装配一个 agent 需要的**全部原料**。
///
/// # 为什么收成一个结构（issue #222 第 1 步）
///
/// 2026-11-07 之前这里是 **10 个位置参数**：
///
/// ```text
/// llm, system_prompt, memory, delta, events, agent,
/// chat_log, sensing, workbenches, workbench_refresh
/// ```
///
/// ## 病不在「多」，在**每加一个能力就摊平一个新参数**
///
/// 10 个里有 6 个（`memory` / `chat_log` / `sensing` / `workbenches` /
/// `workbench_refresh` / `agent`）**本来就已经各自封装成结构了** ——
/// 但签名又把它们摊开。
///
/// ⇒ 于是下一个能力（memory 工具要访问 `GnmMemory`）还要再摊一次。
///    `legion_toolset(scope, workbenches)` 那边也一样，是同一条病。
///
/// ⭐ **判据：加一个能力，不该改函数签名。**
///
/// ## `delta` 为什么不在里面
///
/// 它是「流式输出口」，只有 streaming 路径有。放进来就得是 `Option`，
/// 而「streaming 必须给 delta」这件事**在类型上就表达不出来了**。
///
/// ⇒ 留在 `assemble_streaming_with_refresh(opts, delta)` 的第二个参数。
///    非流式路径（`assemble_agent_with_refresh(opts)`）根本不认识它。
///
/// ## `agent` 为什么是值不是引用
///
/// 引用会让整个结构带生命周期参数，而调用点全是临时借用 ——
/// 传进来的代价比 `Clone` 一份大得多（`AgentIdentity` 是三个 `String`/`PathBuf`）。
pub struct AssembleOpts {
    /// 对话用的 client（`LlmRole::Chat`，见 [`LlmRole`] 为什么和提炼分开）
    pub llm: Arc<dyn LlmClient>,
    /// 系统提示词
    pub system_prompt: String,
    /// 记忆本体（`AgentRuntime` 也要它做后台维护 —— 三处引用**同一份**）
    pub memory: Arc<GnmMemory>,
    /// ⭐ **记忆的只读视图** —— `Some` 才装记忆三件套（`None` = 不装）。
    ///
    /// ⚠️ 跟 `memory` 是**两个字段而不是一个**：`memory` 是本体（有写能力），
    /// `view` 是给工具用的收窄面。混成一个就等于把写能力交给 agent。
    ///
    /// ⚠️ 为什么不是从 `memory` 现场推导：`GnmMemory` **故意不暴露 store**
    /// （它只有 `view() -> &dyn MemoryQuery`，借用、且没有 `search`）。
    /// ⇒ 只能从 [`open_memory_full`] 那里一起带出来。
    pub memory_view: Option<crate::memory_view::LegionMemoryView>,
    /// 事件出口（工具审计 / 工具卡片都靠它）
    ///
    /// ⚠️ 不想收事件就传 `NullSink`，但**必须显式** ——
    /// 这条参数是 2026-10-27 补的，之前漏装导致工具审计静默失效。
    pub events: Arc<dyn ides_core::event::EventSink>,
    /// ⭐ **这个 agent 是谁** —— `id` / `home` / `workspace` 打包
    ///
    /// ⚠️ 之前是 `workspace: PathBuf`，于是 `home` 到不了、
    /// `agent_id` 只好塞进 `ChatLogTarget` 再借出来。
    /// **身份跟落盘是两件事** —— 不落盘的 agent 还是那个 agent。
    pub agent: legion_core::domain::AgentIdentity,
    /// 聊天记录落盘目标（`None` = 不落盘，测试用）
    pub chat_log: Option<ChatLogTarget>,
    /// 「用户在看谁」的注入目标（`None` = 不装 session-focus）
    pub sensing: Option<SensingTarget>,
    /// 这个 agent 的工作台（`None` = 没挂任何工作台）
    ///
    /// ⚠️ 为什么是 `Option<WorkbenchBinding>` 而不是 `Vec<WorkbenchMount>`：
    /// caller（怎么够到）跟 mounts（有哪些）是同一个决定的两半。
    pub workbenches: Option<crate::workbench_tool::WorkbenchBinding>,
    /// turn 开始刷新 MCP toolset 的原料（`None` = 不刷新）
    pub workbench_refresh: Option<RefreshSpec>,
    /// ⭐ **联网搜索的开关原料**（#855）—— `None` = 这个环境不装它。
    ///
    /// ⚠️ 跟 `workbench_refresh` 是**两件独立的事**：那个管 MCP 工具的热拔插，
    /// 这个管「付费搜索工具有没有打开」。分开装是因为它们的开关不同源
    /// （MCP 看注册表，这个看用户那个 toggle）。
    pub websearch: Option<PaidCapabilitySpec>,

    /// ⭐ **专业数据集的开关原料**（#867）—— `None` = 这个环境不装它。
    ///
    /// ⚠️ 跟 `websearch` **是两个独立字段，而不是一个**：一个环境可能接了联网
    /// 却没接调研（数据授权还没谈、dgc 侧还没部署）。
    /// 合成一个的代价是「要么都有、要么都没有」—— 那就把两个单独立项的
    /// 上线节奏绑在了一起。
    ///
    /// 两者形状完全一样（只有 `data_root`），所以共用一个 spec 类型。
    pub datapro: Option<PaidCapabilitySpec>,

    /// ⭐ **媒体三件套的开关原料**（#1490）—— `None` = 这个环境不装 ASR / TTS / OCR。
    ///
    /// ⚠️ 跟 `websearch` / `datapro` 一样是**独立字段**，因为它们上线节奏不同
    /// （媒体三件套得先等 dgc 侧上生产 —— 那是 2026-12-12 才发生的事）。
    ///
    /// ⚠️ 一个 spec 管**三个**工具（一个开关；原来还有三个各自的单轮计数器，
    /// 2026-12-28 已按煊拍板取消）—— 见 `media_common::MediaRuntime`。
    pub media: Option<PaidCapabilitySpec>,

    /// ⭐ **界面那边的展示口**（2026-11-23）—— `None` = 这个环境没界面。
    ///
    /// ⚠️ 为什么要过装配层、而不是让工具自己开窗口：
    /// 工具在 ides 里跑，**不知道宿主是 Tauri / 命令行 / 测试**。
    /// core 只把结果说清（`ShowMode::Embedded`），"真让用户看见"是这个 trait 的事。
    pub docs: Option<Arc<dyn legion_core::document::DocPresenter>>,

    /// ⭐ **todo 改完怎么告诉界面**（2026-12-03 阶段三）—— `None` = 这个环境没界面。
    ///
    /// 跟 `docs` 同一条判据：工具在 ides 里跑、拿不到 `AppHandle`，
    /// 而「改完告知一声」是宿主的事。
    pub todo_notify: Option<Arc<dyn crate::todo_tool::TodoNotifier>>,

    /// ⭐ **闹钟改完怎么告诉界面**（2026-12-08）—— `None` = 这个环境没界面。
    ///
    /// 跟 `todo_notify` 同一条判据：工具在 ides 里跑、拿不到 `AppHandle`。
    /// ⚠️ 不装的话**工具照旧写库、照旧报成功**，只是用户开着的闹钟面板不动 ——
    /// 而闹钟面板是按天铺的网格，少一行不会被当场发现。
    pub schedule_notify: Option<Arc<dyn crate::schedule_tool::ScheduleNotifier>>,

    /// ⭐ **MCP 装/卸后通知界面刷启动台**（#1691）—— `None` = 这个环境没界面。
    ///
    /// 跟 `todo_notify` 同一条判据：工具在 ides 里跑、拿不到 `AppHandle`。
    /// 不装的话 `legion_mcp install/remove` 照旧成功、配置照旧落盘，
    /// 只是用户开着的右栏启动台不出现新入口。
    pub mcp_notify: Option<Arc<dyn crate::mcp_manager_tool::McpChangedNotifier>>,

    /// ⭐ **agent 开浏览器后通知界面开投屏口**（A 方案）—— `None` = 这个环境没界面。
    ///
    /// 跟 `todo_notify` 同一条判据：工具在 ides 里跑、拿不到 `AppHandle`。
    /// 不装的话浏览器照开、agent 照旧成功，只是右栏不会自动亮出投屏。
    pub browser_notify: Option<Arc<dyn crate::browser_tool_ex::BrowserOpenNotifier>>,

    /// ⭐ **agent 管理**（2026-12-07）—— `None` = 这个环境不装 `legion_agent_*` 四条。
    ///
    /// ⚠️ 为什么它跟 `todo_notify` 一样走装配层而不是让工具自己想办法：
    /// 工具在 ides 里跑，够不到壳的路由表 / `org.toml` 收尾 / 界面事件；
    /// 而 `legion-core` 不碰 tauri ⇒ 只能由壳实现 [`legion_core::ports::AgentAdmin`] 再递进来。
    /// 「谁能管伙伴」这个决定就在**给不给它**（结构上够不到，同 D8 的隔离判据）。
    pub agent_admin: Option<Arc<dyn legion_core::ports::AgentAdmin>>,

    /// ⭐ **git 提交签名用的邮箱**（`AgentProfile::git_email`）。
    ///
    /// ## 为什么它是 `AssembleOpts` 的字段，而不是塞进 `agent`（`AgentIdentity`）
    ///
    /// `AgentIdentity` 自己写着一条边界：「**只放身份，别放配置**」，
    /// 判据是「换掉它 = 换人吗？」。换掉邮箱不换人 —— 所以它跟
    /// `personality` / `workbenches` 归一类，**不**跟 `id`/`home` 归一类。
    ///
    /// ## ⚠️ 它必须走装配层，不能由 `BashTool` 自己去读
    ///
    /// 工具在 `Tool::call()` 里拿不到任何 turn 上下文，更拿不到 profile 文件。
    /// 让工具自己去读 `legion.toml` 等于：每个工具一份解析逻辑 + 一次磁盘 IO
    /// + 一条全新的「身份从哪来」的路径。**身份只有一个来源。**
    ///
    /// `None` = 没配过 ⇒ `bash` 注入回落 `{agent}@legion.local`（老行为）。
    pub git_email: Option<String>,

    /// ⭐ **凭据库里的用户名**（`AgentProfile::git_username`，#848）—— 凭据拿谁的。
    ///
    /// 跟 `git_email` 是**两个独立事实**：`pax` 的邮箱是 `tckm_paxc@…`，
    /// 凭据用户名是 `tckm.paxc`（下划线 vs 点）。推不出来。
    ///
    /// ⚠️ 不是 Gitea 登录名 —— 它是凭据库的查找键，填错静默借人。
    pub git_username: Option<String>,

    /// ⭐ **凭据匹配用的 URL 基**（`AgentProfile::git_remote_base`，#848）。
    ///
    /// 形如 `http://192.168.0.16:3000`，必须是 **insteadOf 改写之后**的。
    pub git_remote_base: Option<String>,
}

/// **一个付费能力的装配原料**（#855 联网 / #867 调研）—— 两者形状同构。
///
/// ## 为什么只有 `data_root` 一个字段
///
/// 开关状态**不在装配时读** —— 它每次 turn 现读（用户可能刚点了 toggle）。
/// 这里只告诉 hook「去哪儿读」，不告诉它「读到什么」。
///
/// ⚠️ **不自己 `Roots::detect()`**：那样测试会读到真实的 `~/.legion`
/// （#319 那类「隔离失灵」）。装配点传进来，测试传临时目录。
///
/// ⚠️ **#867 改的名字**：原来叫 `WebSearchSpec`。加第二个能力时把名字改对了 ——
/// 叫 `WebSearchSpec` 而让 `datapro` 字段用它，下一次读代码的人会以为
/// 「调研的配置是从联网那边借的」（事实上这两份是各自独立的）。
pub struct PaidCapabilitySpec {
    /// 数据根（`~/.legion`）—— `preferences.json` 和 datapro 的落盘目录都在这儿。
    pub data_root: std::path::PathBuf,
}

pub struct Assembled {
    /// 已装好记忆 hook 的 agent
    pub agent: Arc<Agent>,
    /// 记忆本体（`AgentRuntime` 要它做后台维护）
    pub memory: Arc<GnmMemory>,
    /// ⭐ **toolset 句柄** —— 跟 agent 内部用的是**同一张表**（`Arc<RwLock<..>>`）。
    ///
    /// ## 为什么要带出来
    ///
    /// 之前造完直接 `with_tools(...)` 送进去，**外面拿不到引用** ⇒
    /// agent 建好之后，工具集**再也改不了**（只能重建 agent）。
    ///
    /// 而 MCP 热拔插必须在运行时改它（见 `workbench_refresh`）。
    ///
    /// ⇒ `ToolSet` 是 `Clone` 且内部共享，留下这一份就等于拿到了改造权。
    pub toolset: ToolSet,
    /// ⭐ **这个 agent 的域信息**（含 `agent_id`）—— 装配产物要能回答「我是谁」。
    ///
    /// ## 为什么要带出来（issue #222 第 1 步）
    ///
    /// 之前身份只能从 `ChatLogTarget` 借，装配产物**没有任何地方能问「我是谁」**：
    /// 工具层的 `Tool::call()` 拿不到上下文，`Arc<dyn Tool>` 又 downcast 不了。
    ///
    /// ⇒ 身份有没有真的接上，**只能靠读代码相信**。这正是 #222 那五个 bug 的形状
    /// （「现成的正确函数存在，但只装了一条路径」—— 漏装的那条没人发现）。
    ///
    /// 带出来之后，测试可以直接断言 `assembled.scope.agent_id()`。
    pub scope: crate::scope::LegionScope,
    /// ⭐ **本轮起点**的采集器（`turn_origin.rs`）—— 与工具集、两个 hook 同一个 `Arc`。
    ///
    /// ## 为什么要带出来
    ///
    /// 它的第二个写入方在**终点**：泵投递时要 `mark_wake`（`HostDeliverer::submit`
    /// 手里正好有 `DeliveryPack`）。host 拿到 `Assembled` 后必须把同一个 `Arc`
    /// 存进 `Entry`，否则就是「hook 写一个槽、泵写另一个槽」—— 永远对不上，而且**不报错**。
    pub turn_origin: Arc<crate::turn_origin::TurnOriginRuntime>,
}

/// 打开（或新建）一个 agent 的记忆库。
///
/// 做三件事，**顺序不能换**：
/// 1. 确保父目录存在（redb 不会替你建目录）
/// 2. `RedbStore::open` —— 真正的磁盘句柄
/// 3. `GnmMemory::with_entity_personas` —— 装上 `GraphCanon`（人物关系投影）
///
/// # ⚠️ `llm` 必须是**提炼专用**的那个 client
///
/// 它只被 gnm 拿去做 REM/SELF 提炼（经 `ChatAdapter`），**不参与对话**。
/// ⇒ 调用方要传 [`LlmRole::Refine`] 造出来的那个（effort 锁 `low`）。
///
/// 传错成对话 client 的后果：**提炼跟着对话的 effort 走** ——
/// 用户把对话调成 `high`，提炼也跟着 `high`，于是「慢 + 写小作文 + 卡代谢队列」。
/// 这不是性能问题，是 `hermes-rs-ides` 有过完整事故记录的那类毛病。
/// 打开记忆库的产物 —— **同一个 store，两个消费者**。
///
/// | 字段 | 给谁 | 能写吗 |
/// |---|---|---|
/// | [`Self::memory`] | agent 本体（`Agent` / `AgentRuntime`） | ✅ 要 `record_turn` 落盘 |
/// | [`Self::view`] | 记忆工具（`recall` / `read` / `status`） | ❌ 只读 |
///
/// ⚠️ 两者**必须指向同一个 store** —— 分成两份库会导致
/// 「agent 写了，工具读不到」或者反过来。这就是为什么它俩在同一处产生。
pub struct OpenedMemory {
    /// 记忆本体（三处引用同一份：agent / runtime / 工具视图背后的 store）
    pub memory: Arc<GnmMemory>,
    /// 只读视图（给记忆工具用）
    pub view: crate::memory_view::LegionMemoryView,
}

pub fn open_memory(db_path: impl AsRef<Path>, llm: Arc<dyn LlmClient>) -> Result<Arc<GnmMemory>> {
    // ⚠️ 这是 [`open_memory_full`] 的**薄包装** —— 不是第二条实现。
    //    两者走的是同一段代码，区别只在「要不要把只读视图带出来」。
    //    ⇒ 不构成「两条装配路径可能漏一条」（那是 #222 在治的病）。
    Ok(open_memory_full(db_path, llm)?.memory)
}

/// 打开记忆库，**把只读视图一起带出来**（生产路径用这个）。
///
/// # 为什么要带 view
///
/// 记忆工具（`recall_memory` / `read_memory` / `memory_status`）要一个
/// [`LegionMemoryView`] 才能查库。而 `GnmMemory` **不向外暴露 `store`**
/// （它只有 `view() -> &dyn MemoryQuery`，那是借用、且没有 `search`）。
///
/// ⇒ 唯一能同时拿到「`GnmMemory`（给 agent 用）」和「`store`（给工具用）」的地方
/// 就是这里 —— 因为这儿的 `store` 本来就在手上（`with_entity_personas` 要吃它）。
///
/// ⚠️ 所以别把这一步挪到别处去“补”。挪了就得从 `GnmMemory` 里抠 `store`，
///    而它**故意**不暴露。
pub fn open_memory_full(
    db_path: impl AsRef<Path>,
    llm: Arc<dyn LlmClient>,
) -> Result<OpenedMemory> {
    let db_path = db_path.as_ref();

    // ① 父目录 —— redb 只建文件不建目录
    if let Some(parent) = db_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("建记忆库目录失败: {}", parent.display()))?;
    }

    // ② 真存储
    //
    // ⚠️ `RedbStore::open` 内部**自动做一次 maintain_disk**（purge + compact）。
    //    实测（2026-10-29，issue #131）：
    //
    //    | 场景 | 耗时 |
    //    |---|---|
    //    | **全新空库**首开（0 条数据） | 177ms |
    //    | 同一空库再开（热） | 45ms |
    //    | 空库 maintain | 212ms |
    //    | t1 真库（21MB 表观、热） | 75ms |
    //
    //    ⇒ **成本与数据量无关**（空库比真库还慢），是 redb 的冷启动地板价。
    //    ⇒ 优化不了，只能**挪出用户的关键路径** —— 所以有了启动时预创建
    //      （`agent_cmds::agent_prewarm`）。
    //
    //    ⚠️ 这 130-350ms 原本落在**用户点发送**那一刻（「用到才建 agent」），
    //       这是「第一句话卡 1 秒」的根因。
    let store = RedbStore::open(db_path).map_err(|e| {
        // ⚠️ **打底层错误链**（`{:#}`），不是只打 context ——
        //    「打开记忆库失败: /path/to/x.redb」这种日志答不了「为什么失败」。
        //    而**文件锁冲突**（另一个 legion 实例还开着）是最常见的真实原因，
        //    2026-10-29 实测踩过：旧 dev 进程没杀干净，四个 agent 全部 create 失败，
        //    日志里只有路径、没有原因，查了一阵。
        //
        //    判据同 §5.5：**用户报 bug 时这条日志能帮我定位吗？不能就别打。**
        eprintln!(
            "[legion] 打开记忆库失败: {} —— 底层原因: {e:#}",
            db_path.display()
        );
        anyhow::anyhow!("打开记忆库失败: {} —— {e:#}", db_path.display())
    })?;

    // ③ 记忆本体（store 与 chat 都是注入，GnmMemory 不认识路径也不认识具体 LLM）
    //
    // ⚠️ `store.clone()` 是关键：`with_entity_personas` 要 `Arc<dyn Store>`，
    //    而记忆工具也要一份（收窄成只读视图）。**同一个 store，两个消费者** ——
    //    不是两份库（那会导致一边写一边读不到）。
    let store = Arc::new(store) as Arc<dyn ides_core::gnm::Store>;
    let view = crate::memory_view::LegionMemoryView::new(store.clone());
    let memory = GnmMemory::with_entity_personas(store, Arc::new(ChatAdapter(llm)));

    Ok(OpenedMemory {
        memory: Arc::new(memory),
        view,
    })
}

/// 同上，但用**内存存储**（不落盘）。
///
/// # 什么时候用它
///
/// **验装配链 ≠ 验落盘**，是两件事：
///
/// | 你要验的 | 用哪个 |
/// |---|---|
/// | 类型接得上、hook 装得进、召回语义对不对 | ⭐ 这个（快、无磁盘残留、无需清理） |
/// | 重启后记忆还在不在 | [`open_memory`]（必须真 redb） |
///
/// ⚠️ 别用它去验「落盘」—— 内存存储**永远不会写文件**，
/// 那种测试会假装通过，而实际什么都没落。
/// （这就是「测量工具不对」的典型：用错了尺子，量出来还是个数。）
pub fn open_memory_in_ram(llm: Arc<dyn LlmClient>) -> Arc<GnmMemory> {
    open_memory_in_ram_full(llm).memory
}

/// 同上，但**把只读视图一起带出来**（测试里要验记忆工具时用这个）。
pub fn open_memory_in_ram_full(llm: Arc<dyn LlmClient>) -> OpenedMemory {
    let store = Arc::new(ides_core::gnm::InMemoryStore::new()) as Arc<dyn ides_core::gnm::Store>;
    let view = crate::memory_view::LegionMemoryView::new(store.clone());
    let memory = GnmMemory::with_entity_personas(store, Arc::new(ChatAdapter(llm)));
    OpenedMemory {
        memory: Arc::new(memory),
        view,
    }
}

/// 组装一个带记忆、**带流式**的 agent。
///
/// # 跟 [`assemble_agent`] 的区别
///
/// | | `assemble_agent` | 这个 |
/// |---|---|---|
/// | 记忆 | ✅ | ✅ |
/// | 逐字增量（`DeltaSink`） | ❌ | ✅ |
/// | 工具事件（`EventSink`） | ❌ | ✅ |
/// | 用在哪 | 测试 / 不需要流式的场景 | **真 host**（UI 要看着字往外冒） |
///
/// ## ⚠️ 为什么 sink 在这里装，而不是 host 里自己 `Agent::new`
///
/// 因为「一个 agent 由哪几件东西组成」是**装配层的事**，不是适配层的事。
/// 让 host 自己拼，等于同一条装配链有两份写法，迟早漂移。
///
/// ⚠️ **`llm` 必须和 `open_memory` 拿到的是同一个 Arc** ——
/// 建两个 client 会变成两条独立连接池，将来记账会发现「有两个地方在花钱」。
/// 老接口 —— **不装工作台、不装 MCP 刷新 hook**。
///
/// 语义：`workbenches` / `workbench_refresh` **强制为 `None`** ——
/// 即使调用方在 `opts` 里塞了也会被丢掉（这个函数就是那个意思）。
///
/// ⇒ 生产路径用 [`assemble_streaming_with_refresh`]，其余用这个。
pub fn assemble_streaming(
    opts: AssembleOpts,
    delta: Arc<dyn ides_core::agent::ScopedDeltaSink>,
) -> Assembled {
    assemble_streaming_with_refresh(
        AssembleOpts {
            workbenches: None,
            workbench_refresh: None,
            ..opts
        },
        delta,
    )
}

/// 生产路径：带流式 + 带 MCP 刷新 hook。
///
/// 参数收成 `(opts, delta)` 两个（issue #222 第 1 步，2026-11-07）——
/// 之前是 10 个位置参数，每加一个能力就摊平一个新参数。
///
/// ⭐ **判据：加一个能力，不该改函数签名。**
/// 下一个能力（memory 工具要访问 `GnmMemory`）应该加进 `AssembleOpts` 的字段，
/// 而不是回到这里再摊一个参数。
pub fn assemble_streaming_with_refresh(
    opts: AssembleOpts,
    delta: Arc<dyn ides_core::agent::ScopedDeltaSink>,
) -> Assembled {
    let AssembleOpts {
        llm,
        system_prompt,
        memory,
        events,
        agent,
        chat_log,
        sensing,
        workbenches,
        workbench_refresh,
        websearch,
        datapro,
        media,
        memory_view,
        docs,
        todo_notify,
        schedule_notify,
        mcp_notify,
        browser_notify,
        agent_admin,
        git_email,
        git_username,
        git_remote_base,
    } = opts;
    // ⭐ **先造 toolset 并留一份句柄**（2026-11-02）。
    //
    // ⚠️ 之前是「造完直接送进 agent，外面不留引用」⇒ 建好之后再也改不了。
    //    而 MCP 热拔插必须在 turn 开始时 add/remove（见 `workbench_refresh`）。
    //
    // `ToolSet` 内部是 `Arc<RwLock<HashMap>>` 且 `Clone` 共享
    // ⇒ 传 clone 进去、自己留另一份，两边指向同一张表。
    //
    // ⭐ **身份**（issue #223）：`legion_browser` 要按 agent 分 profile，
    //    而 `Tool::call()` 拿不到任何 turn 上下文 ⇒ 必须在**构造时**绑死
    //    （`scope.agent_id()` 是它唯一能问「我是谁」的地方）。
    //
    // ⭐ **身份从参数直接进来**（issue #222 第 1 步，2026-11-06）
    //
    // ⚠️ 之前是 `match chat_log { Some(t) => scope.with_agent(t.agent_id), None => scope }`
    //    —— 身份**住在落盘结构里**，所以 `chat_log == None` 时整个装配不知道「我是谁」。
    //
    //    那不只是「绕」，它**语义上就是错的**：身份跟落盘是两件事。
    //    一个 agent 就算不落盘（库起不来 / 测试 / 探针），它还是那个 agent。
    //
    //    ⇒ 现在 `agent.id` 永远拿得到，browser profile 不会再因为
    //      「DB 起不来」而静默退回 guest 模式。
    let scope = crate::scope::LegionScope::bare(agent.workspace.clone())
        .audit(
            chat_log
                .as_ref()
                .map(|t| crate::scope::AuditTarget::new(t.db.clone(), t.agent_id.clone())),
        )
        .with_agent(agent.id.clone());
    // ⭐⭐ **git 提交签名邮箱**（`legion.toml` 的 `git_email`）。
    //
    // ⚠️ 跟 `agent.id` **不是同一个值**：`pax` ↔
    //    `tckm_paxc@tachikoma-homebase.tailb3b369.ts.net`。
    //    不要从 id 推 —— 推出来的地址在 Gitea 上没有账号认领，
    //    提交会静默显示为**未关联**（无头像、不计贡献图）。
    //
    // ⚠️ 没配过（`None`）就不调 —— 让 `BashTool` 回落成老行为
    //    `{agent}@legion.local`。不在这里编默认值。
    let scope = match git_email.clone() {
        Some(e) => scope.with_git_email(e),
        None => scope,
    };
    // ⭐⭐ **凭据归属**（#848）—— `git_username` 决定拿谁的，
    //    `git_remote_base` 决定往哪个 host 段里写。
    //
    // ⚠️ 两个值都只能从 `legion.toml` 读，这里**不能编**：
    //    `pax` ↔ `tckm.paxc` 是下划线 vs 点的差别，
    //    host 还得是 `insteadOf` 改写之后的（写域名完全不生效）。
    let scope = match git_username.clone() {
        Some(u) => scope.with_git_username(u),
        None => scope,
    };
    let scope = match git_remote_base.clone() {
        Some(b) => scope.with_git_remote_base(b),
        None => scope,
    };
    // ⭐ 工具集的构造依赖打包（issue #222 第 1 步）：
    //   加能力 = 加字段，**不改函数签名**（下一站是 memory 工具）。
    let mut deps = crate::tools::ToolDeps::new(scope.clone());
    if let Some(binding) = workbenches {
        deps = deps.with_workbenches(binding);
    }
    // ⭐ 接了记忆就装记忆三件套（`None` 不装 —— 装了会是个只会说「库是空的」的空壳）
    if let Some(view) = memory_view {
        deps = deps.with_memory(view);
    }
    // ⭐ 联网搜索（#855）—— **两份共用同一个 `Arc`**：
    //    ① `ToolDeps` 里的执行体
    //    ② 下面装进 agent 的 hook（turn 边界按开关 add/remove）
    //    （单轮计数 2026-12-28 已按煊拍板取消 —— 这个 runtime 只剩身份 + 数据根）
    //
    // ⚠️ `agent.id` 在这里传进去，是**绑身份**（永不变），不是读开关。
    //    开关的值由 `enabled()` 每轮现读（用户的 toggle 随时会变）。
    //    这两件事分开，是为了让「切换 agent」和「切换开关」互不干扰。
    //
    // ⚠️ **身份链路上没有断点**（cet 2026-11-22 让我核的）：
    //    `AgentSpec.identity` --(host.rs:1250)--> `AssembleOpts.agent`
    //    --(这里)--> `agent.id`。它是**本函数的参数**，一路直接进来，
    //    中间不经过任何落盘结构（#222 之后不再从 `ChatLogTarget` 借）。
    //    而且它和下面 `scope` 的 agent 是**同一个来源、同一行**
    //    （`.with_agent(agent.id.clone())`）⇒ 换成从这里取不会引入不一致。
    let websearch_runtime = websearch.map(|spec| {
        std::sync::Arc::new(crate::websearch_tool::WebSearchRuntime::new(
            spec.data_root,
            Some(agent.id.clone()),
        ))
    });
    if let Some(rt) = &websearch_runtime {
        deps = deps.with_websearch(std::sync::Arc::clone(rt));
    }
    // ⭐ 专业数据集（#867）—— 跟上面**平行**，不是复用。
    //
    // ⚠️ 这个 `Arc<Runtime>` 必须与 `CapabilitySyncHook` 持的是**同一个**：
    //    hook 清的是这里的计数器，执行体读的也是这里的。传两份就等于
    //    「hook 清零了一个计数器，执行体数的是另一个」——两边的额度就永远对不上。
    let datapro_runtime = datapro.map(|spec| {
        std::sync::Arc::new(crate::datapro_tool::DataproRuntime::new(
            spec.data_root,
            Some(agent.id.clone()),
        ))
    });
    if let Some(rt) = &datapro_runtime {
        deps = deps.with_datapro(std::sync::Arc::clone(rt));
    }
    // ⭐ 媒体三件套（#1490）—— 三个工具共一个 runtime（一个开关、三个计数器）。
    //
    // ⚠️ 同样：这个 `Arc` 必须与 `CapabilitySyncHook` 持的是**同一个**，
    //    否则 hook 清的是另一个计数器（“上一轮用完了 3 次，这一轮一次都合不了”）。
    let media_runtime = media.map(|spec| {
        std::sync::Arc::new(crate::media_common::MediaRuntime::new(
            spec.data_root,
            Some(agent.id.clone()),
        ))
    });
    if let Some(rt) = &media_runtime {
        deps = deps.with_media(std::sync::Arc::clone(rt));
    }
    // ⭐ 界面展示口（2026-11-23）—— HTML 报告直接开在右栏。
    //    不装的话工具会如实返回「这个环境没界面」，不是静默失败。
    if let Some(p) = docs.clone() {
        deps = deps.with_docs(p);
    }
    // ⭐ todo 改完通知界面（2026-12-03 阶段三）。
    //    ⚠️ 不装的话**工具照旧写库、照旧报成功**，只是用户看不见 ——
    //    比“工具坏了”难查得多（没报错、数据也真进去了）。
    if let Some(n) = todo_notify.clone() {
        deps = deps.with_todo_notify(n);
    }
    // ⭐ 闹钟改完通知界面（2026-12-08）—— 同一条判据、同一个缺口。
    if let Some(n) = schedule_notify.clone() {
        deps = deps.with_schedule_notify(n);
    }
    // ⭐ MCP 清单变更通知界面（#1691）—— 同一条判据、同一个缺口。
    if let Some(n) = mcp_notify.clone() {
        deps = deps.with_mcp_notify(n);
    }
    // ⭐ agent 开浏览器后让界面开投屏口（A 方案）—— 同一条判据。
    if let Some(n) = browser_notify.clone() {
        deps = deps.with_browser_notify(n);
    }
    // ⭐ agent 管理（2026-12-07）—— 不装的话 agent 的工具面里**压根没有**那四条
    //    （不是「有但调不通」：后者会让它一直试）。
    if let Some(admin) = agent_admin.clone() {
        deps = deps.with_agent_admin(admin);
    }
    // ⭐ **本轮起点**（`turn_origin.rs`）—— 跟 `websearch` / `datapro` 同一条纪律：
    //    **工具集与两个 hook 必须是同一个 `Arc`**。
    //
    // ⚠️ 不跟任何开关走（没有「关掉」的说法）：它是采集，不是能力。
    //    没接上时的语义是 `null`（不知道），不是「人起的」—— 工具那边自己说清。
    let turn_origin = std::sync::Arc::new(crate::turn_origin::TurnOriginRuntime::new());
    deps = deps.with_turn_origin(std::sync::Arc::clone(&turn_origin));
    let toolset = crate::tools::legion_toolset(deps);

    let agent = install_chat_log(
        Agent::new(llm, system_prompt)
            .with_memory(memory.clone())
            // ⭐ `with_scoped_delta_sink`（不是 `with_delta_sink`）：
            //   老接口只给文本，拿不到 turn_id/iter ⇒ 想标对就只能**再记一次状态**。
            //   新接口直接给 `(turn_id, iter, text)`，不用猜。
            .with_scoped_delta_sink(delta)
            .with_event_sink(events)
            // ⭐ 平台工具集（见函数开头造的 `toolset`）
            .with_tools(toolset.clone()),
        chat_log,
    );
    // ⚠️ 感知 hook **也必须两条路径都装**（跟 tools / chat_log 同一个教训：
    //    「用哪条路径建 agent 悄悄决定它有什么能力」）。
    let agent = install_sensing(agent, sensing);

    // ⭐ 装 turn 开始刷新的 hook（必须在 `Arc::new` 之前 —— 之后装不上了）
    //
    // ⚠️ 它持有 `toolset` 的 clone（同一张表），在 `Stage::TurnStart` 按注册表重装。
    //    为什么必须是 turn 边界、为什么不能实时改：见 `workbench_refresh` 文件头。
    let agent = install_workbench_refresh(agent, workbench_refresh, &toolset);

    // ⭐ 付费能力的对齐 hook（#855 联网 / #867 调研）—— **两条装配路径都装**
    //
    // ⚠️ 跟上面同一个教训：只装一条会让「用哪条路径建的 agent」悄悄决定它能不能用付费工具。
    //    必须在 `Arc::new(agent)` 之前装。
    //
    // ⚠️ **一个 hook 管两个能力**（不是两个 hook）—— 理由在 `capability_sync.rs` 文件头：
    //    两个 hook 各改一次表 = 同一个 turn 里两次改表，中间那张半成品的表会被
    //    同 Stage 的其他 hook 看到。
    let agent = install_capability_sync(
        agent,
        websearch_runtime,
        datapro_runtime,
        media_runtime,
        &toolset,
    );

    // ⭐ 本轮起点（`turn_origin.rs`）—— **两条装配路径都装**。
    //
    // ⚠️ 只装一条的后果不报错：用那条路径建的 agent，`send_msg` 读到的永远是
    //    `null`（「不知道」）—— 症状跟「这个功能没开工」一样。
    let agent = install_turn_origin(agent, std::sync::Arc::clone(&turn_origin));

    Assembled {
        agent: Arc::new(agent),
        memory,
        toolset,
        scope,
        turn_origin,
    }
}

/// 聊天记录落盘的目标。
///
/// ⚠️ `agent_id` 必须**构造时**带上 —— `Hook::apply` 拿不到 agent 身份
/// （`TurnCtx` 只有 turn_id）。
pub struct ChatLogTarget {
    pub db: Arc<legion_core::db::Db>,
    pub agent_id: String,
    /// **本次运行**的标识（应用启动时生成一次）。
    ///
    /// ⚠️⚠️ 不是可选项（2026-10-27 真 bug）：
    /// 上游 `turn_id` 是**实例内自增**，重启后从 1 重来。而 `chat_turn.id`
    /// 是 `{agent}#{turn_id}` ⇒ 会和上次运行的记录撞主键 ⇒ 幂等逻辑
    /// 把新一轮当成「存过了」**静默丢弃**。
    ///
    /// ⇒ id 必须带 run_id 才全局唯一：`{agent}#{run_id}#{turn_id}`。
    ///
    /// ⚠️ 聊天记录（`ChatLogHook`）和工具审计（`ToolAuditSink`）**必须用同一个**，
    /// 否则 `chat_tool_call.turn_id` 关联不上 `chat_turn.id`。
    pub run_id: String,
}

/// 把聊天记录 hook 装到 agent 上（`None` ⇒ 原样返回）。
///
/// ## ⚠️ 为什么是**两个** hook
///
/// 需要「这一轮什么时候开始的」，只能在 `Stage::TurnStart` 记。
/// 而 `Hook::stage()` 一次只返回一个值 ⇒ 注册两个实例，靠 `stage` 区分。
///
/// ⚠️ 两人的 `name()` 不同（`chat-log-start` / `chat-log-end`）——
/// `Hooks::add` 是**按名字覆盖**的，同名会静默互相顶掉，
/// 于是「开始时间」永远记不到而且**不报错**。
/// `tests/chat_log_hook.rs` 有哨兵测试守这条。
fn install_chat_log(agent: Agent, target: Option<ChatLogTarget>) -> Agent {
    let Some(t) = target else { return agent };
    let (start, end) = super::chat_log_hook::ChatLogHook::pair(t.db, t.agent_id, t.run_id);

    // ⚠️⚠️ `Hooks::add` 返回 `Option<被顶掉的那个>`：**`None` = 装成功了**。
    //    反直觉，我第一次写就把语义写反了（`.expect()` 直接 panic）。
    //    既然它返回的是「被替换的旧 hook」，正好拿来做一次断言：
    //    **顶掉了东西就是 bug**（说明名字撞了，比如两个都叫 chat-log）。
    for hook in [Arc::new(start) as Arc<dyn ides_core::Hook>, Arc::new(end)] {
        let hooked = hook.name().to_string();
        if let Some(old) = agent.hooks().add(hook) {
            panic!(
                "装聊天记录 hook 时顶掉了同名的旧 hook（名字 = {hooked:?}，旧的是 {:?}）—— \
                 两个 hook 名字撞了。这会静默丢功能，必须在名字上区分开。",
                old.name()
            );
        }
    }
    agent
}

/// 「用户在看谁」的注入目标（issue #145 §9.2）。
///
/// ## 为什么它跟 [`ChatLogTarget`] 长得像
///
/// 同样的理由：**`Hook::apply` 拿不到 agent 身份**（`TurnCtx` 只有 `turn_id`），
/// 所以 `agent_id` 必须**构造时**带上。
///
/// ## ⚠️ 为什么状态源是共享的 `Arc`（不是每 agent 一份）
///
/// 「用户当前在看哪个 agent」是**平台级唯一状态** —— 所有 agent 看的是同一份。
/// 每个 agent 一份的话，t2 永远不知道 t1 被选中。
#[derive(Clone)]
pub struct SensingTarget {
    /// 这个 agent 自己的 id（用来跟 `active_agent_id` 比）
    pub agent_id: String,
    /// ⭐ 平台级共享的「用户在看谁」状态源。
    ///
    /// ⚠️ 生产由壳（IPC）写入；测试可以塞一个内存实现。
    pub active_agent: Arc<dyn legion_core::sensing::ActiveAgentSource>,

    /// ⭐ **用户在场状态源**（issue #155）—— 「用户还在电脑前吗」。
    ///
    /// ## ⚠️ 与 `active_agent` 是**两根正交的轴**
    ///
    /// | 轴 | 回答 |
    /// |---|---|
    /// | `active_agent` | 用户在我这儿，还是在别的 agent 那边 |
    /// | `user_presence` | 用户还在电脑前吗 |
    ///
    /// 四格都能发生（在我这儿+走了 / 在别处+在场 / …）。
    /// 合成一个就是拿两个自由度当一格，必然丢信息。
    ///
    /// ⚠️ **必需字段**（不是 `Option`）—— 理由：
    /// 漏传的后果是「agent 不知道用户走了」，而 HUD 看起来完全正常，
    /// 跟 `mcp_inventory`/`agent_memory` 同类。但那两个有「测试环境确实没有」
    /// 这个合法场景，这里**没有** —— `MemoryUserPresence::new()` 在任何路径都能造，
    /// 而且默认就是 `Unknown`（不注入、不骗人）。
    /// 做成必填 = 漏装在**编译期**就被抓住，比 warn 强。
    pub user_presence: Arc<dyn legion_core::sensing::UserPresenceSource>,
    /// ⭐ **MCP 清单来源**（issue #173）—— 「我身上挂了哪些 MCP、什么状态」。
    ///
    /// ## ⚠️ 为什么是 `Option`
    ///
    /// 它需要 `McpManager`（在 core）和 `McpRegistry`（在本 crate），
    /// 只有**生产路径**同时有这两样（壳里 `agent_cmds` 造）。
    /// 而测试路径（`host.create` 的替身）不起真 server ⇒ `None` 是合理的。
    ///
    /// ⚠️⚠️ **但漏传的后果要留痕**：`None` 时 agent 的 HUD 里永远没有 `mcp:` 行，
    /// 表现是「agent 不知道自己有 MCP」而**不报错**。所以
    /// `install_sensing` 里对 `None` **发 warn**（见那里）。
    ///
    /// 判据来自坑⑦（`with_mount_source` 漏调静默失效）：**能静默漏掉的东西，
    /// 要么做成必填，要么在漏掉的地方喊一声。** 这里选后者 ——
    /// 因为它确实有「测试环境没有 manager」这个合法场景。
    pub mcp_inventory: Option<Arc<dyn legion_core::sensing::McpInventorySource>>,

    /// ⭐ **同事名册**（#354）—— 「有哪些同事、各在哪个组什么角色」。
    ///
    /// `None` ⇒ HUD 里没有 `agents:` 行。
    /// ⚠️ 这**不是错误**：只有一个 agent 时本来就没有「同事」这个概念
    /// （`AgentInfoSensor` 在 `peers.len() <= 1` 时也返回空）。
    pub agent_roster: Option<Arc<dyn legion_core::sensing::AgentRoster>>,

    /// ⭐ **同事态势源**（#354）—— 「谁在忙」。
    ///
    /// `None` ⇒ HUD 里没有 `agents busy:` 行（等于所有人都闲着）。
    ///
    /// ⚠️ 跟 `agent_roster` 分开传：名册可以来自磁盘（廉价、稳定），
    /// 态势必须来自**进程内 host**（§1.1 状态一致性）。
    /// 两个来源天然不同，硬合成一个参数反而不好装配。
    pub agent_activity: Option<Arc<dyn legion_core::sensing::AgentActivitySource>>,

    /// ⭐ **等级数据源**（#528）—— 「我自己攒了多少条记忆」。
    ///
    /// `None` ⇒ HUD 里没有 `level:` 行（agent 不知道自己几级）。
    ///
    /// ## ⚠️ 为什么是 `Option`
    ///
    /// 它要 host 里那本已打开的 `memory.redb`（拿到查询面），
    /// 而测试路径（`host.create` 的替身）不一定有。
    ///
    /// ## ⚠️⚠️ 但漏传的后果要留痕
    ///
    /// 表现是「agent 不知道自己几级」而**不报错**。
    /// 判据同 `mcp_inventory`：**能静默漏掉的东西，要么做成必填，
    /// 要么在漏掉的地方喊一声。** 这里选后者（`install_sensing` 里发 warn）。
    ///
    /// ## ⚠️ 只查自己
    ///
    /// 这个源的接口（[`legion_core::sensing::AgentMemorySource`]）
    /// **故意只有单点查询**，没有「列出所有人」—— 见那里关于坑①的注释。
    pub agent_memory: Option<Arc<dyn legion_core::sensing::AgentMemorySource>>,

    /// ⭐ **skill 架子**（#765 主根 / #4 生态 / 随包内置）—— 三组根的唯一真相源。
    ///
    /// ## ⚠️ 为什么是**一个**字段，不是「主根 + 生态根」两个
    ///
    /// 以前是两个 `Option<PathBuf>`，然后在 `install_sensing` 里拼成
    /// `Vec<SkillRoot>`；而 `/` 面板（`skill_cmds::list_skills`）在另一个
    /// crate 里把同一段拼接又写了一遍。加第三个根要改两处，漏一处是静默的。
    ///
    /// ## ⚠️ 为什么不是 `Vec<SkillRoot>`
    ///
    /// 两个根**语义不同**：主根是 legion 自己的（每台机器上应该都在、
    /// 漏装要 warn），生态根是外面工具的（**不存在是常态**、不 warn）。
    /// 光看 `Vec` 分不出「没给」和「给了个空目录」，warn 判据就没了。
    /// [`legion_core::skill_shelf::SkillShelf`] 里三个槽分开存，正是为了保住这个。
    ///
    /// ## ⚠️ 漏传的后果要留痕
    ///
    /// 表现是「agent 不知道自己装了哪些工具书」而**不报错** ——
    /// 跟 `mcp_inventory` / `agent_memory` 同一类。
    /// 判据也一样：**能静默漏掉的东西，要么做成必填，要么在漏掉的地方喊一声。**
    /// ⇒ `install_sensing` 里对「没主根」发 warn。
    pub skill_shelf: Option<legion_core::skill_shelf::SkillShelf>,

    /// ⭐ **偏好文件所在目录**（#859）—— `~/.legion`（`preferences.json` 就在这层）。
    ///
    /// ## ⚠️ 为什么是目录，不是 `Arc<dyn LanguageSource>`
    ///
    /// 跟 `skills_root` 同构：同一层的「从磁盘读」已经有形状了，跟着走比发明第二个形状好。
    /// 造 source 在本 crate 里就是一行（`FsLanguageSource::new(root)`）。
    ///
    /// ## ⚠️⚠️ 但漏传的后果要留痕
    ///
    /// 表现是 HUD 里没有 `language_fallback:` 行 —— 跟 `skills_root` / `mcp_inventory`
    /// 漏传同一类，而且它们在 HUD 里长得一模一样（都只是「少一行」）。
    /// ⇒ `install_sensing` 里对 `None` 发 warn（同 skills 那句）。
    pub preferences_root: Option<std::path::PathBuf>,

    /// ⭐ **我的 todo 数据源**（2026-12-06）—— 「什么事压在我头上 / 我建了什么」。
    ///
    /// ## ⚠️ 为什么是 `Option`
    ///
    /// 它要 todo 库（`Arc<Db>`），只有生产路径（壳）持有；测试路径不起真库 ⇒ `None` 合理。
    ///
    /// ## ⚠️⚠️ 但漏传的后果要留痕
    ///
    /// 表现是「agent 不知道自己有什么活、也不被提醒流程纪律」而**不报错** ——
    /// 同 `mcp_inventory` 一类。⇒ `install_sensing` 里对 `None` 发 warn。
    pub todo_source: Option<Arc<dyn legion_core::sensing::TodoSource>>,

    /// ⭐ **我的部门白板数据源**（#1748）—— `board_charter` + `board_hint`。
    ///
    /// `None` = 测试路径 / 没接库；生产由 `host.rs` 从同一个 `Arc<Db>` 造
    /// [`crate::sensing_sources::DbBoardSource`]。
    ///
    /// ⚠️ 漏传的后果：agent 看不到本部门章程、也没白板计数提示，**而不报错**
    /// ⇒ `install_sensing` 对 `None` 发 warn。
    pub board_source: Option<Arc<dyn legion_core::sensing::BoardSource>>,

    /// ⭐ **工作台上下文快照源**（#1668）—— 「这个会话的 MCP App 报给模型什么」。
    ///
    /// 快照按 agent id 索引，sensor 只取自己那份（会话级，不是全局一份）。
    /// `None` = 测试路径没装；生产由壳在 IdesAgentHost 上装。
    pub workbench_context: Option<Arc<dyn legion_core::sensing::WorkbenchContextSource>>,
}

/// 把感知 hook 装到 agent 上（issue #145）。
///
/// ## 两档
///
/// | 传什么 | 装什么 |
/// |---|---|
/// | `sensing = None` | **默认清单**：platform / hostname / time |
/// | `sensing = Some(t)` | 默认清单 **+ `session-focus`**（用户是不是在看它） |
///
/// ⚠️ `session-focus` 需要要 `agent_id` + 状态源，所以只能在有 `SensingTarget`
/// 时装 —— 测试路径（`None`）拿不到 agent 身份。
///
/// ## ⚠️ 为什么要检查 `Hooks::add` 的返回值
///
/// 它返回的是 `Option<被顶掉的旧 hook>` —— **`None` 才表示装成功**（反直觉）。
/// 真顶掉了说明名字撞了，那是 bug（会静默丢功能）。
fn install_sensing(agent: Agent, sensing: Option<SensingTarget>) -> Agent {
    let mut sensors = super::sensing_hook::SensingHook::default_sensors();

    if let Some(t) = sensing {
        // ⭐⭐ **语言偏好**（#859）—— 插在 `skills` **之前**。
        //
        // 改设置才变（比装 skill 还稀疏）⇒ 更稳的排前面。
        // 定位按名字（不是下标），理由与排序判据见 `SensingHook::with_language`。
        match &t.preferences_root {
            Some(root) => {
                sensors = super::sensing_hook::SensingHook::with_language(
                    sensors,
                    Arc::new(legion_core::sensing::LanguageSensor::new(Arc::new(
                        legion_core::sensing::FsLanguageSource::new(root.clone()),
                    ))),
                );
                // ⭐ 工作签名（2026-12-26）—— 同一个 preferences_root，**每轮现读**。
                //    跟在场状态（user_presence）是两根轴：这一行的来源是用户自己写的
                //    一句话，不是推断；插入位置在 `time` 前（用户改才变，比 time 稳）。
                sensors = super::sensing_hook::SensingHook::with_work_signature(
                    sensors,
                    Arc::new(legion_core::sensing::WorkSignatureSensor::new(Arc::new(
                        legion_core::sensing::FsWorkSignatureSource::new(root.clone()),
                    ))),
                );
            }
            // ⚠️ 不静默：漏传的后果是「agent 不知道用户的界面语言」，
            //    而这个 bug 在 HUD 里表现得跟「用户真没设过」一模一样。
            //    ⇒ 工作签名同样拿不到 root，也会静默消失。
            None => tracing::warn!(
                target: "legion::sensing",
                agent = %t.agent_id,
                "SensingTarget 没带 preferences_root —— 这个 agent 的 HUD 里不会有 \
                 language_fallback 行。生产路径应在 IdesAgentHost 上装 with_preferences_root。"
            ),
        }

        // ⭐⭐ **skills 清单**（#765；生态架 #4；内置随包）—— 插在 `mcp` **之前**。
        //
        // 装一本 skill 是天级事件；mcp 开一个 tab 就变 ⇒ skills 更稳、排前面。
        // 定位按名字（不是下标），理由与排序判据见 `SensingHook::with_skills`。
        //
        // ⚠️ **所有根装进同一个 sensor**：它们必须在 prompt 里连着出现
        // （中间插进 mcp 的话，mcp 一变就把下面那几段也顶掉）。
        // ⚠️ **拼接在这里彻底消失**：三个根的顺序和标签都由 `SkillShelf::roots`
        // 决定，这里只把它变成 sensor。壳里也装的是**同一个** shelf，
        // 所以 `/` 面板和感知块构造上不会漂。
        match t.skill_shelf.as_ref().filter(|s| s.has_primary()) {
            Some(shelf) => {
                sensors = super::sensing_hook::SensingHook::with_skills(
                    sensors,
                    Arc::new(legion_core::sensing::SkillSensor::new(
                        Arc::new(shelf.source()),
                        shelf.primary_hint(),
                    )),
                );
            }
            // ⚠️ 不静默：漏传的后果是「agent 不知道自己装了哪些工具书」，
            //    而这个 bug 在 HUD 里表现得跟「它真的一本没装」一模一样。
            None => tracing::warn!(
                target: "legion::sensing",
                agent = %t.agent_id,
                "SensingTarget 没带 skill_shelf（或没主根）—— 这个 agent 的感知里不会有\
                 skills 清单。生产路径应在 IdesAgentHost 上装 with_skill_shelf。"
            ),
        }

        // ⭐ MCP 清单（issue #173）—— 插在 `time` **之前**。
        //
        // ⚠️ 顺序即缓存：mcp 只在开/关 tab 时变，比「每分钟变的 time」稳得多，
        //    排在 time 后面会让它每分钟跟着重算。理由见 `SensingHook::with_mcp`。
        match t.mcp_inventory {
            Some(src) => {
                sensors = super::sensing_hook::SensingHook::with_mcp(
                    sensors,
                    Arc::new(legion_core::sensing::McpSensor::new(
                        t.agent_id.clone(),
                        src,
                    )),
                );
            }
            // ⚠️ 不静默：漏传的后果是「agent 永远不知道自己有 MCP」，
            //    而这个 bug 在 HUD 里表现得跟「它真的没有 MCP」一模一样。
            None => tracing::warn!(
                target: "legion::sensing",
                agent = %t.agent_id,
                "SensingTarget 没带 mcp_inventory —— 这个 agent 的 HUD 里不会有 \
                 MCP 清单（它不知道自己挂了哪些 MCP）。生产路径应在 \
                 IdesAgentHost 上装 with_mcp_manager。"
            ),
        }

        // ⭐⭐ 同事通讯录（#354）—— **稳定块，插在 `time` 之前**。
        //
        // ## 顺序为什么在这里（煊 2026-11-10 拍板拆成两个 sensor）
        //
        // | sensor | 多久变一次 |
        // |---|---|
        // | `agent-info` | **加 / 删 agent 才变**（比 time 稳得多） |
        // | `time` | 每分钟 |
        // | `session-focus` | 用户随时可能切走 |
        // | `agent-status` | **每轮都可能变**（最易变 ⇒ 排最后） |
        //
        // ⇒ 通讯录排在 `time` 前，每分钟的 time 变化不会带着它重算。
        if let Some(roster) = &t.agent_roster {
            sensors = super::sensing_hook::SensingHook::with_agent_info(
                sensors,
                Arc::new(legion_core::sensing::AgentInfoSensor::new(
                    t.agent_id.clone(),
                    roster.clone(),
                )),
            );
        } else if t.agent_activity.is_some() {
            // ⚠️ 有态势源却没名册 ⇒ 态势 sensor 无从遍历（它靠 roster 拿名单）
            tracing::warn!(
                target: "legion::sensing",
                agent = %t.agent_id,
                "SensingTarget 有 agent_activity 但没 agent_roster —— \
                 态势感知装不上（它要靠名册才能遍历同事）"
            );
        }

        // ⭐⭐ 自己的等级（#528）—— **插在 `time` 之前**。
        //
        // ## ⚠️ 为什么排 `time` 之前（理由要说准，别说错）
        //
        // **不是**「几十条才变一次」—— 这行带了精确条数，那个理由不成立：
        // `160/250` 在**有 REM 被提炼的那一轮**就变。
        // 正确的说法：**它只在有记忆被提炼的那轮变，比 `time` 的每分钟一次稀疏。**
        //（这句是阿呆 2026-11-15 提醒的 —— 写错理由会让下一个人把正常行为当 bug。）
        //
        // ## ⚠️ 只装**自己**，绝不碰 `agents:` 那一栏
        //
        // 等级是**工龄**（记忆条数），不是**判断力**。
        // 一旦同事通讯录里出现「阿呆 Lv.19」，低等级的 agent 会在它地盘上
        // 更不敢说「你错了」—— 而 legion 最需要的恰恰是当场改口。
        // 数据源接口本身只有单点查询（坑①的机制级保险）。
        if let Some(memory) = &t.agent_memory {
            sensors = super::sensing_hook::SensingHook::with_agent_level(
                sensors,
                Arc::new(legion_core::sensing::AgentLevelSensor::new(
                    t.agent_id.clone(),
                    memory.clone(),
                )),
            );
        } else {
            // ⚠️ 漏传不能静默：表现是「agent 不知道自己几级」而**不报错**。
            //    判据同 `mcp_inventory` —— 能静默漏掉的东西，要么做成必填，
            //    要么在漏掉的地方喊一声。这里选后者（测试路径确实没有它）。
            tracing::warn!(
                target: "legion::sensing",
                agent = %t.agent_id,
                "SensingTarget 没给 agent_memory —— 感知里不会有 `level:` 行\
                 （agent 不知道自己几级；测试路径见下，生产见 host.create）"
            );
        }

        // ⭐⭐ 我的 todo（2026-12-06）—— **插在 `time` 之前**。
        //
        // 派活 / 改状态才变，比 time 的每分钟稀疏；排在 time 前不让 time 带着它重算。
        // 位置按名字定位（with_todos → insert_before_time），不靠调用顺序。
        match t.todo_source {
            Some(src) => {
                sensors = super::sensing_hook::SensingHook::with_todos(
                    sensors,
                    Arc::new(legion_core::sensing::TodoSensor::new(
                        t.agent_id.clone(),
                        src,
                    )),
                );
            }
            // ⚠️ 不静默：漏传的后果是「agent 不知道自己有什么活、也没流程纪律提醒」，
            //    而 HUD 看起来完全正常。测试路径确实没有，生产路径由壳装。
            None => tracing::warn!(
                target: "legion::sensing",
                agent = %t.agent_id,
                "SensingTarget 没带 todo_source —— 这个 agent 感知里不会有 `todo` 段\
                 （不知道自己名下有什么活、也没流程纪律提醒）。生产路径应在 \
                 IdesAgentHost 上装 with_todo_db。"
            ),
        }

        // ⭐⭐ 我的部门白板（#1748）—— **插在 `time` 之前**。
        //
        // 一个 sensor 出两个 reading：`board_charter` 在前、`board_hint` 在后
        // （顺序 = 输出顺序）。两个都排在 `time` 前（派活 / 发帖 / 读帖才变，比每分钟稀疏）。
        match t.board_source {
            Some(src) => {
                sensors = super::sensing_hook::SensingHook::with_board(
                    sensors,
                    Arc::new(legion_core::sensing::BoardSensor::new(
                        t.agent_id.clone(),
                        src,
                    )),
                );
            }
            // ⚠️ 不静默：漏传的后果是「agent 看不到本部门章程、也没白板计数提示」，
            //    而 HUD 看起来完全正常。测试路径确实没有，生产路径由壳装。
            None => tracing::warn!(
                target: "legion::sensing",
                agent = %t.agent_id,
                "SensingTarget 没带 board_source —— 这个 agent 感知里不会有 `board` 段\
                 （看不到部门章程、也不知道白板上有新 propose）。生产路径应在 \
                 IdesAgentHost 上装 board_source。"
            ),
        }

        // ⚠️ session-focus 放**最后** —— 它最容易变（用户随时可能切走），
        //    而 prompt caching 是前缀匹配，易变的必须靠后。        //
        // ⭐ 但 `agent-status` 比它还易变（每轮都可能变）⇒ status 在 session-focus 之后。
        sensors = super::sensing_hook::SensingHook::with_session_focus(
            sensors,
            Arc::new(legion_core::sensing::SessionFocusSensor::new(
                // ⚠️ clone 而不是 move —— 后面还要用它装 agent-status（#354）
                t.agent_id.clone(),
                t.active_agent,
            )),
        );

        // ⭐ 用户在场（#155）—— 紧跟在 `session-focus` 后面，同档频率。
        //
        // ⚠️ 它与 `session-focus` 回答**不同的问题**（见 `SensingTarget::user_presence`）：
        //    一个说「在谁的会话」，一个说「在不在场」。两条可以同时出现，不相矛。
        sensors = super::sensing_hook::SensingHook::with_user_presence(
            sensors,
            Arc::new(legion_core::sensing::UserPresenceSensor::new(
                t.user_presence,
            )),
        );

        // ⭐⭐ 同事态势（#354）—— **最不稳定，排最后**。
        //
        // ⚠️ 顺序：`agent-info`（稳定）在前 → `session-focus`（切走才变）在中间
        //    → `agent-status`（**每轮都可能变**）在最后。
        //    反过来会让每轮都变的态势挡在稳定的内容前面，
        //    等于**主动放弃**前面所有行的缓存收益。
        if let (Some(roster), Some(activity)) = (&t.agent_roster, &t.agent_activity) {
            sensors = super::sensing_hook::SensingHook::with_agent_status(
                sensors,
                Arc::new(legion_core::sensing::AgentStatusSensor::new(
                    t.agent_id.clone(),
                    roster.clone(),
                    activity.clone(),
                )),
            );
        } else if t.agent_roster.is_some() {
            tracing::warn!(
                target: "legion::sensing",
                agent = %t.agent_id,
                "SensingTarget 有 agent_roster 但没 agent_activity —— \
                 这个 agent 能看到同事名单，但**不知道谁在忙**"
            );
        }

        // ⭐⭐ 工作台报给模型的上下文快照（#1668）—— **挂最末尾**。
        //    它随 App 上报变，是感知里最易变的一项 ⇒ 放最后不破坏前缀缓存。
        match &t.workbench_context {
            Some(src) => {
                sensors = super::sensing_hook::SensingHook::with_workbench_context(
                    sensors,
                    Arc::new(legion_core::sensing::WorkbenchContextSensor::new(
                        t.agent_id.clone(),
                        src.clone(),
                    )),
                );
            }
            None => tracing::warn!(
                target: "legion::sensing",
                agent = %t.agent_id,
                "SensingTarget 没带 workbench_context —— 这个 agent 看不到工作台报来的状态快照"
            ),
        }
    }

    let hook: Arc<dyn ides_core::Hook> = Arc::new(super::sensing_hook::SensingHook::new(sensors));
    let hooked = hook.name().to_string();
    if let Some(old) = agent.hooks().add(hook) {
        panic!(
            "装感知 hook 时顶掉了同名的旧 hook（名字 = {hooked:?}，旧的是 {:?}）—— \
             两个 hook 名字撞了。这会静默丢功能，必须在名字上区分开。",
            old.name()
        );
    }
    agent
}

/// 组装一个带记忆的 agent。
///
/// # ⚠️ 这里有个容易漏的点
///
/// `Agent::new` 要 `Arc<dyn LlmClient>`，`ChatAdapter` 也要 ——
/// **必须是同一个 Arc**。如果建两个 client，记忆提炼和对话会走两条独立的连接池，
/// 而且将来要换模型/记账时会发现「有两个地方在花我的钱」。
/// 老接口 —— **不装 MCP 刷新 hook**（理由同 [`assemble_streaming`]）。
pub fn assemble_agent(opts: AssembleOpts) -> Assembled {
    assemble_agent_with_refresh(AssembleOpts {
        workbench_refresh: None,
        ..opts
    })
}

/// 非流式路径：带 MCP 刷新 hook。
///
/// 参数收成 1 个（issue #222 第 1 步，2026-11-07）—— 之前是 9 个位置参数。
/// 判据同 [`assemble_streaming_with_refresh`]：**加一个能力，不该改函数签名**。
pub fn assemble_agent_with_refresh(opts: AssembleOpts) -> Assembled {
    let AssembleOpts {
        llm,
        system_prompt,
        memory,
        events,
        agent,
        chat_log,
        sensing,
        workbenches,
        workbench_refresh,
        websearch,
        datapro,
        media,
        memory_view,
        docs,
        todo_notify,
        schedule_notify,
        mcp_notify,
        browser_notify,
        agent_admin,
        git_email,
        git_username,
        git_remote_base,
    } = opts;
    // ⭐ **先造 toolset 并留一份句柄**（2026-11-02）。
    //
    // ⚠️ 之前是「造完直接送进 agent，外面不留引用」⇒ 建好之后再也改不了。
    //    而 MCP 热拔插必须在 turn 开始时 add/remove（见 `workbench_refresh`）。
    //
    // `ToolSet` 内部是 `Arc<RwLock<HashMap>>` 且 `Clone` 共享
    // ⇒ 传 clone 进去、自己留另一份，两边指向同一张表。
    //
    // ⭐ **身份**（issue #223）：`legion_browser` 要按 agent 分 profile，
    //    而 `Tool::call()` 拿不到任何 turn 上下文 ⇒ 必须在**构造时**绑死
    //    （`scope.agent_id()` 是它唯一能问「我是谁」的地方）。
    //
    // ⭐ **身份从参数直接进来**（issue #222 第 1 步，2026-11-06）
    //
    // ⚠️ 之前是 `match chat_log { Some(t) => scope.with_agent(t.agent_id), None => scope }`
    //    —— 身份**住在落盘结构里**，所以 `chat_log == None` 时整个装配不知道「我是谁」。
    //
    //    那不只是「绕」，它**语义上就是错的**：身份跟落盘是两件事。
    //    一个 agent 就算不落盘（库起不来 / 测试 / 探针），它还是那个 agent。
    //
    //    ⇒ 现在 `agent.id` 永远拿得到，browser profile 不会再因为
    //      「DB 起不来」而静默退回 guest 模式。
    let scope = crate::scope::LegionScope::bare(agent.workspace.clone())
        .audit(
            chat_log
                .as_ref()
                .map(|t| crate::scope::AuditTarget::new(t.db.clone(), t.agent_id.clone())),
        )
        .with_agent(agent.id.clone());
    // ⭐⭐ **git 提交签名邮箱**（`legion.toml` 的 `git_email`）。
    //
    // ⚠️ 跟 `agent.id` **不是同一个值**：`pax` ↔
    //    `tckm_paxc@tachikoma-homebase.tailb3b369.ts.net`。
    //    不要从 id 推 —— 推出来的地址在 Gitea 上没有账号认领，
    //    提交会静默显示为**未关联**（无头像、不计贡献图）。
    //
    // ⚠️ 没配过（`None`）就不调 —— 让 `BashTool` 回落成老行为
    //    `{agent}@legion.local`。不在这里编默认值。
    let scope = match git_email.clone() {
        Some(e) => scope.with_git_email(e),
        None => scope,
    };
    // ⭐⭐ **凭据归属**（#848）—— `git_username` 决定拿谁的，
    //    `git_remote_base` 决定往哪个 host 段里写。
    //
    // ⚠️ 两个值都只能从 `legion.toml` 读，这里**不能编**：
    //    `pax` ↔ `tckm.paxc` 是下划线 vs 点的差别，
    //    host 还得是 `insteadOf` 改写之后的（写域名完全不生效）。
    let scope = match git_username.clone() {
        Some(u) => scope.with_git_username(u),
        None => scope,
    };
    let scope = match git_remote_base.clone() {
        Some(b) => scope.with_git_remote_base(b),
        None => scope,
    };
    // ⭐ 工具集的构造依赖打包（issue #222 第 1 步）：
    //   加能力 = 加字段，**不改函数签名**（下一站是 memory 工具）。
    let mut deps = crate::tools::ToolDeps::new(scope.clone());
    if let Some(binding) = workbenches {
        deps = deps.with_workbenches(binding);
    }
    // ⭐ 接了记忆就装记忆三件套（`None` 不装 —— 装了会是个只会说「库是空的」的空壳）
    if let Some(view) = memory_view {
        deps = deps.with_memory(view);
    }
    // ⭐ 联网搜索（#855）—— **两份共用同一个 `Arc`**：
    //    ① `ToolDeps` 里的执行体
    //    ② 下面装进 agent 的 hook（turn 边界按开关 add/remove）
    //    （单轮计数 2026-12-28 已按煊拍板取消 —— 这个 runtime 只剩身份 + 数据根）
    //
    // ⚠️ `agent.id` 在这里传进去，是**绑身份**（永不变），不是读开关。
    //    开关的值由 `enabled()` 每轮现读（用户的 toggle 随时会变）。
    //    这两件事分开，是为了让「切换 agent」和「切换开关」互不干扰。
    //
    // ⚠️ **身份链路上没有断点**（cet 2026-11-22 让我核的）：
    //    `AgentSpec.identity` --(host.rs:1250)--> `AssembleOpts.agent`
    //    --(这里)--> `agent.id`。它是**本函数的参数**，一路直接进来，
    //    中间不经过任何落盘结构（#222 之后不再从 `ChatLogTarget` 借）。
    //    而且它和下面 `scope` 的 agent 是**同一个来源、同一行**
    //    （`.with_agent(agent.id.clone())`）⇒ 换成从这里取不会引入不一致。
    let websearch_runtime = websearch.map(|spec| {
        std::sync::Arc::new(crate::websearch_tool::WebSearchRuntime::new(
            spec.data_root,
            Some(agent.id.clone()),
        ))
    });
    if let Some(rt) = &websearch_runtime {
        deps = deps.with_websearch(std::sync::Arc::clone(rt));
    }
    // ⭐ 专业数据集（#867）—— 跟上面**平行**，不是复用。
    //
    // ⚠️ 这个 `Arc<Runtime>` 必须与 `CapabilitySyncHook` 持的是**同一个**：
    //    hook 清的是这里的计数器，执行体读的也是这里的。传两份就等于
    //    「hook 清零了一个计数器，执行体数的是另一个」——两边的额度就永远对不上。
    let datapro_runtime = datapro.map(|spec| {
        std::sync::Arc::new(crate::datapro_tool::DataproRuntime::new(
            spec.data_root,
            Some(agent.id.clone()),
        ))
    });
    if let Some(rt) = &datapro_runtime {
        deps = deps.with_datapro(std::sync::Arc::clone(rt));
    }
    // ⭐ 媒体三件套（#1490）—— 三个工具共一个 runtime（一个开关、三个计数器）。
    //
    // ⚠️ 同样：这个 `Arc` 必须与 `CapabilitySyncHook` 持的是**同一个**，
    //    否则 hook 清的是另一个计数器（“上一轮用完了 3 次，这一轮一次都合不了”）。
    let media_runtime = media.map(|spec| {
        std::sync::Arc::new(crate::media_common::MediaRuntime::new(
            spec.data_root,
            Some(agent.id.clone()),
        ))
    });
    if let Some(rt) = &media_runtime {
        deps = deps.with_media(std::sync::Arc::clone(rt));
    }
    // ⭐ 界面展示口（2026-11-23）—— HTML 报告直接开在右栏。
    //    不装的话工具会如实返回「这个环境没界面」，不是静默失败。
    if let Some(p) = docs.clone() {
        deps = deps.with_docs(p);
    }
    // ⭐ todo 改完通知界面（2026-12-03 阶段三）。
    //    ⚠️ 不装的话**工具照旧写库、照旧报成功**，只是用户看不见 ——
    //    比“工具坏了”难查得多（没报错、数据也真进去了）。
    if let Some(n) = todo_notify.clone() {
        deps = deps.with_todo_notify(n);
    }
    // ⭐ 闹钟改完通知界面（2026-12-08）—— 同一条判据、同一个缺口。
    if let Some(n) = schedule_notify.clone() {
        deps = deps.with_schedule_notify(n);
    }
    // ⭐ MCP 清单变更通知界面（#1691）—— 同一条判据、同一个缺口。
    if let Some(n) = mcp_notify.clone() {
        deps = deps.with_mcp_notify(n);
    }
    // ⭐ agent 开浏览器后让界面开投屏口（A 方案）—— 同一条判据。
    if let Some(n) = browser_notify.clone() {
        deps = deps.with_browser_notify(n);
    }
    // ⭐ agent 管理（2026-12-07）—— 不装的话 agent 的工具面里**压根没有**那四条
    //    （不是「有但调不通」：后者会让它一直试）。
    if let Some(admin) = agent_admin.clone() {
        deps = deps.with_agent_admin(admin);
    }
    // ⭐ **本轮起点**（`turn_origin.rs`）—— 跟 `websearch` / `datapro` 同一条纪律：
    //    **工具集与两个 hook 必须是同一个 `Arc`**。
    //
    // ⚠️ 不跟任何开关走（没有「关掉」的说法）：它是采集，不是能力。
    //    没接上时的语义是 `null`（不知道），不是「人起的」—— 工具那边自己说清。
    let turn_origin = std::sync::Arc::new(crate::turn_origin::TurnOriginRuntime::new());
    deps = deps.with_turn_origin(std::sync::Arc::clone(&turn_origin));
    let toolset = crate::tools::legion_toolset(deps);

    let agent = install_chat_log(
        Agent::new(llm, system_prompt)
            .with_memory(memory.clone())
            .with_event_sink(events)
            // ⚠️ 两条装配路径都要装 —— 只装一条会让「用哪条路径建的 agent」
            //    悄悄决定它有没有工具（`tests/assembly.rs` 的哨兵测试守这个类问题）。
            //    ⚠️ 聊天记录 hook 同理：两条路径都走 `install_chat_log`。
            // ⭐ scope 一个结构体装下「这个 agent 的域信息」：
            //    家（read/write/bash）+ 审计库（写进去的那份，读也读它）。
            //    ⚠️ 审计的 db/agent_id 必须和 `ChatLogTarget` **同一个** ——
            //       否则写进去的读不出来。
            .with_tools(toolset.clone()),
        chat_log,
    );
    // ⚠️ 感知 hook 两条路径都装（同 tools / chat_log）。
    let agent = install_sensing(agent, sensing);

    // ⭐ 装 turn 开始刷新的 hook（必须在 `Arc::new` 之前 —— 之后装不上了）
    //
    // ⚠️ 它持有 `toolset` 的 clone（同一张表），在 `Stage::TurnStart` 按注册表重装。
    //    为什么必须是 turn 边界、为什么不能实时改：见 `workbench_refresh` 文件头。
    let agent = install_workbench_refresh(agent, workbench_refresh, &toolset);

    // ⭐ 付费能力的对齐 hook（#855 联网 / #867 调研）—— **两条装配路径都装**
    //
    // ⚠️ 跟上面同一个教训：只装一条会让「用哪条路径建的 agent」悄悄决定它能不能用付费工具。
    //    必须在 `Arc::new(agent)` 之前装。
    //
    // ⚠️ **一个 hook 管两个能力**（不是两个 hook）—— 理由在 `capability_sync.rs` 文件头：
    //    两个 hook 各改一次表 = 同一个 turn 里两次改表，中间那张半成品的表会被
    //    同 Stage 的其他 hook 看到。
    let agent = install_capability_sync(
        agent,
        websearch_runtime,
        datapro_runtime,
        media_runtime,
        &toolset,
    );

    // ⭐ 本轮起点（`turn_origin.rs`）—— **两条装配路径都装**。
    //
    // ⚠️ 只装一条的后果不报错：用那条路径建的 agent，`send_msg` 读到的永远是
    //    `null`（「不知道」）—— 症状跟「这个功能没开工」一样。
    let agent = install_turn_origin(agent, std::sync::Arc::clone(&turn_origin));

    Assembled {
        agent: Arc::new(agent),
        memory,
        toolset,
        scope,
        turn_origin,
    }
}

/// 装上「turn 开始时按输入框开关对齐付费能力工具」的 hook（#855 / #867）。
///
/// # 什么时候不装
///
/// | 情况 | 处理 |
/// |---|---|
/// | **两个 runtime 都给 `None`** | 不装 —— 那种环境（测试 / 探针）本来就没有 `preferences.json` 可读，装了只会是噪声 |
/// | 只有一个给 `Some` | **照装**（只对齐那一个）—— 一个环境可能接了联网却没接调研 |
///
/// # ⚠️ 身份从哪个 runtime 取
///
/// 两个 runtime 的 `agent_id` 是**同一个值**（装配处都传 `agent.id`）。
/// 这里优先取联网的、没有则取调研的 —— 不为这个写一个「俩必须相等」的断言，
/// 因为那不是契约（测试里可以只给一个）。
/// 装上「本轮起点」的两个 hook（`turn_origin.rs`）。
///
/// # 为什么无条件装
///
/// 它不是能力，是**采集**：没有开关、没有 `preferences.json` 可读、
/// 也不花任何钱。不装的唯一理由是这个环境根本不跑 turn（例例 / 探针），
/// 而那类环境本来就不会调 `send_msg`。
///
/// # ⚠️ 为什么两个都装
///
/// | 少装哪个 | 症状（不报错） |
/// |---|---|
/// | `start` | `current()` 永远是最后一轮的结论，停在那里不动 |
/// | `end` | `current()` 恒 `None`——工具说「不知道」 |
fn install_turn_origin(
    agent: Agent,
    runtime: std::sync::Arc<crate::turn_origin::TurnOriginRuntime>,
) -> Agent {
    let (start, end) = crate::turn_origin::TurnOriginHook::pair(runtime);
    // ⚠️ `Hooks::add` 返回 `Option<被顶掉的>`：`None` = 装成功了。
    //    顶掉了东西是 bug（名字撞了）—— 跟 `install_chat_log` 同一条断言。
    for hook in [
        std::sync::Arc::new(start) as std::sync::Arc<dyn ides_core::Hook>,
        std::sync::Arc::new(end),
    ] {
        let hooked = hook.name().to_string();
        if let Some(old) = agent.hooks().add(hook) {
            panic!(
                "装本轮起点 hook 时顶掉了同名的旧 hook（名字 = {hooked:?}，旧的是 {:?}）—— \
                 两个 hook 名字撞了。这会静默丢功能，必须在名字上区分开。",
                old.name()
            );
        }
    }
    agent
}

fn install_capability_sync(
    agent: Agent,
    websearch: Option<std::sync::Arc<crate::websearch_tool::WebSearchRuntime>>,
    datapro: Option<std::sync::Arc<crate::datapro_tool::DataproRuntime>>,
    media: Option<std::sync::Arc<crate::media_common::MediaRuntime>>,
    toolset: &ToolSet,
) -> Agent {
    if websearch.is_none() && datapro.is_none() && media.is_none() {
        return agent;
    }

    // ⚠️ **没有身份就不装**（不是「用一个占位 id」）。
    //
    // 曾经的写法是 `unwrap_or("?")` —— 那会拿 `"?"` 去 `preferences.json` 里
    // 查开关。虽然查不到（缺 key ⇒ 关，行为上安全），但代价是：
    // 日志里出现 `agent=?`（排查的人会去找一个叫 `?` 的 agent），
    // 而真相是「这个环境没有身份，本来就不该有付费能力」。
    //
    // ⚠️ 判据跟 `legion_mcp` / 记忆三件套同一条：**装一个永远说不清自己是谁的
    //    东西，比不装更糟**。
    let agent_id = websearch
        .as_ref()
        .and_then(|r| r.agent_id().map(str::to_string))
        .or_else(|| {
            datapro
                .as_ref()
                .and_then(|r| r.agent_id().map(str::to_string))
        })
        .or_else(|| {
            media
                .as_ref()
                .and_then(|r| r.agent_id().map(str::to_string))
        });
    let Some(agent_id) = agent_id else {
        tracing::warn!(
            target: "legion::capability",
            "没有 agent 身份 ⇒ 不装付费能力对齐 hook（这个环境不该有付费能力）"
        );
        return agent;
    };

    let hook: std::sync::Arc<dyn ides_core::hook::Hook> = std::sync::Arc::new(
        crate::capability_sync::CapabilitySyncHook::new(
            agent_id,
            toolset.clone(),
            websearch,
            datapro,
        )
        .with_media(media),
    );

    // ⚠️ 同 `install_workbench_refresh`：`Hooks::add` 返回**被顶掉的旧 hook**
    //    （`None` 才表示装成功）。装不上会静默丢功能 ⇒ 直接 panic。
    let name = hook.name().to_string();
    let old = agent.hooks().add(hook);
    if let Some(old) = old {
        panic!(
            "装联网开关 hook 时顶掉了同名的旧 hook（名字 = {name:?}，旧的是 {:?}）—— \
             两个 hook 名字撞了，会静默丢功能。",
            old.name()
        );
    }
    agent
}

/// 启动 runtime（带后台维护）。
///
/// ⭐ **别自己在主循环里 `memory.tick()`** —— 实测一次 tick = 两次真 LLM 请求，
/// 最长 8.4 秒。这几秒里用户发消息没人接。
/// `spawn_with_maintenance` 会在内部起两条平行循环：
/// `consume_loop`（等输入 → 跑 turn）+ `maintain_loop`（定时推进一步 → 没事就睡）。
///
/// ⚠️ `shutdown()` 会**等维护循环收尾** —— 跑到一半被杀 = 数据半截。
pub fn spawn_runtime(assembled: &Assembled) -> AgentRuntime {
    AgentRuntime::spawn_with_maintenance(assembled.agent.clone(), assembled.memory.clone())
}

/// 装上「turn 开始时刷新 MCP toolset」的 hook。
///
/// ⚠️ **必须在 `Arc::new(agent)` 之前调** —— builder 是消费 `self` 的，
/// 一旦包成 Arc 就再也装不上了（跟 `install_sensing` 同一个坑）。
fn install_workbench_refresh(agent: Agent, spec: Option<RefreshSpec>, toolset: &ToolSet) -> Agent {
    let Some(spec) = spec else { return agent };

    let hook: std::sync::Arc<dyn ides_core::hook::Hook> =
        std::sync::Arc::new(crate::workbench_refresh::WorkbenchRefreshHook::new(
            spec.agent_id,
            toolset.clone(),
            spec.registry,
            spec.source,
            spec.prefs_root,
        ));

    // ⚠️ `Hooks::add` 返回**被顶掉的旧 hook**（`None` 才表示装成功，反直觉）。
    //    真顶掉了说明名字撞了 —— 那是 bug（会静默丢功能），同 `install_sensing`。
    let name = hook.name().to_string();
    if let Some(old) = agent.hooks().add(hook) {
        panic!(
            "装工作台刷新 hook 时顶掉了同名的旧 hook（名字 = {name:?}，旧的是 {:?}）—— \\
             两个 hook 名字撞了，会静默丢功能。",
            old.name()
        );
    }
    agent
}
