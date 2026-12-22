// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! **legion 的壳** —— 只做「窗口 + IPC 转发」。
//!
//! ## ⚠️ 铁律（AGENTS.md §3）
//!
//! > `src-tauri/` **只放窗口 + IPC 转发**。业务逻辑一律不进壳。
//!
//! 平台的肉在 `legion-core`（**不依赖 tauri，能单跑**）。
//! 本文件只该做一件事：**把 core 的结果转给前端**。
//!
//! ides 的教训：壳里塞了 gateway/cloud/balance/provider… → `src-tauri` 3181 行
//! → 壳变"启动器" → 必须打包才能测。**别重犯。**

use std::sync::{Arc, Mutex};

use legion_core::domain::mcp::{McpServerStatus, McpTransport};
use legion_core::domain::scope::Scope;
use legion_core::logging::{LogLevel, LogRecord, LogSource, LogWriter};
use legion_core::mcp::install::{login_entry_of, CapabilityOutcome};
use legion_core::mcp::oauth::connect::{AuthCoordinator, AuthState};
use legion_core::{
    default_profiles_root, AgentProfile, Db, FsProfileStore, McpManager, McpServerConfig,
    PlatformToolset, ProfileStore,
};

/// **平台状态** —— 进程内那些"活着的东西"（MCP manager 现在只有它一个）。
///
/// ## ⚠️ 这算不算"壳里写逻辑"？（自问自答，免得越线）
///
/// **不算**。判据：这里只有**生命周期**，没有**业务判断** ——
/// 跟 AGENTS.md §3 允许适配器做的「生命周期管理 / 格式转换」同类。
/// 业务（哪些 server、起没起、工具有哪些）**全在 `legion-core`**，且已单测。
///
/// ⚠️ 为什么必须住壳：**进程内单例**。MCP server 是**子进程**，
/// 它由"谁 spawn 的"决定归谁 —— 前端（webview）根本够不到（见 v3 图）。
///
/// `Arc<Mutex<…>>` 而不是裸 `Mutex`：命令是 `async`，
/// 阻塞操作要 `spawn_blocking` 挪到线程池（否则会卡住 IPC）。
/// 挪过去就得 `move` 一个**能带进闭包**的引用 ⇒ `Arc`。
struct PlatformState {
    mcp: Arc<Mutex<McpManager>>,
    /// ⭐ 算「这份配置在哪」要用 —— `~/.legion/mcp/` 和 `profiles/<agent>/mcp/`
    /// 两个目录都从它来。
    ///
    /// ⚠️ 不用 `Roots::detect()` 每次现拿：那要读环境变量拼路径，
    /// 而 `list_mcp_servers` 是界面刷新时反复调的。
    roots: legion_core::Roots,
    /// ⭐⭐ **skill 架子的唯一真相源**（2026-11-26 重构）—— 主根 / 内置 / 生态三组根。
    ///
    /// ## ⚠️ 为什么它在这里（而不是各处现算）
    ///
    /// 两个消费者：感知块（`agent_cmds` → `IdesAgentHost`）和 `/` 补全面板
    /// （`skill_cmds::list_skills`）。前者以前在 `AgentService::new` 里拼，
    /// 后者在本文件另一个模块里拼了一模一样的一段 —— 加第三个根（随包内置）
    /// 时发现那是四处，而漏一处的后果是**静默的**。
    ///
    /// ⇒ `run()` 里构造一次，`list_skills` 和 `AgentService::new` 拿的是
    /// **同一个值**（`SkillShelf` 是 `Clone`，克隆只是几个 `PathBuf`）。
    ///
    /// ⚠️ 内置根（`resource_dir()/skills`）只有壳能算，所以必须在这一层补进
    /// `SkillShelf`（`from_home` 只管主根 + 生态根）。
    skill_shelf: legion_core::skill_shelf::SkillShelf,
    /// ⭐ **开源许可清单的候选路径**（#1587）—— 顺序即优先级：
    /// ① 随包资源 `<resource_dir>/licenses/THIRD-PARTY-NOTICES.md`
    /// ② dev 兜底：仓内 `docs/licenses/THIRD-PARTY-NOTICES.md`（只 debug 拼）
    ///
    /// ⚠️ 跟 `skill_shelf` 的内置根**共用同一个 `resource_dir()`**（`run()` 里算一次）。
    ///    算两次就是两份「resource 在哪」的答案。怎么找 / 找不到怎么说在
    ///    `license_cmds`（纯函数，带单测）。
    license_candidates: Vec<std::path::PathBuf>,
    /// ⭐⭐ **一台按 server id 记住「授权走到哪了」的机器**（#1058 阶段 3a-2）。
    ///
    /// ## ⚠️ 必须是进程内**单例**（放在这里、只 `new()` 一次）
    ///
    /// 每次新建一个的话，曾经那条判据不成立：
    /// **`pending` 期间再点一次「连接」要返回同一个地址、不重新注册** ——
    /// 两张表各记各的，连点两下就会各绑一个端口、启两条等待线程，
    /// 而浏览器那次回调只会打中其中一条（另一条白等到超时）。
    ///
    /// ## ⚠️ 它自己就是 `Clone`（里面是 `Arc`）
    ///
    /// 所以命令里可以 `state.auth.clone()` 带走，不必把 `State` 拖进 `spawn_blocking`。
    auth: AuthCoordinator,
}

/// ⭐ **工作台工具的执行通道** —— `legion_core::WorkbenchCaller` 的 Tauri 侧实现。
///
/// # 为什么它住在壳里（而不是 legion-ides）
///
/// 因为它要碰 `McpManager`，而 `McpManager` 的现实住在壳里（`PlatformState`）。
/// `legion-ides` **不许 import tauri** ⇒ 只能由壳实现契约、递进去。
///
/// 这就是 AGENTS.md §3 那条「领域对象不碰框架」的标准手法，
/// 跟 `WindowPort` 同一个套路：**core 定 trait，壳实现**。
///
/// # ⚠️ 它只翻译，不做决策
///
/// 方法体里没有 `if` 判断业务 —— 拿锁、转发、把锁中毒翻译成 `McpError`。
/// 判据：每一行都是格式/生命周期转换。
struct TauriWorkbenchCaller {
    mcp: Arc<Mutex<McpManager>>,
}

impl legion_core::WorkbenchCaller for TauriWorkbenchCaller {
    fn call_tool(
        &self,
        server_id: &str,
        tool: &str,
        args: serde_json::Value,
    ) -> Result<serde_json::Value, legion_core::domain::mcp::McpError> {
        // ⭐ **绝不能拿着整把 manager 锁去调工具**（#812）：
        //    `tools/call` 是一次真往返（最长 120s，HTTP/stdio 同值），拿全程锁的话
        //    一个 server 不吭声 = 全平台的 MCP 操作一起卡。
        //    `call_tool_shared` 内部是「短锁拿句柄 → 锁外调 → 需要时短锁救一次」。
        legion_core::mcp::manager::call_tool_shared(&self.mcp, server_id, tool, args)
    }
}

/// ⭐ **用系统默认浏览器打开网址** —— `legion_core::ports::UrlOpener` 的壳侧实现（#1615）。
///
/// `legion_mcp action=auth` 拿到授权地址之后调它（`LegionMcpTool` 经 `McpAuthDeps` 持有）。
/// 只做一件事：把地址递给系统默认浏览器 —— 跟 `open_with_default` 的 URL 分支同一句
/// （那边是给用户点附件卡片用的，这里是给 agent 的 OAuth 授权用）。
///
/// ⚠️ 它**不碰**登录态：同不同意永远在浏览器里、由人点。
/// 返回 `Err` 不算授权失败 —— 调用方还会把 authUrl 原样交给用户自己复制。
struct TauriUrlOpener;

impl legion_core::ports::UrlOpener for TauriUrlOpener {
    fn open_url(&self, url: &str) -> Result<(), String> {
        tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
    }
}

/// 给前端的 **MCP server 视图**（把 core 的配置 + 状态拍平成一个形状）。
///
/// ⚠️ 为什么"拍平"而不是直接转 core 的枚举：前端不该认识 Rust 的枚举布局
/// （那是适配器的活 —— **只翻译**）。前端要的是"id/名字/状态/有什么用"。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct McpServerView {
    id: String,
    name: String,
    /// ⭐ **这份配置住在谁的目录里**（`None` = 公共 = `~/.legion/mcp/`）
    ///
    /// ## 这就是 MCP hub 唯一的「归属」轴（煊 2026-11-14 定的语义）
    ///
    /// > 不选就装到 `~/.legion/mcp/<id>.toml`（public），
    /// > 选了就装到 `~/.legion/profiles/<agent>/mcp/<id>.toml`。
    /// > 界面只回答「这份配置在哪些目录里有」。
    ///
    /// ⚠️ 它**不是**「此刻谁在用」（那是 attach，存在内存注册表里、带 TTL）。
    /// 两件事在 legion 里结构上不同：owner 决定**谁能 attach**，attach 决定**谁在付 token**。
    ///
    /// 之前这个字段没往 UI 传，前端 `lib/mcp/` 里 grep `owner` 是 **0 命中** ——
    /// 所以界面根本不知道哪份是谁的（#473）。
    owner: Option<String>,
    /// 本平台要不要跑它（人的开关）。`false` ⇒ 启动时不拉起、agent 也 attach 不了。
    ///
    /// ⚠️ 界面上这是**开关**，不是状态。状态是下面的 `status`。
    enabled: bool,
    /// `"stopped" | "ready" | "failed"`（前端只认字符串，不认枚举布局）
    status: String,
    /// `status == failed` 时的原因（**不猜**，是 core 给的）
    error: Option<String>,
    /// 就绪时有：它有哪些工具
    tools: Vec<legion_core::ToolDescriptor>,
    /// 就绪时有：它提供哪些**界面资源**（`ui://` 那些 = 可做工作台的）
    ui_resources: Vec<UiResourceView>,
    /// ⭐ **这套工具面要花多少 token**（#341 / #355 的核心价值）
    ///
    /// 只有 `Ready` 时才有 —— 没起拿不到 `tools/list`，就无从算起。
    /// 界面上必须明说「装完才知道」，不拿 0 冒充「不花钱」。
    ///
    /// ⚠️ 这条注释里的「不拿 0 冒充」原来只做到了「没起（`Stopped`）时是
    /// `None`」—— **漏了「起了但取不到工具面」那种**（#1058 阶段 0.6 修）：
    /// `tools/list` 回 401 时 `cap.cost` 是“空工具面”算出来的 **0**，
    /// 界面就会显示「0 tok」= 不花钱。现在跟着 `capability` 一起判：
    /// 没取到（`probe` 不是 `Fetched`）也是 `None`。
    cost: Option<legion_core::McpCost>,
    /// ⭐⭐ **能力面到底怎么了**（#1058 阶段 0.6）。
    ///
    /// ## 为什么列表页也要它
    ///
    /// 阶段 0.5 把 `tools/list` 拉不到从「0 个工具」里分出来了，但只改到
    /// `legion_mcp` 工具的返回 —— **UI 那一路一个字没变**。于是
    /// `Ready(_) => "ready"` 这个通配把「要登录」写成绿点 +「0 个工具」。
    ///
    /// 直接复用 [`legion_core::mcp::install::CapabilityOutcome`]（`pub` 过了），
    /// **不在这里另投影一份** —— 同一个事实两个出口各写一遍，就会漂。
    ///
    /// | 值 | 什么情况 |
    /// |---|---|
    /// | `None` | `Stopped` / `Failed` / 没尝试连（`enabled = false`）—— **不知道** |
    /// | `Some(fetched: true)` | 拿到了（`tools` 空不空是另一件事） |
    /// | `Some(needsAuth: true)` | **要登录** —— `loginEntry` 是入口 |
    /// | `Some(fetched:false, needsAuth:false)` | 没拿到且不是登录问题（超时 / 5xx） |
    ///
    /// ⚠️ **判据只能是序列化出来的 JSON 里有没有**（同 `owner` 那次 #473）——
    /// 结构体里有、`view_of` 不抄，前端 grep 就是 0 命中。
    capability: Option<legion_core::mcp::install::CapabilityOutcome>,
    /// ⭐⭐ **盘上真有这份配置文件吗**（#473 / S3，煊 2026-11-14 定的判据）
    ///
    /// 界面**只显示 `true` 的** —— 因为 hub 的语义就是
    /// 「这份配置在哪些目录里有」。没有落盘文件的**不该出现在给人的界面里**：
    /// 既无法开关，找到也打不开，纯噪音。
    ///
    /// ⚠️ 但**别在数据层过滤掉** —— `legion_mcp` 工具那边照旧要能看见它们
    /// （只在内存注册表里的也算）。只在 UI 层过滤。
    config_present: bool,
    /// ⭐ **此刻有几个调用压着它、最老那个多久了**（#858）。
    ///
    /// `None` = 此刻没有调用在飞。⚠️ **两种成因长得一样**：真的没有 /
    /// 这个 id 不存在（core 的 `in_flight_of` 合并了这两个 `None`）。
    /// 这里只对**已经遍历出来的条目**问，所以只会是第一种。
    ///
    /// # ⚠️⚠️ 这是**事实**，不是状态
    ///
    /// 别拿它把 `status` 改成 `failed`：`status` 回答「它连得上吗」，
    /// 这一列回答「此刻有没有东西压着它」。一个 `Ready` 的 server
    /// **完全可以**有调用在飞 —— 那是正常。卡住时 `status` 照样 `Ready`，
    /// **那正是当初看不出问题的原因**。
    ///
    /// ⚠️ 慢 ≠ 坏：#832 实测同一个 OCR 调用跨两个数量级（7.8s / 50s）。
    /// 任何「超过 X 秒就标失败」的写法都会把会成功的慢调用说成失败 ——
    /// 用假状态换掉静默，比静默更糟。**阈值会腐烂，事实不会。**
    in_flight: Option<InFlightView>,
    /// **怎么连的**（人话摘要，给界面做副标题）
    ///
    /// `npx -y @magpie/mcp-hub` / `https://api.example.com/mcp`
    ///
    /// ⚠️⚠️ **绝不包含 `env`** —— 那里面的 `${VAR}` 在加载时就展开成真 token 了。
    /// 把它显示到界面上 = 把密钥写进截图、写进 issue。只显示命令和参数。
    endpoint: String,
}

/// ⭐ **一份配置的磁盘原样**（给「设置」编辑态填表单）。
///
/// 跟 [`McpServerView`] 的区别是**用途相反**：
///
/// | | 给谁 | `env` / `headers` 里是什么 |
/// |---|---|---|
/// | `McpServerView` | 列表、状态 | **什么都不放**（`endpoint` 明写了「绝不包含 env」）|
/// | 本结构 | 编辑表单 | 磁盘原样（`${secret:x}` 引用）|
///
/// ⚠️ 不要把两者合并：合并的后果只有两种，都很难受 ——
/// 要么列表接口把 env 带给所有页面（截图里就有了密钥），
/// 要么编辑拿到的是展开后的真值（保存一次就落盘明文）。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct McpConfigView {
    id: String,
    name: String,
    owner: Option<String>,
    transport: McpTransport,
    /// 这份住在哪个文件里（界面显示「写到哪」的唯一依据）
    toml: String,
}

/// 「有调用在飞」的那一列（#858）—— 只是 core `InFlight` 的**传输形状**。
///
/// ⚠️ `oldest_ms` 是**读的时候现算**的（core 那边每次 `list` 重新减时间），
/// 所以界面**不刷新它就不涨**。要证明「它真的卡住了」，界面必须按秒重拉。
/// 不重拉的话这个数字永远停在打开面板那一刻 —— 那是个「看起来在动其实冻住」的假象。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct InFlightView {
    /// 正在跑的 **+ 排队等连接锁的**（一个卡住的调用会让后面全排着）
    calls: usize,
    /// 最老那个从**发起到现在**多少毫秒
    oldest_ms: u64,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct UiResourceView {
    uri: String,
    mime: Option<String>,
    name: Option<String>,
}

/// **「怎么连的」的人话摘要** —— 界面副标题用。
///
/// # ⚠️⚠️ 为什么这里绝对不能带上 `env`
///
/// `McpTransport::Stdio.env` 里存的是**已经展开过的真值** ——
/// 加载时 `${secret:gitea}` 会被替换成真 token（那是刻意的，见 secrets 模块）。
///
/// 把它打到界面上 = 密钥进了截图、进了 issue、进了别人发给同事的截图。
/// **只显示命令和参数，一个字的环境变量都不带。**
///
/// # 为什么截断
///
/// gitea-mcp 那种一串参数的，整行能到 200 字符，会把副标题撑爆。
/// 60 字符够认出是哪个 server 了，剩下的悬停/展开都能看。
fn endpoint_of(t: &McpTransport) -> String {
    let raw = match t {
        McpTransport::Stdio { command, args, .. } => {
            if args.is_empty() {
                command.clone()
            } else {
                format!("{command} {}", args.join(" "))
            }
        }
        McpTransport::Http { url, .. } => url.clone(),
    };
    // 按字符（不是字节）截 —— 中文路径不能截半个字
    const MAX: usize = 60;
    if raw.chars().count() <= MAX {
        raw
    } else {
        let head: String = raw.chars().take(MAX).collect();
        format!("{head}…")
    }
}

fn view_of(
    cfg: &McpServerConfig,
    st: &McpServerStatus,
    roots: &legion_core::Roots,
    // ⚠️ 显式传入而不是在函数内部去问 manager：`view_of` 是纯函数，
    //    没有 manager 也能测（14 个既有测试就是这么用的）。
    in_flight: Option<legion_core::mcp::manager::InFlight>,
) -> McpServerView {
    let mut v = McpServerView {
        in_flight: in_flight.map(|f| InFlightView {
            calls: f.calls,
            // `Duration::as_millis()` 是 u128 —— 压成 u64 前先饱和。
            // 一个有生之年到不了的数（584 年）不该 panic，也不该回绕成 0。
            oldest_ms: u64::try_from(f.oldest.as_millis()).unwrap_or(u64::MAX),
        }),
        id: cfg.id.clone(),
        name: cfg.name.clone(),
        owner: cfg.owner.clone(),
        enabled: cfg.enabled,
        status: match st {
            McpServerStatus::Stopped => "stopped".into(),
            McpServerStatus::Ready(_) => "ready".into(),
            McpServerStatus::Failed { .. } => "failed".into(),
        },
        error: None,
        tools: vec![],
        ui_resources: vec![],
        cost: None,
        capability: None,
        config_present: legion_core::mcp::config_path(cfg, roots).exists(),
        endpoint: endpoint_of(&cfg.transport),
    };
    match st {
        McpServerStatus::Ready(cap) => {
            v.tools = cap.tools.clone();
            v.ui_resources = cap
                .resources
                .iter()
                .map(|r| UiResourceView {
                    uri: r.uri.clone(),
                    mime: r.mime.clone(),
                    name: r.name.clone(),
                })
                .collect();
            // ⭐ 成本直接读 `cap.cost` —— **它在 `connect()` 里就算好了**
            //
            // `client.rs` 那句注释是准的：「这是**唯一**知道这个 server
            // 到底有哪些工具的时刻（`tools/list` 刚回来）」。
            //
            // ⚠️ 我一开始写的是在这里 `McpCost::probe(&cap.tools)` 现算，
            //    理由是「两个来源会不同步」—— **那个理由是猜的，而且反了**：
            //    `cap.cost` 和 `cap.tools` 是**同一次 `connect()` 一起造出来的**，
            //    不可能不同步；而现算才是引入第二个口径。
            //
            // ⭐ **但「没取到工具面」时这个数不算数**（#1058 阶段 0.6）：
            //    `tools/list` 回 401 ⇒ `cap.tools` 是空的 ⇒ `cap.cost` 是 0。
            //    0 在界面上读作「不花钱」，而真相是「不知道它要花多少钱」。
            //    跟 `Stopped` 一样给 `None`，界面上显示「未检测」。
            v.cost = cap.probe.fetched().then(|| cap.cost.clone());
            // ⭐ 能力面到底怎么了 —— 交给 UI 自己说人话（不在后端拼文案）
            v.capability = Some(legion_core::mcp::install::CapabilityOutcome::from_cap(cap));
        }
        // ⭐⭐ **`initialize` 就 401 的那类：能力面也得填上**（2026-11-29 真机撞的）
        //
        // 以前就这一句 `v.error = Some(why)` ⇒ `capability` 留在 `None` ⇒
        // 前端的 `canConnect()` 读到 `needsAuth === false` ⇒ **不画「连接」按钮**。
        // 而 Sentry 正是这一类（`initialize` 回 401，永远到不了 `Ready`）。
        //
        // ⇒ 两个 401 观测点（`initialize` / `tools/list`）投影到**同一个类型**，
        //    界面不必写两套判断。
        McpServerStatus::Failed { why, auth } => {
            v.error = Some(why.clone());
            if let Some(c) = auth {
                v.capability =
                    Some(legion_core::mcp::install::CapabilityOutcome::from_auth_challenge(c, why));
            }
        }
        // ⚠️ Stopped / Failed 时 **cost 保持 None** —— 没起就没拿到 tools/list。
        //    界面上要显示「未检测」而不是 0，0 会被读成「不花钱」。
        McpServerStatus::Stopped => {}
    }
    v
}

/// 骨架探针：验证前端 ↔ Rust IPC 链路通。
#[tauri::command]
fn greet(name: &str) -> String {
    format!("来自 Rust：你好，{name}！legion 骨架已就绪。")
}

/// 应用版本号 —— **App manager 的基础能力**（管家工作台工具面第一项）。
///
/// 版本号来源：本 crate 的 `CARGO_PKG_VERSION`（= `Cargo.toml` 的 version）。
#[tauri::command]
fn get_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

/// 构建模式（issue #486 §5.2）—— **跟 `get_version()` 同形状的一个原语**。
///
/// ⚠️⚠️ JSON 键是**契约**（`contract.ts::buildInfo`）—— 全是 camelCase：
/// `profile` / `isDev` / `version` / `buildId`。
/// 少了 `rename_all = "camelCase"` serde 会照 Rust 字段名发 `is_dev` / `build_id`，
/// 前端读 `info.isDev` 拿到 `undefined`（不是 null、是 falsy）⇒ `isDevBuild()` 恒 false：
/// dev 构建的 `?skip-login=1` 逃生阀失效、登录页「跳过登录」不渲染、
/// 埋点 `isDebug` 恒 false（被当正式用户）、dev 下错误也不显示上游原文（#1608，2026-12-19 真机踩到）。
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildInfo {
    /// `"dev"` / `"release"` —— 与 `#[cfg(dev)]` 同一个判据。
    profile: &'static str,
    /// 同一个事实的布尔形式 —— 前端写 `if (info.isDev)` 比字符串省事。
    ///
    /// ⚠️ 两个字段是同一个事实的两种写法（必一致），不是两个独立开关。
    is_dev: bool,
    version: &'static str,
    /// 构建号（`<commit sha> · <build time>`）—— 转发 `legion_core::sensing::BUILD_ID`，
    /// 跟感知块里那行 build 同源（现成 `os_info()` 转发原语同款）。
    build_id: &'static str,
}

/// ⭐ **构建模式原语** —— 前端**不许自己判断** dev 还是 release。
///
/// ## ⚠️ 为什么前端不许自己判断
///
/// 前端有两个**独立**开关，可以任意混搭：
///
/// | 开关 | 谁给的 | 什么时候为真 |
/// |---|---|---|
/// | `import.meta.env.DEV` | vite | `npm run dev` |
/// | `#[cfg(dev)]` | tauri-build | `tauri dev` / `tauri build --debug` |
///
/// `npm run dev` + `tauri build --release` 这个组合**不会报错**，
/// 只会让 release 包里多出一个「本地模式」按钮 —— 点了要么报错、
/// 要么更糟：界面上有个入口，背后的能力根本不存在。
///
/// ⇒ 前端只能问这里，而这里跟 `build_credential_source` 用**同一个**
/// `cfg!(dev)` ⇒ 两边不可能持反。
///
/// ## ⚠️ 为什么这里用 `cfg!(dev)` 而不是 `#[cfg]`
///
/// 这不是「能力有无」的问题，是「报一个值」的问题 —— 两个分支都要编译，
/// 只是值不同。判断式在这里是**对的**。
/// （`build_credential_source` 那边是能力有无，所以那边必须 `#[cfg]`。）
#[tauri::command]
fn build_info() -> BuildInfo {
    BuildInfo {
        profile: if cfg!(dev) { "dev" } else { "release" },
        is_dev: cfg!(dev),
        version: env!("CARGO_PKG_VERSION"),
        build_id: legion_core::sensing::BUILD_ID,
    }
}

/// ⭐ **平台信息原语**（issue #2）—— **「壳开原语」的模板**。
///
/// ## 这个函数为什么长这样
///
/// 它**只有一行**，而且是故意的：
///
/// ```text
/// fn os_info() -> legion_core::platform::OsInfo { legion_core::platform::os_info() }
/// ```
///
/// ⚠️ 标 `text` 而不是 `ignore`：**这个 crate 是纯 bin，doc test 根本不跑**
/// （没有 `[lib]` 段）⇒ `ignore` 连「豁免验证」都算不上，
/// 它只会让人以为「这里有个待验证的示例」。`text` 才是诚实的话：
/// **这是示意，不参与任何验证。**
///
/// 这是「壳归壳」（`AGENTS.md` §3）在「壳开原语」上的具体形状：
///
/// | 谁 | 负责什么 |
/// |---|---|
/// | `legion-core` | **知道答案**（纯 `std::env::consts`，零依赖，能单跑） |
/// | 壳（这里） | **只转发**（翻译：core 类型 → IPC 序列化） |
/// | 前端 | **做判断**（报不报、报哪个字段、怎么分析） |
///
/// ## ⚠️ 别往这里加东西
///
/// 判据（阿呆，issue #2）：**壳里出现的第一行 `if` 都要问
/// 「这是格式问题还是业务问题？」** —— 业务就搬出去。
///
/// 反面例子（都不许加进来）：
/// - ❌ `if os == "windows" { 上报成 "win" }`     ← 字段怎么起名是前端的事
/// - ❌ `if !is_telemetry_enabled { return None }` ← 要不要报是前端的事
/// - ❌ 往这里塞 `osVersion` 的平台探测分支        ← 那是 core 的实现细节
#[tauri::command]
fn os_info() -> legion_core::platform::OsInfo {
    legion_core::platform::os_info()
}

/// ⭐ **列出所有 agent** —— 扫 `~/.legion/profiles/` 发现（`legion-core`）。
///
/// ## 这个命令的形状
///
/// 它是**壳该做的样子**：**不含逻辑**，只是「叫 core 干活 + 把结果转出去」。
/// 一行业务判断都没有 —— 目录怎么扫、什么算 agent，全在 core 里（且已单测）。
///
/// ## 为什么返回一个结构体而不是裸数组
///
/// 因为**失败要能表达**。前端不该靠"空数组"猜"是没人还是读不了盘"。
/// （空数组 = **确实还没有 agent**，那是正常状态。）
#[derive(serde::Serialize)]
struct AgentsResult {
    agents: Vec<AgentProfile>,
    /// core 看到的 profiles 根目录 —— 界面上显示出来，方便人确认"它在看哪儿"
    root: String,
}

#[tauri::command]
fn list_agents() -> Result<AgentsResult, String> {
    let store = FsProfileStore::new(default_profiles_root());
    let agents = store.list().map_err(|e| e.to_string())?;
    Ok(AgentsResult {
        agents,
        root: store.root().display().to_string(),
    })
}

/// ⭐ **创建一个 agent**（= 建一个房间）。
///
/// ## 这个命令的形状（同 `list_agents`）
///
/// **不含逻辑**：叫 core 建 + 把结果转出去。校验（id 格式 / 保留名 / 重名 /
/// 标签长度）**全在 core 里**，且已单测。
///
/// ## ⚠️ 为什么校验**不写在壳里**
///
/// 壳里写一遍，前端再写一遍，将来加个 CLI 又写一遍 ⇒ 三份规则慢慢漂移。
/// ⭐ 判据：**校验规则的单一事实源在领域层**，别处只能调它。
/// （前端那份是**即时反馈**用的，不是权威 —— 权威永远在 core。）
///
/// ## ⚠️⚠️ 「创建 agent 不是工具」这条**已经改了**（2026-12-07）
///
/// 原来这里写着（design.md D8）：「创建 agent **不是工具**，是平台 UI 动作
/// ⇒ agent 结构上够不到，不要注册进 PlatformToolset」。
/// 2026-12-07 用户拍了新边界：**agent 要能管伙伴** ⇒ 工具侧有了
/// `legion_agent_create`（执行体 `legion_ides::agent_tool`）。
///
/// ⚠️ 两边**必须走同一个函数**（[`crate::agent_admin::create_profile`]）——
/// 各写一份的后果是「工具建的 agent 不生效、界面建的就正常」，而那种 bug
/// 只有真机上试才知道（#654 就是重载路由表那条断过一次）。
/// 「谁能管伙伴」仍然由**装配层**回答（`AgentService::new` 给不给
/// `agent_admin`）—— 结构上够不到的 agent，工具面里压根没有那四条。
#[tauri::command]
fn create_agent(
    id: String,
    // ⚠️ **昵称必填**（2026-10-25 煊定）：工牌和左栏头像都取它。
    // 不是 `Option` —— 让类型就挡住「不填昵称」这条，别指望前端记得校验。
    nickname: String,
    personality: Option<legion_core::domain::Personality>,
    // ⭐ 三个都可以不传（#649）—— 后端会补平台默认（`agent_admin` 里的
    //    `resolve_new_agent_model`；从本文件搬过去的，实现一字未改）。
    model: Option<String>,
    provider: Option<String>,
    effort: Option<legion_core::local_server::model_routes::ModelEffort>,
) -> Result<AgentProfile, String> {
    // ⭐ **只打包** —— 业务在 `agent_admin::create_profile` 里，工具侧走的是同一个。
    //
    // ⚠️ 那条路必须走 `apply_agent_write`（#654：只写盘不重载路由表 ⇒
    //    新建的 agent 立刻发不出消息，要重启才自愈）—— 现在那条纪律收在一处。
    crate::agent_admin::create_profile(legion_core::ports::AgentDraft {
        id,
        nickname,
        personality,
        model,
        provider,
        effort,
    })
}

/// 让一个 agent 离开 —— ⭐ **移进回收站，不是 `rm -rf`**。
///
/// ## ⚠️ 为什么这条必须是「移走」不是「删掉」
///
/// profile 目录里是 `memory.redb` —— **它的记忆 = 它的人格**，删了不可重建。
///
/// 项目里已有先例：todo 的删除是软删除（可 restore）。这里是同一套思路的
/// 文件系统版：`<profiles>/<id>/` → `<legion>/trash/profiles/<id>-<时间戳>/`。
///
/// 返回回收站里的落点（前端用它说「还能找回来」，但**不显示路径** ——
/// 技术细节不上 UI，见 2026-10-25 煊的判据）。
///
/// ⚠️ 「删 agent 不是工具」那条**也改了**（2026-12-07）：工具侧有
/// `legion_agent_delete`。两边走**同一个函数**（[`crate::agent_admin::delete_profile`]），
/// 所以「不能删总管」这条判据只在一处成立。
///
/// ⚠️ 工具侧还多一条执行体里的「不能删自己」—— 命令这一侧没有调用方身份，那条不适用。
#[tauri::command]
fn delete_agent(id: String) -> Result<String, String> {
    // ⚠️ 组织收尾（`forget_agent_in_org`）在函数里面 —— 不是这里忘了写。
    // ⚠️ 软禁用（#1523）：trash 字段回填的是 profile 目录原位（没进回收站）。
    let removed = crate::agent_admin::delete_profile(&id)?;
    Ok(removed.trash.display().to_string())
}

/// ⭐ **列出被移除的 agent**（软禁用 #1523 的恢复入口数据源）。
///
/// 跟 `list_agents` 是一对：那个只给在编的，这个只给已移除的。
#[tauri::command]
fn list_disabled_agents() -> Result<AgentsResult, String> {
    let store = FsProfileStore::new(default_profiles_root());
    let agents = crate::agent_admin::list_disabled_profiles()?;
    Ok(AgentsResult {
        agents,
        root: store.root().display().to_string(),
    })
}

/// ⭐ **恢复一个被移除的 agent**（软禁用 #1523）。
///
/// 清掉 `enabled=false` 标记 + 重载路由表，然后发 `domain:changed(agents)`
/// 让前端重扫名单并重新预热 host（走跟启动同一条路，不造第二条）。
#[tauri::command]
fn restore_agent(id: String, app: tauri::AppHandle) -> Result<(), String> {
    crate::agent_admin::restore_profile(&id)?;
    change_events::emit_domain_changed(&app, "agents", change_events::ChangedBy::Agent);
    Ok(())
}

/// ⭐ **改昵称** —— 纯显示层，可改（#360 后续）。
///
/// ## 哪些字段可改（2026-11-20 拆成两类）
///
/// | 字段 | 可改 | 为什么 |
/// |---|---|---|
/// | `nickname` | ✅ | **纯显示层**，不进 system prompt |
/// | `tags`（评价） | ✅ | **用户对它的看法**，人当然能改自己的看法（#772，走 `update_agent_tags`） |
/// | `id` | ❌ | 它是身份（记忆里那句自我介绍还是旧 id） |
/// | 四轴 | ❌ | 从固定枚举里挑，是**骨架**；改它没有天然边界（#772 煊拍板锁死） |
///
/// ⚠️ 这条是查过代码的，不是推测：`system_prompt_for()` 用的是 `spec.id()`，
/// **从头到尾没读 nickname**（`crates/legion-ides/src/host.rs`）。
///
/// ## 形状（同 `create_agent`）
///
/// **不含逻辑**：叫 core 改 + 把结果转出去。校验（非空 / 人存在 / **保住 personality**）
/// 全在 core 里，且已单测（含「改昵称不能弄丢人格」那条）。
///
/// ⚠️ 「不是工具」那条**改了**（2026-12-07）：工具侧是 `legion_agent_update`。
/// 两边走同一个函数（[`crate::agent_admin::update_profile`]）——
/// 它会**一次路由表重载**把所有改动写下去，而不是这里改一次、那里再改一次。
#[tauri::command]
fn update_agent_nickname(id: String, nickname: String) -> Result<AgentProfile, String> {
    crate::agent_admin::update_profile(
        &id,
        legion_core::ports::AgentPatch {
            nickname: Some(nickname),
            ..Default::default()
        },
    )
}

/// ⭐ **换头像**（或清除：传 `null`）。
///
/// ## 形状（同 `update_agent_nickname`）
///
/// **不含逻辑**：叫 core 改 + 把结果转出去。校验（人存在 / 保住昵称和人格）
/// 全在 core 里，且已单测。
///
/// ## 为什么要过 core 的 `write_meta_patched` 而不是在这里直接写 toml
///
/// `legion.toml` 是**整文件覆盖**写的，里面同时装着 nickname / personality / avatar。
/// 在这里手写一遍「读 → 改 → 写」，漏一个字段就是**静默清空别人的昵称和人格**。
/// 那是 core 的职责，壳里不该有第二份实现（同 `update_agent_nickname` 的判据）。
///
/// ⚠️ 2026-12-07 工具侧开放了建/改/删，但**头像这一格故意不给**
/// （`AgentPatch` 里没有 avatar）：头像是一份嵌套 JSON（path + 眼睛 + 颜色），
/// 让 agent 拼它等于让它画头像 —— 人想要就自己在界面上换。
#[tauri::command]
fn update_agent_avatar(
    id: String,
    avatar: Option<legion_core::domain::AvatarSpec>,
) -> Result<AgentProfile, String> {
    let store = FsProfileStore::new(default_profiles_root());
    store.update_avatar(&id, avatar).map_err(|e| e.to_string())
}

/// ⭐ **改音色偏好**（#1510）—— 工牌上男♂/女♀ Toggle 用它落盘。
///
/// ## 形状（同 `update_agent_avatar`）
///
/// 不含逻辑：叫 core 改 + 把结果转出去。走 `write_meta_patched`，
/// 所以**不会弄丢昵称 / 人格 / 头像**（校验和保字段都已在 core 单测）。
///
/// ## ⚠️ 为什么不过 `agent_admin::update_profile`
///
/// 跟 `avatar` 同理：`AgentPatch` 故意不含 voice —— 工具侧 `legion_agent_update`
/// 不该让 agent 改自己的声音，那是人在工牌上定的。UI 专用，直接走 store。
#[tauri::command]
fn update_agent_voice(
    id: String,
    voice: Option<legion_core::domain::Voice>,
) -> Result<AgentProfile, String> {
    let store = FsProfileStore::new(default_profiles_root());
    store.update_voice(&id, voice).map_err(|e| e.to_string())
}

/// ⭐ **改备注标签**（2026-12-14）—— 用户给伙伴贴的一句话，纯展示、**不进 system prompt**。
///
/// ## 形状（同 `update_agent_voice`）
///
/// 不含逻辑：叫 core 改 + 把结果转出去。走 `write_meta_patched`，
/// 所以**不会弄丢昵称 / 人格 / 头像 / 音色 / 模型**。
/// 字数（≤200 码点）、人存在、空串清除这些校验和保字段全在 core 里，且已单测。
///
/// `note: null` = 清除备注（不是设成空字符串），语义同 `update_agent_avatar(null)`。
#[tauri::command]
fn update_agent_note(id: String, note: Option<String>) -> Result<AgentProfile, String> {
    let store = FsProfileStore::new(default_profiles_root());
    store.update_note(&id, note).map_err(|e| e.to_string())
}

/// ⭐ **改评价标签**（issue #772）—— 用户对它的看法，可改。
///
/// ## 形状（同 `update_agent_nickname` / `update_agent_avatar`）
///
/// **不含逻辑**：叫 core 改 + 把结果转出去。校验（个数 / 码点 / 空标签 / 人存在）
/// 和「不能弄丢四轴」全在 core 里，且已单测。
///
/// ⭐ 空数组 = **清空评价**，合法，不是报错。
///
/// ## ⚠️ 跟 `update_agent_nickname` 同一个坑，还多一层
///
/// `tags` 是 `Personality` 的字段（跟四轴同一个结构体），而 `legion.toml` 是
/// **整文件覆盖**写的。所以必须走 core 的 `write_meta_patched`（读 → 只换 tags → 原子写回），
/// 壳里手写一遍就是**静默清空四轴和昵称**。那是 core 的职责，不该有第二份实现。
///
/// ⚠️ 「不是工具」那条**改了**（2026-12-07）：工具侧 `legion_agent_update` 的
/// `tags` 参数就是这条。同一份实现（[`crate::agent_admin::update_profile`]）。
/// ⚠️ 空数组 = 清空评价，合法。
#[tauri::command]
fn update_agent_tags(id: String, tags: Vec<String>) -> Result<AgentProfile, String> {
    crate::agent_admin::update_profile(
        &id,
        legion_core::ports::AgentPatch {
            tags: Some(tags),
            ..Default::default()
        },
    )
}

/// ⭐ **列出平台工具**（D8 的「平台工具集」）—— legion 自己给 agent 的能力。
///
/// ## 这个命令的形状（同 `list_agents`）
///
/// **不含逻辑**：叫 core 拿工具集 + 把工具列表转出去。
/// 一行业务判断都没有 —— 有哪些工具、叫什么、说明是什么，全在 core 里（且已单测）。
///
/// ## ⚠️ 为什么值得单开一个命令（而不是让前端写死）
///
/// 判据：**工具的定义权在平台，前端只是消费者。**
/// 前端写死 ⇒ 加一条平台工具要改两处，而且快慢通道会漂。
#[derive(serde::Serialize)]
struct PlatformToolsResult {
    tools: Vec<legion_core::ToolDescriptor>,
}

#[tauri::command]
fn list_platform_tools() -> PlatformToolsResult {
    let set = PlatformToolset::legion_default();
    PlatformToolsResult {
        tools: set.tools().to_vec(),
    }
}

// ============ ⭐ 账户（界面 + `legion_account` 工具共用）============
//
// ## 只读
//
// ⚠️ 这里**只有读**。登录 / 退出 / 充值 / 删除账号都**没有命令、也没有工具** ——
// 那是人的动作，agent 结构上够不到（同「改授权表」那条判据）。
//
// ## 数据源现状（2026-11-16 更新）
//
// **已经接上了** —— 启动时把 `DgcAccount` 装成 `AccountSource`（见 setup 里那段）。
// 所以现在：
//
// | 情况 | 界面看到 |
// |---|---|
// | 已登录 | 真余额（dgc 的 `/v1/billing/balance`） |
// | 没登录 / 没 `DGC_BASE_URL` | 「未登录」，余额显示「—」 |
//
// ⚠️ **以前这里写的是「还没有真数据源，一律返回未登录」** —— 那句话现在会骗人。
//
// ⚠️ 用量（`usedToday` / `usedThisMonth`）和设备数**仍然是 None**：
//    dgc 只有 balance 一个接口，不许编。

#[derive(serde::Serialize)]
struct AccountResult {
    account: legion_core::AccountInfo,
}

// ============ ⚠️ 下面这五个命令必须是 `(async)` ============
//
// 不带 `(async)` 的命令属性在 **UI 主线程**上执行。带上 `(async)` 之后，
// 即使函数本身不是 `async`，也会被丢到 tokio 运行时去跑
// （`tauri-macros` 的 `wrapper.rs`：`ExecutionContext::Async` → `async_runtime::spawn`）。
//
// 区别在**网络抖动时用户看不看得见**：这五条都会阻塞地打 dgc
// （`ureq`，`timeout_global` 15 秒），同步版把它们挂在主线程上 ⇒
// 请求慢多久，窗口就僵多久：拖不动、不重绘、点了没反应。
//
// 实测（2026-12-11，`DGC_BASE_URL` 指向一个只 accept、永不回包的 TCP 黑洞）：
// 同步版 `payment_plans` ⇒ `Process.Responding=False` 连续 10 秒，第 11 秒恢复，
// 请求在 15016ms 后报 `timeout: global`；同期 JS 线程照常跑（rAF 每秒 173 帧）
// —— 冻的是主线程，不是渲染。
// 现场症状：切全局代理（港澳节点）后点「购买积分」拉档位卡死；
// 直连基线 152ms，所以好网络下这个洞看不见。
//
// 判据：**凡是会阻塞打网络的命令，一律带 `(async)`**。
// 新增这类命令照抄下面五条的写法，别再写裸的同步属性。

/// ⭐ 读账户信息（`legion_account()` 空参数）。
///
/// 判据（AGENTS.md §4.1）：**界面和 agent 走同一个函数** ——
/// 逻辑在 `legion_core::domain::account::current()`，这里只转发。
///
/// ⚠️ 缓存未命中时会**阻塞打** `/v1/billing/balance` ⇒ 必须 `(async)`（理由见上）。
#[tauri::command(async)]
fn get_account() -> AccountResult {
    AccountResult {
        account: legion_core::domain::account::current(),
    }
}

/// ⭐ **诊断一次「LLM 调用返回 401」到底是什么原因**（#621）。
///
/// 为什么要这条命令：New API 对「**额度耗尽**」和「**key 失效**」返回
/// **完全相同**的 401 `Invalid token`。用户看到那句话会去重新登录，
/// 而 dgc 的 key **永不更换** ⇒ 登录拿回同一把 ⇒ 还是 401 ⇒ **死循环**。
///
/// 判据：**不要见 401 就重取 key**，先问清是什么原因。
///
/// # 返回
///
/// | 值 | 含义 |
/// |---|---|
/// | `Some(QuotaExhausted)` | 余额不足 —— 去充值，重登没用 |
/// | `Some(MirrorLagging)` | 刚充值，网关还没同步 —— 等几秒 |
/// | `Some(KeyInvalid)` | key 真有问题 —— 这才该重新登录 |
/// | `Some(Unknown)` | 诊断不出来 —— 看日志，别瞎猜 |
/// | `None` | 当前数据源不提供诊断（dev 的 `FakeAccount`） |
///
/// ⚠️ **只在出错后才调**：它会打 1~2 个网络请求（余额 + 令牌状态）。
/// 逻辑全在 `legion_core::domain::account::diagnose_llm_auth`，这里只转发。
#[tauri::command(async)]
fn diagnose_llm_auth() -> Option<legion_core::domain::account::LlmAuthIssue> {
    legion_core::domain::account::diagnose_llm_auth()
}

// ============ ⭐ 充值（#655）============
//
// ## ⚠️⚠️ 这里是 IPC 命令，**不是 agent tool** —— 绝不要包成 platform tool
//
// `contract.ts` 里曾写着「充值不是命令也不是工具，那是人的动作，agent
// 结构上够不到」。那句话的**本意是对的**，但把两件事混成了一件：
//
// | | 存在吗 | 谁能用 |
// |---|---|---|
// | **IPC 命令**（下面这三个） | ✅ 必须有 | 界面（用户自己点 dialog） |
// | **platform tool**（agent 可调） | ❌ 绝不能有 | — |
//
// 买积分要弹 dialog、要用户确认金额、要开浏览器 —— 这只能是人的动作。
// 但没有 IPC 命令，界面就没法做这件事（前端拿不到数据也不该自己发 HTTP）。
//
// ⇒ 判据：**IPC 命令存在 ≠ agent 能调**。agent 走 toolset，
//    只要不在这里的 toolset 里注册，它结构上就够不到。
//    这不是纪律，是结构。
//
// ## 为什么不复用 `get_account`
//
// 充值失败必须能说明原因（「钱没有被扣」），而 `get_account` 刻意不返回
// `Result`（界面上没地方放那个错）。形状不同，别硬塞。

/// 读档位列表（`GET /v1/payment/plans`，**免鉴权**）。
///
/// ⚠️ 前端**不要在 onMount 里调** —— 用户不点「购买积分」就不该打这个请求。
#[tauri::command(async)]
fn payment_plans() -> Result<Vec<legion_core::domain::account::PaymentPlan>, String> {
    legion_core::domain::account::payment_plans()
        // ⚠️ 错误要**结构化过桥**：前端靠 `kind` 分流文案
        //    （5xx 可重试 / 401 去登录 / 网络问题……）。
        //    塞成一个字符串，界面就只剩「出错了」一句话。
        .map_err(|e| serde_json::to_string(&e).unwrap_or_else(|_| e.to_string()))
}

/// 下单（`POST /v1/payment/orders`）。
///
/// ⚠️ 只传 `plan_code`。**金额由服务端算** —— 契约 schema 是 `extra="forbid"`，
/// 多传一个字段会被 400 拒。
///
/// 返回里的 `pay_url` 要用**系统默认浏览器**打开
/// （支付宝收银台要输支付密码，内嵌 webview 既不可接受也会被风控拒）。
#[tauri::command(async)]
fn create_payment_order(
    plan_code: String,
) -> Result<legion_core::domain::account::PaymentOrder, String> {
    legion_core::domain::account::create_payment_order(&plan_code)
        .map_err(|e| serde_json::to_string(&e).unwrap_or_else(|_| e.to_string()))
}

/// 查单（`GET /v1/payment/orders/{no}`）—— **轮询这个判断结果**。
///
/// ⚠️ 不要依赖浏览器回跳判成功：回跳只是浏览器回来了，不代表钱到账。
/// 唯一可信判据是这里拿到 `status == paid`。
///
/// ⭐ 拿到 `paid` 时 core 侧会作废余额缓存（实现在 ides 的 `payment_order`），
/// 所以界面拿到 `paid` 后直接 `load()` 就能读到新余额。
#[tauri::command(async)]
fn payment_order(order_no: String) -> Result<legion_core::domain::account::PaymentOrder, String> {
    legion_core::domain::account::payment_order(&order_no)
        .map_err(|e| serde_json::to_string(&e).unwrap_or_else(|_| e.to_string()))
}

// ============ ⭐ 文档（`legion_show` 的载体）============
//
// ## 为什么这几条在 Rust（同 `list_agents` 的形状：**只转发，不判断**）
//
// PDF 标注的读写要直接操作文件字节（跨页对象图 + 编码）。
// 逻辑全在 `legion_core::document`（且已单测），这里只做三件事：
// 收参数 → 叫 core → 转出去。

/// ⭐ **打开一份文档给用户看** —— `legion_show({path})` 的界面落点。
///
/// ⚠️ **一律开副本**：返回的 `editing` 是副本路径，原件永不被改动。
/// 逻辑全在 `legion_core::document::show`（agent 调 tool 走的也是同一个函数）。
#[tauri::command]
fn show_doc(path: String) -> Result<legion_core::document::ShowResult, String> {
    legion_core::document::show(&path).map_err(|e| e.to_string())
}

/// ⭐ 读回当前展示的文档（`legion_show()` 空参数）。
#[tauri::command]
fn read_current_doc() -> Result<Option<legion_core::document::ShowResult>, String> {
    legion_core::document::read_current().map_err(|e| e.to_string())
}

/// ⭐ Phase2 · 右栏投屏开播：attach 到 agent 浏览器，返回 MJPEG URL 给 `<img>`。
///
/// 这是**用户点界面**触发的（不是 agent tool）。重活（连 CDP、等首帧最长 20s）
/// 进线程池，别卡住 IPC 线程 —— 照 `open_external` 的模板。
/// session key 用 agentId：浏览器 per-agent，同一时刻一条投屏流。
#[tauri::command]
async fn cast_start(agent: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let profile = legion_core::Roots::detect().browser_profile(&agent);
        legion_ides::cast_tool::cast_start(&agent, &profile)
    })
    .await
    .map_err(|e| format!("投屏任务执行失败：{e}"))?
}

/// ⭐ Phase2 · 右栏投屏停播：停帧源 + 断开 CDP 连接。**不动浏览器/profile**。
///
/// 切 agent、组件 cleanup 都走这条；用户真正关 tab 时前端另发 `cast_close_tab` 退实例。
///
/// ⚠️ 走线程池：断电时要 `join` 投屏线程（最长 1.5s），同步会卡住 IPC 线程。
#[tauri::command]
async fn cast_close(agent: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || legion_ides::cast_tool::cast_close(&agent))
        .await
        .map_err(|e| format!("停止投屏任务执行失败：{e}"))?
}

/// ⭐ 煊 2026-12-14 · 用户真正关 browser-cast tab ✕：停帧源 + 退出这个 agent 的浏览器实例。
///
/// 只由 tab ✕ 那条线（`closeTabById` 判定是 browser-cast 后）发，切 agent 绝不发这条。
/// 浏览器生命周期据此跟 browser app 对齐（保 profile 登录态）。
#[tauri::command]
async fn cast_close_tab(agent: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let profile = legion_core::Roots::detect().browser_profile(&agent);
        legion_ides::cast_tool::cast_close_and_quit(&agent, &profile)
    })
    .await
    .map_err(|e| format!("关闭浏览器投屏执行失败：{e}"))?
}

/// ⭐ Phase3 · 右栏 toolbar 的导航控制面（spec §5 B）。
///
/// `cmd` 取 `back` / `forward` / `reload` / `navigate`；`navigate` 时 `url` 必填。
/// 解析与补 scheme 在 `legion_ides::cast_control`（可单测），这里只做三件事：
/// 收参数 → 叫 ides → 转出去。
///
/// ⚠️ 重活进线程池：一条命令要 connect CDP + 等 `domcontentloaded`（最长 15s），
/// 同步会卡住 IPC 线程 —— 照 `cast_start` 的模板。
///
/// 返回**导航完成后页面报的 URL**（不是我们请求的），重定向会体现在这里。
#[tauri::command]
async fn cast_nav(agent: String, cmd: String, url: Option<String>) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let profile = legion_core::Roots::detect().browser_profile(&agent);
        let action = legion_ides::cast_control::NavAction::parse(&cmd, url.as_deref())?;
        legion_ides::cast_control::cast_nav(&profile, action).map(|out| out.url)
    })
    .await
    .map_err(|e| format!("导航任务执行失败：{e}"))?
}

/// ⭐ Phase3 · C 阶段：用户在投屏面板的输入（点/滚/打字）回传给 agent 浏览器。
///
/// 用途是帮 agent 处理它搞不定的操作（扫码/验证码/点不准的元素），错峰低频。
/// `event` 是前端按 `object-fit: contain` 算好的输入事件（坐标归一化到 0..1）；
/// 解析 + 真实 viewport 换算 + 发 trusted `Input.*` 全在 `legion_ides::cast_input`。
///
/// ⚠️ 重活进线程池：连 CDP + 读视口 + 发事件，同步会卡住 IPC 线程 —— 照 cast_nav 模板。
#[tauri::command]
async fn cast_input(agent: String, event: serde_json::Value) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let profile = legion_core::Roots::detect().browser_profile(&agent);
        let action = legion_ides::cast_input::InputAction::parse(&event)?;
        legion_ides::cast_input::cast_input(&profile, action)
    })
    .await
    .map_err(|e| format!("输入回传任务执行失败：{e}"))?
}

/// ⭐ Phase3 · E 视口地基：把右栏面板尺寸变成浏览器窗口尺寸。
///
/// 帧 = 浏览器真实视口（投屏是只读 attach）。右栏是竖的、浏览器多半是横的，
/// `object-fit: contain` 只会把一条横带居中（2026-12-11 实测：面板 577×922 vs
/// 帧 512×203，**方向相反**，上下各空 386px）。这里改**真窗口**让帧比例等于面板比例，
/// 前端那个 `contain` 就自然铺满。
///
/// ⚠️ 不开 `Emulation.setDeviceMetricsOverride`（造假视口，阿呆 #1436 反对的那条）：
/// 页面按真实宽度重排，agent 和用户看的仍是同一个真页面（spec §2.6 已签字）。
///
/// ## 参数为什么包含屏幕尺寸
///
/// **无头 Chrome 的 `screen.availWidth/Height` 是虚拟的 800×600**（实测），不是真屏幕。
/// 用它算「窗口能多大」会把所有面板都判成超屏。所以屏幕尺寸由前端（webview 的真实
/// `window.screen`）传进来 —— 前端是这里唯一的真屏幕来源。
///
/// ⚠️ 重活进线程池：一条命令要 connect CDP + 设窗口 + 等 250ms 再读回来校验。
#[tauri::command]
async fn cast_fit(
    agent: String,
    panel_w: f64,
    panel_h: f64,
    screen_w: f64,
    screen_h: f64,
) -> Result<serde_json::Value, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<serde_json::Value, String> {
        let profile = legion_core::Roots::detect().browser_profile(&agent);
        let out = legion_ides::cast_viewport::fit_window(
            &profile,
            legion_ides::cast_viewport::PanelSize {
                w: panel_w,
                h: panel_h,
            },
            legion_ides::cast_viewport::ScreenSize {
                w: screen_w,
                h: screen_h,
            },
        )?;
        // ⚠️ **必须重建投屏**：`setWindowBounds` 一改窗口，Chrome 就把已开的
        // screencast 静默冻死（会话仍 active、不报错、改回去也不恢复）。实测见
        // `legion_ides::cast_tool` 模块头那张表。窗口没真改（`changed=false`）则
        // 一个字不动 —— 别为了「反正重开一下」让画面白闪。
        let cast_url = if out.changed {
            match legion_ides::cast_tool::cast_restart_if_live(&agent, &profile) {
                // 已经改过窗口了，重建失败单独说：不能报成「整个 fit 失败」
                // 那样会让人以为窗口也没对齐。两件事各归各的。
                Some(Err(e)) => return Err(format!("窗口已对齐，但重建投屏失败：{e}")),
                Some(Ok(url)) => Some(url),
                // 没有活跃会话（用户没在看投屏）：不需要重建，也不去碰他的浏览器。
                None => None,
            }
        } else {
            None
        };
        // 返回计划 + **实测**：实测与计划差 > 2px 就是被窗口管理器夹了（clamped），
        // 那时比例不再等于面板、会留黑边 —— 前端据此可以做诊断，不要默不作声地宣称成功。
        Ok(serde_json::json!({
            "viewport": [out.plan.viewport.0, out.plan.viewport.1],
            "actual": [out.actual.0, out.actual.1],
            "note": out.plan.note.as_str(),
            "clamped": out.clamped,
            "chrome": [out.chrome.w, out.chrome.h],
            // 真改了窗口吗（前端据此知道画面会重连一次）
            "changed": out.changed,
            // 重建后的投屏 URL（带新代数）：非空就换 `<img src>`，否则画面停在旧流上
            "castUrl": cast_url,
        }))
    })
    .await
    .map_err(|e| format!("改窗口尺寸任务执行失败：{e}"))?
}

/// ⭐ **用外部浏览器窗口展示一个文件**（HTML 报告 / 任意浏览器能渲染的东西）。
///
/// `--app` 模式：没有地址栏 / 标签栏 / 工具栏 —— 用户看到的只有内容本身。
/// 走 `legion_core::browser`（定位系统浏览器 + 独立 profile + 等 CDP 就绪）。
///
/// ⚠️ 重活进线程池：定位要扫磁盘、等 CDP 要轮询（最长 15s），同步会卡住 IPC。
#[tauri::command]
async fn open_external(path: String) -> Result<legion_core::browser::OpenedBrowser, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let opts = legion_core::browser::OpenOptions::app(&path).window_size(1100, 950);
        legion_core::browser::open(opts).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("后台任务失败：{e}"))?
}

/// ⭐ **在浏览器里打开这一份**（右栏「在浏览器打开」按钮，#914 ②）。
///
/// ## 为什么不复用 `open_external`
///
/// `open_external` 打开的是 **`file://`**。对 `.md` 那意味着浏览器显示**源码**
/// （`# 标题`、`**粗体**` 原样躺在等宽字体里）—— 那正是我们自己做 `MarkdownView` 的原因。
/// PDF 更直接：`file://` 会用系统阅读器，而我们要的是自己的 viewer。
///
/// 所以走 `document::show_external`：它按 `renderer_for` 分两档 URL ——
/// 我们的文件给 `http://127.0.0.1:PORT/doc?file=…&token=…`，其余给 `file://`。
///
/// ## ⚠️ 为什么是「直通」而不是再调一次 `document::show`
///
/// `show()` 会走 `match resolve().mode` —— pdf/md 被算成 `Inline`/`Embedded`
/// ⇒ 又回到右栏 ⇒ 用户点了按钮**什么都没发生**（除了多一个副本）。
/// 这条命令**只**做「开外部窗口」这一件事，不参与展示决策。
///
/// ⚠️ 重活进线程池：`browser::open` 要扫磁盘定位浏览器、轮询 CDP（最长 15s）。
#[tauri::command]
async fn open_in_browser(path: String) -> Result<legion_core::document::ShowResult, String> {
    tauri::async_runtime::spawn_blocking(move || {
        legion_core::document::show_external(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("后台任务失败：{e}"))?
}

/// ⭐ 用**系统默认程序**打开一个文件或链接（用户点了聊天气泡里的附件卡片）。
///
/// ## 跟 `open_external` 的区别（别混用）
///
/// | 命令 | 谁打开 | 用在哪 |
/// |---|---|---|
/// | `open_external` | **我们指定的** Edge（能 CDP、我们管窗口） | legion 自己要控制的窗口 |
/// | `open_with_default`（本命令） | **系统默认程序** | 用户的文件（点附件说"我要打开它"） |
///
/// 判据：用户点一个 pdf 附件，期望的是「用我平时看 pdf 的那个程序」，
/// 不是「legion 再弹一个 Edge 窗口」。
///
/// ⚠️ 传的是**用户可见的路径** ⇒ 路径不存在要**明确报错**，
/// 不能静默失败（用户点了没反应会以为是卡了）。
///
/// ⚠️ **链接和本地文件是两条路，判据在前缀上**：
/// 有 scheme 的（`http://` / `https://` / `mailto:`）走 `open_url`，
/// 其余当本地路径走 `open_path`（先验存在）。
///
/// 为什么把 `mailto:` 也归进来：前端现在把**所有** `<a>` 点击都交到这里
/// （`link-click.ts`），邮件链接也是超链。不归的话它会落到
/// `Path::new("mailto:...").exists()` ⇒ 报「文件不存在」，误导性很大。
#[tauri::command]
async fn open_with_default(path: String) -> Result<(), String> {
    // 链接（http/https/mailto）走 open_url，本地文件走 open_path —— 语义不同，
    // 虽然 opener 内部可能殊途同归，但显式区分便于将来各自加策略。
    const URL_SCHEMES: &[&str] = &["http://", "https://", "mailto:"];
    if URL_SCHEMES.iter().any(|p| path.starts_with(p)) {
        return tauri_plugin_opener::open_url(&path, None::<&str>).map_err(|e| e.to_string());
    }
    if !std::path::Path::new(&path).exists() {
        return Err(format!("文件不存在：{path}"));
    }
    tauri_plugin_opener::open_path(&path, None::<&str>).map_err(|e| e.to_string())
}

/// ⭐ 在系统文件管理器里**定位并选中**这个文件（lightbox 的「在文件夹中显示」）。
///
/// ## 为什么不是「打开所在的文件夹」
///
/// 那就把用户丢到一屏文件里自己找 —— 他要的是「**这个**文件在哪儿」。
/// `reveal_item_in_dir` 会：macOS 在 Finder 里选中它、Windows 用
/// `explorer /select,` 选中它、Linux 走 DBus。三平台都包好了，不用自己写。
///
/// ⚠️ 跟 `open_with_default` 同一条判据：**路径不存在要明确报错**，
/// 静默失败会被当成「卡了」。
#[tauri::command]
async fn reveal_in_folder(path: String) -> Result<(), String> {
    if !std::path::Path::new(&path).exists() {
        return Err(format!("路径不存在：{path}"));
    }
    tauri_plugin_opener::reveal_item_in_dir(&path).map_err(|e| e.to_string())
}

/// ⭐ **批量**判「这些本地路径现在还在不在」（气泡里的文件卡据此决定出不出卡片）。
///
/// ## 为什么是批量，不是逐个
///
/// agent 一条回复常一次交付好几个文件。逐个查 ⇒ N 次 IPC，而这条查询发生在
/// **每条消息挂载后**（`attachPathCards`），流式期间还会重扫。一条 10 个路径的
/// 消息就是 10 次往返 —— 卡片会陆续「跳」出来，看得见的抖动。
///
/// ## ⚠️ 返回三态，不是 `bool`
///
/// | 值 | 含义 | 调用方该做什么 |
/// |---|---|---|
/// | `Some(true)` | 在 | 出卡片 |
/// | `Some(false)` | **确定**不在（`NotFound`） | 留成普通链接，点击会明确报「不存在」 |
/// | `None` | **不知道**（权限不足 / 路径过长 / 符号链接环…） | 留成普通链接 |
///
/// 为什么 `None` 必须存在：把「读不了」硬写成 `false`，就是拿一个**假的否定结论**
/// 去驱动 UI —— 文件明明在，用户看到的却是一条普通链接。
/// 判据同 `account.rs` 那条纪律：**不许用 0 冒充不知道**。
///
/// ⚠️ `metadata` 会**跟随符号链接** ⇒ 断链报 `NotFound`，归 `Some(false)`
/// （「那儿没有一个能用的文件」对调用方就是不在，这不算把不知道写成否）。
#[tauri::command]
async fn paths_exist(paths: Vec<String>) -> Vec<Option<bool>> {
    paths.iter().map(|p| probe_one_path(p)).collect()
}

/// 单个路径的三态探测 —— **拆出来是为了能测**（`paths_exist` 是 async，
/// 测它就得起一个 tokio runtime；而它里面一个 `await` 都没有）。
fn probe_one_path(path: &str) -> Option<bool> {
    use std::io::ErrorKind;

    match std::fs::metadata(path) {
        Ok(_) => Some(true),
        Err(e) if e.kind() == ErrorKind::NotFound => Some(false),
        // 权限不足 / 路径过长 / 符号链接环…… 一律“不知道”，**不冒充不在**
        Err(_) => None,
    }
}

/// ⭐ **把一份已存在的文件另存一份**（lightbox 的「下载」；右栏工具栏的「另存为」）。
///
/// 弹系统保存对话框（默认文件名 = `file_name`），用户确认后复制过去。
///
/// ⚠️ 2026-11-25 从 `save_image_as` 改名：它一直是「文件另存」，只是当时
///    唯一的调用方是图片。右栏的「另存为」接上来之后，名字里的 image 会让
///    下一个人以为文档不能走这条路 —— 于是「再写一份」就是第二份实现。
///
/// ## 为什么这里可以直接做（不往 legion-core 放）
///
/// `AGENTS.md` 的判据是「壳里不写业务逻辑」—— 这条还剩**一次 `fs::copy`**，
/// 没有任何判断分支，也不需要领域类型。而保存对话框**必须**拿 `AppHandle`
/// （它绑窗口），放 core 里就得把 tauri 拖进核心 —— 那是更严重的越线。
///
/// ## ⚠️ 用户取消 = `Ok(None)`，不是错误
///
/// 判据跟 `pick_files` 一致：取消是**正常操作**，前端靠判空，不靠 catch。
/// 报成 `Err` 会让前端弹一个「另存为失败」—— 用户只是改主意了。
///
/// ## ⚠️ 不做远程图 / data URL
///
/// 那要先 HTTP 拉取 / base64 解码，是另一条链路。前端已经把这两种情况
/// 的按钮禁用了（见 `$lib/ui/lightbox.ts` 的 `openImageLightbox`）。
#[tauri::command]
async fn save_file_as(
    app: tauri::AppHandle,
    src: String,
    file_name: String,
) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;

    let src_path = std::path::Path::new(&src);
    if !src_path.is_file() {
        return Err(format!("文件不存在：{src}"));
    }

    let picked = tauri::async_runtime::spawn_blocking(move || {
        // ⚠️ 两行不能合成一行：`app.dialog()` 返回**临时值**，`.file()` 借它
        //    —— 合成一行时临时值在语句末就 drop 了（同 `pick_files`）。
        let dialog = app.dialog();
        let builder = dialog.file().set_title("另存为").set_file_name(&file_name);
        builder.blocking_save_file()
    })
    .await
    .map_err(|e| format!("保存对话框异常：{e}"))?;

    let Some(dest) = picked else {
        return Ok(None); // 用户取消
    };
    let dest_path = dest.into_path().map_err(|e| format!("目标路径无效：{e}"))?;

    std::fs::copy(src_path, &dest_path).map_err(|e| format!("复制失败：{e}"))?;
    Ok(Some(dest_path.to_string_lossy().into_owned()))
}

/// ⭐ **把字节流存成文件**（#677）—— 给 mermaid 导 PNG 用。
///
/// ## 为什么不能用 `save_file_as`
///
/// 那个是 `fs::copy(src, dest)` —— **需要一个已经存在的源文件**。
/// 而 mermaid 图是运行时的 DOM `<svg>`，磁盘上根本没有这个东西。
/// 它得先在前端变成 PNG 字节，再交给这里写出去。
///
/// ## 参数为什么是 base64 而不是 `Vec<u8>`
///
/// 普通 command 参数走 JSON：40KB 的 PNG 变成 `[137,80,78,71,…]` 四万个数字。
/// base64 只膨胀 33% 而且是一个连续字符串，序列化代价小一个量级。
///
/// ## 前端能直接给吗
///
/// 能。`canvas.toDataURL("image/png")` 本来就产出 `data:image/png;base64,xxx`
/// —— 前端**只需要把前缀切掉**，多一次编码都不用做。
///
/// ⚠️ 跟 `save_file_as` 同一条契约：**用户取消 = `Ok(None)`**，不是错误。
#[tauri::command]
async fn save_bytes_as(
    app: tauri::AppHandle,
    data_base64: String,
    file_name: String,
) -> Result<Option<String>, String> {
    use base64::Engine as _;
    use tauri_plugin_dialog::DialogExt;

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|e| format!("图片数据解码失败：{e}"))?;

    if bytes.is_empty() {
        return Err("图片数据是空的".to_string());
    }

    let picked = tauri::async_runtime::spawn_blocking(move || {
        // ⚠️ 两行不能合成一行：`app.dialog()` 返回**临时值**，`.file()` 借它（同 `save_file_as`）。
        let dialog = app.dialog();
        let builder = dialog
            .file()
            .set_title("保存图片")
            .set_file_name(&file_name);
        builder.blocking_save_file()
    })
    .await
    .map_err(|e| format!("保存对话框异常：{e}"))?;

    let Some(dest) = picked else {
        return Ok(None); // 用户取消
    };
    let dest_path = dest.into_path().map_err(|e| format!("目标路径无效：{e}"))?;

    std::fs::write(&dest_path, &bytes).map_err(|e| format!("写入失败：{e}"))?;
    Ok(Some(dest_path.to_string_lossy().into_owned()))
}

/// ⭐ 把工作台 `ui/update-model-context` 报来的二进制附件（图 / 音频 / resource blob）
/// 落盘，返回**绝对路径**（#1668 后续）。
///
/// 前端拿到路径后写进快照文本（`![工作台图片](/abs/path)` / `工作台音频：…`）——
/// 下一轮 `<perception>` 里看到的是**路径**，agent 想看自己 `legion_vision`、
/// 想听自己 `legion-asr`。不把 base64 灌进 prompt（2026-12-20 用户定的口径）。
///
/// `mime_type` 只用于**没有魔数可认**的格式（音频 / 文本）—— 走 core 的白名单，
/// 不拿来直接拼文件名；魔数认得出的一律以魔数为准。
///
/// ⚠️ 跟 `save_bytes_as` 不一样：**不弹保存框**。这是 App 自己报上来的，
///    没人坐在那里点对话框 —— 直接落进附件区（跟着 `prune_attachments` 的保留期走）。
#[tauri::command]
fn save_workbench_blob(data_base64: String, mime_type: Option<String>) -> Result<String, String> {
    use base64::Engine as _;

    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data_base64.as_bytes())
        .map_err(|e| format!("附件数据解码失败：{e}"))?;
    let root = legion_core::paths::Roots::detect().attachments();
    legion_core::attachment_store::save_workbench_blob(&root, &bytes, mime_type.as_deref())
        .map_err(|e| format!("工作台报来的附件落盘失败：{e}"))
}

/// 判断一个文件该用哪种方式展示（`inline` = 内置 viewer / `external` = 浏览器窗口）。
#[tauri::command]
fn show_mode(path: String) -> String {
    match legion_core::document::show_mode_for(&path) {
        legion_core::document::ShowMode::Inline => "inline".to_string(),
        legion_core::document::ShowMode::Embedded => "embedded".to_string(),
        legion_core::document::ShowMode::External => "external".to_string(),
    }
}

/// 读文档基本信息（页数 / 大小）。
#[tauri::command]
fn doc_info(path: String) -> Result<legion_core::document::DocInfo, String> {
    legion_core::document::annotations::info(&path).map_err(|e| e.to_string())
}

/// ⭐ 读 PDF 原始字节 —— 给前端 pdf.js 渲染用。
///
/// ⚠️ 返回 `tauri::ipc::Response`（**二进制**，不是 JSON）——
/// 28MB 的 PDF 走 JSON 会变成几十 MB 的数组文本，慢到不可用。
#[tauri::command]
fn read_doc_file(path: String) -> Result<tauri::ipc::Response, String> {
    let bytes = std::fs::read(&path).map_err(|e| format!("读文件失败：{e}"))?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// 读这份文档里所有标注（含用户在 Edge / Acrobat 里画的）。
#[tauri::command]
fn read_doc_annotations(path: String) -> Result<Vec<legion_core::document::DocAnnotation>, String> {
    legion_core::document::annotations::read(&path).map_err(|e| e.to_string())
}

/// 写入一条高亮（**会改文件**），返回写入后的全部标注。
///
/// ⚠️ 放进线程池：重写 28MB 文件 + 解析对象图是**几百毫秒**级的事，
/// 同步命令会卡住 IPC（界面像死了一样）。挪走是**调度**，不是业务。
#[tauri::command]
async fn add_doc_highlight(
    path: String,
    highlight: legion_core::document::NewHighlight,
) -> Result<Vec<legion_core::document::DocAnnotation>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        legion_core::document::annotations::add_highlight(&path, &highlight)
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("后台任务失败：{e}"))?
}

// ============ ⭐ MCP 管理（工作台那一路）============
//
// ## 为什么这几条命令必须是命令（不能前端直连）
//
// 2026-10-16 实测：**stdio 型 server 前端物理上连不上** ——
// 管道 fd 属于 spawn 它的进程，webview 是独立进程，够不到。
// 而 stdio 正是本地 MCP 的主流形态（`npx xxx`）。
//
// ⇒ 连 MCP server 这件事**只能在 Rust**。前端从此只做两件：
//   ① 渲染 View（iframe）② 收发 `ui/*` 消息。
//
// ⚠️ 每条命令都**只做三件事**：拿锁 → 叫 core 干活 → 把结果转成前端形状。
// 一行业务判断都没有（哪些 server / 起没起 / 工具有哪些，全在 core，且已单测）。

/// 把一次 `McpManager` 操作挪到**线程池**跑。
///
/// ⚠️ 为什么必须挪：MCP 握手可能是**几秒**的事（`npx` 要下载、进程要起）。
/// 同步命令会**卡住 IPC**（界面像死了一样）。
///
/// （这是**生命周期/调度**，不是业务 —— 壳该做的。）
async fn with_mcp<T, F>(state: &tauri::State<'_, PlatformState>, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&mut McpManager) -> Result<T, String> + Send + 'static,
{
    let mcp = state.mcp.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut m = mcp.lock().map_err(|e| format!("MCP manager 锁坏了：{e}"))?;
        f(&mut m)
    })
    .await
    .map_err(|e| format!("后台任务失败：{e}"))?
}

/// 同 [`with_mcp`]，但**不替你把锁拿上** —— 递给闭包的是那个 `Arc`。
///
/// ⚠️ 为什么需要两种（#812）：有些操作里面包着一次**真往返**
/// （`tools/call`、读 UI 资源、启动时的 spawn + 握手）。
/// 那些操作拿全程锁的话，一个 server 不吭声就把全平台搭进去。
/// 它们得自己在**锁外**跑慢的那一段 —— 于是得拿到 `Arc` 而不是「已经上了锁的 `&mut`」。
///
/// 用得对的标准：闭包里调的是 `call_tool_shared` / `read_ui_shared` /
/// `start_one_shared` 这类 helpers，**不是 `m.xxx()`**。
async fn with_mcp_shared<T, F>(state: &tauri::State<'_, PlatformState>, f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce(&Arc<Mutex<McpManager>>) -> Result<T, String> + Send + 'static,
{
    let mcp = state.mcp.clone();
    tauri::async_runtime::spawn_blocking(move || f(&mcp))
        .await
        .map_err(|e| format!("后台任务失败：{e}"))?
}

/// 登记一个 MCP server 的配置（**不启动**）。
///
/// ⚠️ 配置从哪来是个**未决问题**（todo: `mcp-config-store`）——
/// 骨架期先由前端把 demo 配置灌进来，链路先通。
#[tauri::command]
async fn register_mcp_server(
    config: McpServerConfig,
    state: tauri::State<'_, PlatformState>,
) -> Result<(), String> {
    with_mcp(&state, move |m| {
        m.register(config).map_err(|e| e.to_string())
    })
    .await
}

/// ⭐⭐ **装一个 MCP server**（写盘 → 注册 → 握手）—— issue #798。
///
/// # 为什么这是一个新命令，不是改 `register_mcp_server`
///
/// 两者差的不只是几步：
///
/// | | 写盘 | 注册 | 握手 | 谁用 |
/// |---|---|---|---|
/// | `register_mcp_server` | ❌ | ✅ | ❌ | 骨架期的 demo 灌数据 |
/// | `install_mcp_server` | ✅ | ✅ | ✅ | 界面上的「安装」 |
///
/// # ⚠️ 它跟 `with_mcp` 的差别：**故意不持锁**
///
/// `with_mcp` 的闭包拿的是 `&mut McpManager`（锁住的）。而 install 里那步
/// 握手最长 30 秒 —— 持锁就是「装一个坏 server ⇒ HUD / 别的 agent 的 attach
/// 全堵 30 秒」（issue #464）。
///
/// ⇒ 只把 `Arc` 和 `Roots` clone 出来，锁的拿放全交给 `legion_core::mcp::install`
/// 内部那三段式（短锁 → 锁外握手 → 短锁）。**壳不参与锁的编排**，
/// 否则同一条纪律就有两份实现。
#[tauri::command]
async fn install_mcp_server(
    app: tauri::AppHandle,
    req: legion_core::mcp::install::InstallRequest,
    state: tauri::State<'_, PlatformState>,
) -> Result<legion_core::mcp::install::Installed, String> {
    let mcp = state.mcp.clone();
    let roots = state.roots.clone();
    let out = tauri::async_runtime::spawn_blocking(move || {
        install_result_for_webui(legion_core::mcp::install::install(&mcp, &roots, req))
    })
    .await
    .map_err(|e| format!("后台任务失败：{e}"))?;

    // ⭐ 装完（成功含「需要登录」那种）→ 让当前窗口重拉 server 清单（#1691）。
    //    core install() 返回前已握手 + adopt，前端 loadInstalled() 拉到的 tools 是就绪的。
    //    前端 InstallDialog 自己也会 loadInstalled()，这里是幂等冗余 + 覆盖别的窗口。
    change_events::mcp_changed(&app, change_events::ChangedBy::User);
    out
}

/// ⭐ webui 的「装成功」比 core 的 `install()` 宽一层：**配置写盘 + 注册就成了**。
///
/// core 的 `InstallError::Handshake{auth:Some}` 说的是「握手没过」，这对 agent 那条路
/// 是对的（它要知道「工具面还没拿到」）。但对人点「安装」来说那一步的 401 不是「装失败」
/// —— 是要登录。所以在这里翻译成一条带结构化 `needsAuth` capability 的 `Installed`，
/// 让对话框直接走成功回执并跳「已安装」展开，而不是把 RFC 9728 那堵文字墙拍到用户脸上。
///
/// 判据是 `auth: Some`（类型层，不匹文案）；capability 用 core 现成的
/// `from_auth_challenge` 投影，跟列表页那条出口同源（同一个事实两个出口会不一致）。
/// 其余真正的失败（写盘 / 注册 / 非登录握手错）原样返回错误字符串，行为不变。
fn install_result_for_webui(
    r: Result<legion_core::mcp::install::Installed, legion_core::mcp::install::InstallError>,
) -> Result<legion_core::mcp::install::Installed, String> {
    match r {
        Ok(installed) => Ok(installed),
        Err(legion_core::mcp::install::InstallError::Handshake {
            id,
            path,
            reason,
            auth: Some(challenge),
        }) => Ok(legion_core::mcp::install::Installed {
            id,
            toml: path,
            replaced: false,
            tool_count: 0,
            tools: Vec::new(),
            capability: Some(CapabilityOutcome::from_auth_challenge(&challenge, &reason)),
            warnings: Vec::new(),
        }),
        Err(e) => Err(e.to_string()),
    }
}

/// ⭐ **读一份已有配置的磁盘原样**（`${secret:x}` **不展开**）—— 给「设置」编辑态。
///
/// # ⚠️⚠️ 它返回的 `env` / `headers` 是**引用形式**（`"${secret:gitea}"`）
///
/// 这不是疏忽，是**唯一正确的形态**：编辑保存要把这份写回盘，
/// 展开过的写回去就是明文 token 落盘（2026-11-15 事故）。
///
/// 由此推出两条：
///
/// | 从哪读 | 能不能给编辑用 |
/// |---|---|
/// | 本命令（`loader::read_raw`） | ✅ 引用还在 |
/// | `listMcpServers` / `load_one`（展开过） | ❌ 真 token |
///
/// ⇒ 编辑表单**只能**走这里填。用错了不会有报错，只会静默把 token 写进文件。
///
/// ⚠️ 反过来说清代价：用户自己在 toml 里写的是**明文**的话，这里也会原样返回明文。
/// 那是他自己写的、住在他自己的盘上，要改就得能看见。
#[tauri::command]
fn read_mcp_server_config(
    id: String,
    state: tauri::State<'_, PlatformState>,
) -> Result<McpConfigView, String> {
    let roots = &state.roots;
    // ⚠️ 扫，不拼路径 —— 归属规则只有 `config_path` 一个出口，
    //    而它要 cfg（鸡生蛋）⇒ 用 `find_config`（跟加载同一套目录 + 同一套 id 算法）
    let (path, owner) = legion_core::mcp::loader::find_config(roots, &id)
        .ok_or_else(|| format!("找不到 {id} 的配置文件（运行时注册的 server 没有文件可改）"))?;
    let (cfg, warnings) = legion_core::mcp::loader::read_raw(&path, owner.as_deref())?;
    // ⚠️ 早期日志一句，让人排查时能看出「读的是原样那份」
    if !warnings.is_empty() {
        eprintln!("[legion] 读 {id} 的配置：{warnings:?}");
    }
    Ok(McpConfigView {
        id: cfg.id,
        name: cfg.name,
        owner: cfg.owner,
        transport: cfg.transport,
        toml: path.display().to_string(),
    })
}

/// ⭐⭐ **改一份已有配置**（写盘 → 注册 → 握手）—— 「设置」按钮。
///
/// 跟 `install_mcp_server` 同一条纪律：**壳不参与锁的编排**，
/// `spawn_blocking` + 把 `Arc` 交给 core（它内部三段式：短锁 → 锁外握手 → 短锁）。
/// 理由见 `install_mcp_server` 那段 —— 握手最长 30 秒，持锁就堵全平台（#464）。
#[tauri::command]
async fn update_mcp_server(
    req: legion_core::mcp::install::UpdateRequest,
    state: tauri::State<'_, PlatformState>,
) -> Result<legion_core::mcp::install::Installed, String> {
    let mcp = state.mcp.clone();
    let roots = state.roots.clone();
    tauri::async_runtime::spawn_blocking(move || {
        legion_core::mcp::install::update(&mcp, &roots, req).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("后台任务失败：{e}"))?
}

/// ⭐⭐ **删掉一个 server**（配置进回收站 + 摘注册 + 清开关记录）—— "#798 最后一件"。
///
/// # ⚠️ 它比 disable 多做三件事
///
/// | | disable | remove |
/// |---|---|---|
/// | 停进程 | ✅ | ✅ |
/// | 摘 attach | ✅ | ✅ |
/// | 配置文件 | **留着** | **移进回收站** |
/// | 注册表 | 留着 | **摘掉** |
/// | `mcp-state.json` | **写入**一条 | **删掉**那条 |
///
/// # ⚠️ 顺序：core 管前四步，`forget_server` 这一步在壳里
///
/// `forget_server` 住 `legion-ides` 的 `McpRegistry` —— core 不认识它
/// （那是 agent 的挂载表，不是 MCP 机制）。所以跟 `set_mcp_server_enabled`
/// 一样，这一步由壳做。
///
/// ⚠️ **绑在 core 之后**：core 里那步失败（文件移不动 / 锁中毒）时，
/// 配置其实还在，不该先把 agent 手里的挂载摘掉 —— 那会让「删失败」
/// 变成「东西还在，但我的 agent 用不了了」。
///
/// # ⚠️ 它可能要握手最长 30 秒吗
///
/// 不要。删只 `shutdown`（收进程，不等握手）—— 所以这里**可以直接
/// `with_mcp`**，跟 `install` / `update` 不同。真卡住的是 spawn / 连接，
/// 而删除不连。
#[tauri::command]
async fn remove_mcp_server(
    app: tauri::AppHandle,
    id: String,
    state: tauri::State<'_, PlatformState>,
    agents: tauri::State<'_, agent_cmds::AgentState>,
) -> Result<legion_core::mcp::install::Removed, String> {
    let registry = agents.get()?.mcp_registry();

    // ⚠️ **不用 `with_mcp`**：那个闭包拿的是 `&mut McpManager`（已经握着锁），
    //    而 core 的 `remove` 要 `&Arc<Mutex<_>>` —— 它内部要**分两次短锁**
    //    （收进程 / 摘注册），中间夹着移文件那步不该在锁里做。
    //    同 `install` / `update`：壳不参与锁的编排。
    let mcp = state.mcp.clone();
    let roots = state.roots.clone();
    let id_for_core = id.clone();
    let out = tauri::async_runtime::spawn_blocking(move || {
        legion_core::mcp::install::remove(&mcp, &roots, &id_for_core).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("后台任务失败：{e}"))??;

    // 摘 attach —— **在 core 成功之后**（失败时别动 agent 手里的东西）
    let n = registry
        .lock()
        .map_err(|_| "注册表锁中毒，摘不掉 attach".to_string())?
        .forget_server(&id);
    if n > 0 {
        eprintln!("[legion] remove {id}：摘掉了 {n} 个 agent 的 attach");
    }

    // ⭐ 删完 → 让当前窗口重拉 server 清单（#1691）。
    change_events::mcp_changed(&app, change_events::ChangedBy::User);
    Ok(out)
}

/// 列出注册表（有哪些 server + 各自状态 + 就绪时的工具/界面资源）。
#[tauri::command]
async fn list_mcp_servers(
    state: tauri::State<'_, PlatformState>,
) -> Result<Vec<McpServerView>, String> {
    // ⚠️ roots 要先 clone 出来 move 进去 —— `with_mcp` 的闭包是 `'static`
    let roots = state.roots.clone();
    with_mcp(&state, move |m| {
        // ⭐⭐ **先跟磁盘对账**（#524，2026-11-15）—— 改了 `~/.legion/mcp/x.toml`
        // 不用重启。
        //
        // # 为什么放在 `list` 里（而不是 watch / 定时）
        //
        // 煊 2026-11-14 定的：「list 的时候刷一下就可以，不需要真的 watch file change 那么重」。
        // 而且 watch 有个回环：`install` 自己写 toml → watcher 触发 → 又刷一次 ——
        // 要防它就得做防抖 + 区分「我写的」和「用户写的」。**为了一个懒刷新引进一整套状态机。**
        //
        // 对账天然绕开：磁盘是唯一真值，读的时候比一下。
        //
        // # ⚠️ 代价：`changed` 会收掉旧进程
        //
        // 配置改了就得重连，那是对的。但**只在真的变了时才发生** ——
        // `sync_from_disk` 逐条比内容（`same_content`），没变就什么都不做。
        // 所以正常刷新是零成本（就多扫一遍 8 个小文件）。
        let sync = legion_core::mcp::loader::sync_from_disk(m, &roots);
        report_sync(&sync);

        Ok(m.list()
            .into_iter()
            /*
             * ⭐ **在飞多少**（#858）—— 每次 `list` 现问一次。
             *
             * ⚠️ 这里能安全地调 `m.in_flight_of(sid)`：`list()` 刚把注册表的
             * 条目借出来（都是 `&m`），`in_flight_of` 也是 `&self` —— 两个共享借用
             * 共存是合法的。**别为了“早点拿”把 `list()` 换成 `clone()`**：
             * `McpServerConfig` 里带展开后的 env（真 token），拷来拷去没好处。
             */
            .map(|(sid, cfg, st)| {
                let f = m.in_flight_of(sid);
                view_of(cfg, st, &roots, f)
            })
            .collect())
    })
    .await
}

/// 把一次对账的结果打到日志。
///
/// # ⚠️ 为什么只在有事时打
///
/// `list` 是界面刷新时反复调的 —— 没事也打一行就是刷屏，
/// 而**刷屏的日志跟没有日志一样**（没人会去翻 200 行「无变化」）。
///
/// # ⚠️⚠️ `eprintln!` 在打包版看不见
///
/// legion 的 stdout / stderr 都指向 `/dev/null`（实测 `lsof -p <pid>`：`1u /dev/null`、
/// `2u /dev/null`）。⇒ 这里只能保证 **dev 时终端能看见**。
/// 要让打包版也能查，得接 `write_log` —— 而 `PlatformState` 里现在没有 log 句柄。
/// **这是个已知缺口，不是“已经做好了”。**
fn report_sync(sync: &legion_core::mcp::loader::SyncReport) {
    if sync.is_empty() {
        return;
    }
    // ⚠️ `removed` 要说清「我们没删」—— 不然看到这行的人会以为 server 被卸了
    if !sync.removed.is_empty() {
        eprintln!(
            "[legion] MCP 配置消失 {}（保留在注册表里，要真删请用 remove）：{}",
            sync.removed.len(),
            sync.removed.join(", ")
        );
    }
    if !sync.added.is_empty() {
        eprintln!(
            "[legion] MCP 新发现 {}：{}",
            sync.added.len(),
            sync.added.join(", ")
        );
    }
    if !sync.changed.is_empty() {
        eprintln!(
            "[legion] MCP 配置变了 {}（已重连）：{}",
            sync.changed.len(),
            sync.changed.join(", ")
        );
    }
    for f in &sync.load.failed {
        eprintln!("[legion] MCP 对账失败 {}：{}", f.path.display(), f.reason);
    }
    for w in &sync.load.warnings {
        eprintln!("[legion] MCP 对账警告 {}：{}", w.path.display(), w.message);
    }
}

/// ⭐ **启动**一个 server（spawn 子进程 / 建 HTTP 连接）并握手 —— 然后返回它的能力面。
///
/// 前端拿到 `tools` / `uiResources` 就能：挂图标、开工作台、读界面。
#[tauri::command]
async fn start_mcp_server(
    id: String,
    state: tauri::State<'_, PlatformState>,
) -> Result<McpServerView, String> {
    let roots = state.roots.clone();
    with_mcp_shared(&state, move |mcp| {
        // ⚠️ spawn + 握手最长 30 秒，**在锁外**做（见 `start_one_shared`）
        legion_core::mcp::manager::start_one_shared(mcp, &id).map_err(|e| e.to_string())?;
        // 起完再取一次视图（此时状态已是 Ready，带上了工具/资源）—— 极短，只读注册表
        let m = mcp.lock().map_err(|e| format!("MCP manager 锁坏了：{e}"))?;
        let (sid, cfg, st) = m
            .list()
            .into_iter()
            .find(|(sid, _, _)| *sid == id)
            .ok_or_else(|| format!("刚启动就找不到了：{id}"))?;
        let f = m.in_flight_of(sid);
        Ok(view_of(cfg, st, &roots, f))
    })
    .await
}

/// ⭐⭐ **打开 / 关掉一个 MCP server**（#473 / S2）—— 界面上那个开关。
///
/// # 四步，顺序不能换
///
/// ```text
/// ① 改内存（manager.set_enabled）      ← 失败就整体失败，什么都没动
/// ② 落状态（`mcp-state.json`） ← 失败要说清「内存改了但盘没改」
/// ③ 停进程（set_enabled 内部做）        ← 关掉时
/// ④ 连带 detach（registry.forget_server）← 关掉时
/// ```
///
/// ## ⚠️ 为什么 ④ 不能省
///
/// 关掉之后进程没了，但**注册表里还挂着一条指向死 server 的记录** ⇒
/// agent 的 schema 里那几个工具还在，调它报错。
///
/// 那是**假可用**（煊 2026-11-14 原话：「disable 必须连带 detach，
/// 否则 agent 手里留着指向死进程的工具，比不可用更危险」）。
///
/// ## ⚠️ 为什么打开时不自动 attach
///
/// `enable` 是**人的**开关（这台机器跑不跑），`attach` 是 **agent 的**意图
/// （我要不要用）。人打开 ≠ 所有 agent 立刻都挂上 —— 那是两件事（#314 §11.2）。
///
/// 但**要顺带 start**：界面上「开着但进程没起」看着像坏了。
/// start 失败**不算 enable 失败**（配置已经对了，进程可以后来再起），
/// 如实写进返回的 `error` 里。
#[tauri::command]
async fn set_mcp_server_enabled(
    app: tauri::AppHandle,
    id: String,
    enabled: bool,
    state: tauri::State<'_, PlatformState>,
    // ⚠️⚠️ **是 `AgentState` 不是 `AgentService`**。
    //
    // `.manage(agent_state)` 管的是 `AgentState`（一个枚举：Ready / Broken），
    // 不是 `AgentService` 本体。写成 `State<'_, AgentService>` **编译能过**
    // （`State<T>` 是运行时解析的），但 invoke 时 Tauri 找不到这个类型 ⇒
    // 命令一调就返回 "state not managed"。
    //
    // 这个 bug 在真机上表现为：点开关 → 转一下 → 什么都不变。
    // 而**单测和 typecheck 都是绿的**（测试不碰 State）。
    agents: tauri::State<'_, agent_cmds::AgentState>,
) -> Result<McpServerView, String> {
    let roots = state.roots.clone();
    let registry = agents.get()?.mcp_registry();

    {
        // ⚠️ 闭包是 `'static`，所以 roots 得 clone 一份进去。
        //    外面那份留着给最后生成 view 用（那边要算 config_present）。
        let roots_for_state = roots.clone();
        let id2 = id.clone();
        with_mcp(&state, move |m| {
            // ① 改内存（关掉时内部会停进程 —— 那是 set_enabled 的事）
            m.set_enabled(&id2, enabled).map_err(|e| e.to_string())?;

            // ② **落状态到 `mcp-state.json`**（2026-11-15 改）
            //
            // # ⚠️⚠️ 这里以前是 `write_config_atomic(&cfg, &roots)`
            //
            // 它把 `set_enabled` 返回的内存那份配置**整份重写回 toml** ——
            // 而那份的 `env` 已经被 `expand_secrets` 展开成真值：
            //
            // ```text
            // 磁盘:  GITEA_ACCESS_TOKEN = "${secret:gitea}"
            // 内存:  40 字节真 token
            // 写回:  GITEA_ACCESS_TOKEN = "……明文 admin token……"  ← 实际发生过
            // ```
            //
            // ⇒ **不再碰配置文件**。开关状态存在 `mcp-state.json`，那个文件
            //   结构上只装 `id -> bool`，**写它不可能泄露凭据** —— 不靠纪律，靠结构。
            //
            // 顺带治好三件事：注释不再丢、字段顺序不再重排、用户手写的格式不再被覆盖。
            //
            // **失败要明说「内存改了、盘没改」** —— 静默跳过的话，
            // 重启后开关会「自己弹回去」，而人以为已经设好了。
            let state_path = roots_for_state.mcp_state();
            let mut st = legion_core::mcp::state::McpState::load(&state_path)
                .map_err(|e| format!("内存里已经改了，但**读不了开关状态文件**：{e}"))?;
            st.set_enabled(&id2, enabled);
            st.save(&state_path).map_err(|e| {
                format!("内存里已经改了，但**写开关状态失败**（重启后会弹回原状）：{e}")
            })?;

            // ③ 关掉 ⇒ 连带 detach（煊 2026-11-14：不然是假可用）
            if !enabled {
                let n = registry
                    .lock()
                    .map_err(|_| "注册表锁中毒，摘不掉 attach".to_string())?
                    .forget_server(&id2);
                eprintln!("[legion] disable {id2}：摘掉了 {n} 个 agent 的 attach");
            }

            // ④ 起进程**不在这里**做 —— 见下面（#812）
            //
            // ⚠️ 原来这里是 `m.start(&id2)`。`start` 要 `&mut self` ⇒ 这一句是在
            //    整把 manager 锁里跑的，而 spawn + 握手最长 30 秒（`CONNECT_TIMEOUT_SECS`）。
            //    用户点一下开关，界面别的 MCP 操作就跟着排 30 秒。
            //    ⇒ 挪到锁外，用 `start_one_shared`（短锁取配置 → 锁外连 → 短锁收编）。
            Ok(())
        })
        .await?
    };

    // ④ 打开 ⇒ 顺带起进程。**失败不算 enable 失败**（配置已经对了），
    //    但要把原因带回去让界面显示在行上 —— 不装作成功。
    let start_err = if enabled {
        let id_for_start = id.clone();
        with_mcp_shared(&state, move |mcp| {
            Ok(
                legion_core::mcp::manager::start_one_shared(mcp, &id_for_start)
                    .err()
                    .map(|e| e.to_string()),
            )
        })
        .await?
    } else {
        None
    };

    let out = with_mcp(&state, move |m| {
        let (sid, cfg2, st) = m
            .list()
            .into_iter()
            .find(|(sid, _, _)| *sid == id)
            .ok_or_else(|| format!("刚改完就找不到了：{id}"))?;
        let f = m.in_flight_of(sid);
        let mut v = view_of(cfg2, st, &roots, f);
        // 打开时没起来 ⇒ 把原因带回去（界面显示在行上，不是装作成功）
        if let Some(e) = start_err {
            v.error = Some(format!("打开了，但进程没起来：{e}"));
        }
        Ok(v)
    })
    .await?;

    // ⭐ 开关变了 → 让当前窗口重拉 server 清单（#1691）。
    //    上面 `start_one_shared` 已完成握手，前端拉到的 tools 是就绪的。
    change_events::mcp_changed(&app, change_events::ChangedBy::User);
    Ok(out)
}

/// 停一个 server（收进程 / 断连接）。配置**留着**（下次还能起）。
#[tauri::command]
async fn stop_mcp_server(id: String, state: tauri::State<'_, PlatformState>) -> Result<(), String> {
    with_mcp(&state, move |m| m.shutdown(&id).map_err(|e| e.to_string())).await
}

/// 调某个 server 的一个工具 —— ⭐ **View 里点的按钮走的就是这条**。
///
/// （View → postMessage → 前端 → **IPC** → Rust(MCP client) → stdio → server）
#[tauri::command]
async fn call_mcp_tool(
    id: String,
    tool: String,
    args: serde_json::Value,
    state: tauri::State<'_, PlatformState>,
) -> Result<serde_json::Value, String> {
    with_mcp_shared(&state, move |mcp| {
        // ⚠️ 这一次可能很久（最长 120 秒，HTTP/stdio 同值）—— 绝不能在整把锁里做。
        legion_core::mcp::manager::call_tool_shared(mcp, &id, &tool, args)
            .map_err(|e| e.to_string())
    })
    .await
}

/// ⭐ 读一份界面资源（`ui://` → HTML）—— **host 要交给 iframe 的就是它**。
///
/// （D11 责任②：发现 + 读出 `ui://` 资源。前端只是把这段 HTML 塞进 iframe。）
#[derive(serde::Serialize)]
struct UiHtml {
    html: String,
    mime: String,
    /// ⭐ `contents[0]._meta.ui`（csp / permissions / prefersBorder）—— 没有就是 `null`。
    ///
    /// 前端拿它给沙箱注入 CSP（`lib/workbench/csp.ts`）并设 iframe 的 allow 属性。
    /// 丢它 ⇒ 真 Excalidraw 的 esm.sh 白名单到不了 Host（阶段 1 硬前提）。
    meta: Option<legion_core::domain::mcp::UiResourceMeta>,
}

#[tauri::command]
async fn read_mcp_ui_resource(
    id: String,
    uri: String,
    state: tauri::State<'_, PlatformState>,
) -> Result<UiHtml, String> {
    with_mcp_shared(&state, move |mcp| {
        // 同样是一次真往返 —— 锁外读
        let u =
            legion_core::mcp::manager::read_ui_shared(mcp, &id, &uri).map_err(|e| e.to_string())?;
        Ok(UiHtml {
            html: u.html,
            mime: u.mime,
            meta: u.meta,
        })
    })
    .await
}

/* ═══════════════════════════════════════════════════════════════════
 * OAuth 授权（#1058 阶段 3a-2）
 *
 * ## 三条命令的分工
 *
 * | 命令 | 干什么 | 改盘吗 | 能每秒调吗 |
 * |---|---|---|---|
 * | `mcp_auth_status` | 问「票在不在」 | ❌ | ✅ （界面轮询它）|
 * | `mcp_begin_auth` | 发起一次 | 成功后写 | ❌ （幂等，但不该白调）|
 * | `mcp_disconnect_auth` | 删票 | ✅ | ❌ |
 *
 * ## ⚠️ 三条都只收 `id`
 *
 * `owner` 和 `prmUrl` 都由**后端自己从权威处读**：
 *
 * | 值 | 权威处 | 为什么不从参数来 |
 * |---|---|---|
 * | `owner` | `McpServerConfig.owner` | 前端的 `view.owner` 是一段**可能过期的**缓存；票落错域（公共 vs 私人）是静默的 |
 * | `prmUrl` | 注册表里的挑战类型（`Ready` 走 `cap.probe`；`Failed` 走 `auth`）| `capability.loginEntry` 是**上一次探测**的结果；拿旧地址去授权会被对方拒 |
 *
 * 拿不到就**报错**，不猜（#1220 删 `resource` 参数的理由）。
 * ════════════════════════════════════ */

// ⚠️ `login_entry_of` 已下沉到 `legion_core::mcp::install::login_entry_of`（#1615）——
//    `legion_mcp action=auth` 也要同一份判断（两个出口各写一遍早晚漂）。
//    这里用上面 import 进来的那个，不再有自己的实现。

/// 先去注册表里把这个 id 的「归属域」弄清楚 —— 三条命令都要它。
///
/// 拿 manager 锁很矩（只遍历内存注册表），但 **`status` / `begin` / `disconnect`
/// 都会读盘** ⇒ 那一部分丢给 `spawn_blocking`，不堵 IPC。
async fn scope_of(
    state: &tauri::State<'_, PlatformState>,
    id: String,
) -> Result<(Scope, legion_core::Roots, AuthCoordinator), String> {
    let ai = state.auth.clone();
    let roots = state.roots.clone();
    // ⚠️ 先拿 id 的副本 —— `with_mcp` 的闭包要 `'static`
    let scope = with_mcp(state, move |m| {
        let (_, cfg, _) = m
            .list()
            .into_iter()
            .find(|(sid, _, _)| *sid == id)
            .ok_or_else(|| format!("注册表里没有 {id}"))?;
        Ok(Scope::from_agent(cfg.owner.clone()))
    })
    .await?;
    Ok((scope, roots, ai))
}

/// ⭐⭐ **这个 server 的票在不在** —— 界面轮询的那一条。
///
/// 五支状态原样返回（`AuthState` 自己带 `#[serde(tag = "state")]`），
/// **不在壳里重新旋一个形状** —— 那就是给真相开两个出口。
#[tauri::command]
async fn mcp_auth_status(
    id: String,
    state: tauri::State<'_, PlatformState>,
) -> Result<AuthState, String> {
    let (scope, roots, auth) = scope_of(&state, id.clone()).await?;
    // 读盘（一个小 JSON）—— 丢线程池，不堵 IPC
    tauri::async_runtime::spawn_blocking(move || auth.status(&roots, &scope, &id))
        .await
        .map_err(|e| format!("后台任务失败：{e}"))
}

/// ⭐⭐ **发起一次授权** —— 界面点「连接」走的就是它。
///
/// ## 立刻返回，不等用户
///
/// `begin` 只做「占位 + spawn 后台线程」（发现链在那个线程里跑），
/// 所以它不阻塞。返回时通常是 `Starting`；一两秒后界面轮询到 `Pending`
/// 才拿到 `authUrl`（那一刻才该开浏览器）。
///
/// ## ⚠️ 幂等
///
/// 已在 `Starting` / `Pending` 就返回现在这个状态，**不重新注册**
/// （重登会再绑一个端口、再开一条等待线程，而回调只会打中其中一条）。
#[tauri::command]
async fn mcp_begin_auth(
    id: String,
    state: tauri::State<'_, PlatformState>,
) -> Result<AuthState, String> {
    let (scope, roots, auth) = scope_of(&state, id.clone()).await?;

    // ① 拿登录入口（短锁）
    let prm = with_mcp(&state, {
        let id = id.clone();
        move |m| {
            let (_, _, st) = m
                .list()
                .into_iter()
                .find(|(sid, _, _)| *sid == id)
                .ok_or_else(|| format!("注册表里没有 {id}"))?;
            login_entry_of(st).ok_or_else(|| {
                format!(
                    "{id} 现在没有登录入口 —— 要登录是 `tools/list` 回 401 时探测到的，\
                     先启动它（让它撞一次 401）再点连接"
                )
            })
        }
    })
    .await?;

    // ② 发起（这里会 spawn 后台线程，不该在 manager 锁里做）
    Ok(auth.begin(&roots, &scope, &id, &prm))
}

/// **断开** —— 删掉落盘的那张票。
///
/// 返回一个 [`DisconnectOutcome`] —— **不是一个 bool**。
///
/// | 字段 | 回答 |
/// |---|---|
/// | `removed` | 本地那张票删了吗（`false` = 本来就没票，**幂等，不是错误**）|
/// | `revocation` | **对方那边撤了吗**（`Revoked` / `NotAttempted` / `Failed`）|
///
/// ## ⚠️ 为什么不能只返回 `removed`
///
/// 「删掉本地票」和「撤销授权」是两件事。只做前一件时，用户以为断开了，
/// 去 provider 的授权列表里一看，`legion` 还挂在那儿 —— 而他不知道去哪删。
///
/// ⚠️ 撤销要打一次网络（RFC 7009），所以整条丢 `spawn_blocking`。
/// 顺序是「先删本地、再尽力撤销」（见 [`legion_core::mcp::oauth::connect`]）。
///
/// ⚠️ 删票之后**旧线程手里的内存副本还在也没关系** —— `OAuthSession` 每次请求现读盘，
/// 下一拍就取不到票了。
#[tauri::command]
async fn mcp_disconnect_auth(
    id: String,
    state: tauri::State<'_, PlatformState>,
) -> Result<legion_core::mcp::oauth::DisconnectOutcome, String> {
    let (scope, roots, auth) = scope_of(&state, id.clone()).await?;
    tauri::async_runtime::spawn_blocking(move || {
        auth.disconnect(&roots, &scope, &id)
            .map_err(|e| e.summary().to_string())
    })
    .await
    .map_err(|e| format!("后台任务失败：{e}"))?
}

/// ⭐⭐ **取消一条在飞的授权** —— `Pending` 那个「取消」按钮。
///
/// ## 它真的会停东西
///
/// 不只是把状态表里的槽删掉，还会**按下去那个取消信号** ——
/// 后台那条线程从 `LoopbackListener::wait` 里立刻退出来，端口跟着释放。
/// 只改状态的话，界面写着「已取消」而端口还占着、线程还活着（最多再等 5 分钟）。
///
/// ## ⚠️ 纯内存操作，不进 `spawn_blocking`
///
/// 它只碰一把 `Mutex` 和一个 `AtomicBool`，比进线程池的调度开销还小。
///
/// ## 返回三分，不是 bool
///
/// `Cancelled`（真停了）/ `NotInFlight`（压根没有在飞的，**幂等**）/
/// `Internal`（我们自己的状态坏了，该报）。压成一个布尔的话，
/// 一个真实的 bug 会安静地表现成「本来就没有在跑的」。
#[tauri::command]
async fn mcp_cancel_auth(
    id: String,
    state: tauri::State<'_, PlatformState>,
) -> Result<legion_core::mcp::oauth::CancelOutcome, String> {
    let (_, _, auth) = scope_of(&state, id.clone()).await?;
    Ok(auth.cancel(&id))
}

/// ⭐⭐ **重启一个 server（收尸 + 重连，不幂等）** —— 授权成功后调它。
///
/// # ⚠️⚠️ 为什么不能用已有的 `start_mcp_server`
///
/// `start_one_shared` 的幂等短路是「**只有 `Ready` 不重建**」
/// （有状态 server 重建 = 清库，那是对的）。
///
/// 可一个「要登录」的 server **恰好就是 `Ready`** ——
/// 握手（`initialize`）通、只有 `tools/list` 回 401。
/// 于是授权成功后调 `startMcpServer` 会走短路：**返回成功，什么都没做**，
/// 而工具依旧取不到。那正是本仓库反复踩的那个坑 ——
/// **调用返回成功 ≠ 你要的事情发生了**。
///
/// 所以这里用 [`legion_core::mcp::manager::restart_dead_shared`]：
/// 它**总是**收尸 + 重连。`legion_mcp action=restart` 走的也是它。
///
/// ## ⚠️ 代价（说清楚，不是零成本）
///
/// 一个健康的 server 被误调时会白白重连一次（毫秒到几秒）。
/// 调用方限在「刚拿到票」那一个边沿上（`shouldReconnect`，有单测）。
#[tauri::command]
async fn mcp_restart_server(
    id: String,
    state: tauri::State<'_, PlatformState>,
) -> Result<McpServerView, String> {
    let roots = state.roots.clone();
    with_mcp_shared(&state, move |mcp| {
        // ⚠️ spawn + 握手最长 30 秒，**在锁外**做（同 `start_mcp_server`）
        legion_core::mcp::manager::restart_dead_shared(mcp, &id).map_err(|e| e.to_string())?;
        let m = mcp.lock().map_err(|e| format!("MCP manager 锁坏了：{e}"))?;
        let (sid, cfg, st) = m
            .list()
            .into_iter()
            .find(|(sid, _, _)| *sid == id)
            .ok_or_else(|| format!("刚重启就找不到了：{id}"))?;
        let f = m.in_flight_of(sid);
        Ok(view_of(cfg, st, &roots, f))
    })
    .await
}

/// ⭐ **启动持久化层** —— 一个 `legion.db` 实例，全应用共用（v6 纪律①）。
///
/// ## 顺序：先建目录，再开库，再迁表
///
/// | 步 | 谁做 | 为什么分开 |
/// |---|---|---|
/// | 目录骨架 | `Roots::ensure_dirs` | 算路径和造目录是两件事（core 的纪律） |
/// | 开库 | `Db::open` | 它**不建父目录** —— 一个函数做一件事 |
/// | 迁移 | `todo::migrate` | 幂等，每次启动无条件调一遍 |
///
/// ## ⚠️ 起不来怎么办
///
/// **不 panic**：数据库坏了不该让整个 app 起不来（用户至少还能看聊天记录以外的东西）。
/// 但**也不静默**：把错误打到 stderr，并且命令调用时会如实返回错误（不是假装成空列表）。
/// 持久化层的两种状态 —— **「坏了」也要能被表达出来**。
///
/// ⚠️ 为什么不干脆用 `Option<Db>`：`Option` 的 `None` 读起来像"还没初始化"，
/// 而这里是"初始化失败了，**原因**是这个"。带着原因，界面才能如实告诉用户。
pub enum TodoDb {
    /// ⚠️ 用 `Arc` 而不是裸 `Db`：**一个实例，模块共用**（v6 纪律①）。
    /// 聊天记录落盘（agent 侧）要拿同一份 —— 再开一个连接就是两份事实源。
    Ready(Arc<Db>),
    Broken(String),
}

impl TodoDb {
    /// 拿 db；坏了就把**原因**抛给前端（而不是假装成空数据）。
    pub fn get(&self) -> Result<&Db, String> {
        match self {
            Self::Ready(db) => Ok(db.as_ref()),
            Self::Broken(e) => Err(format!("待办不可用：{e}")),
        }
    }

    /// 拿 `Arc<Db>`（给需要 `'static` 持有者用，比如 agent 的落盘 hook）。
    ///
    /// ⚠️ 坏了的报错跟 [`Self::get`] **分开写**：这里不是「待办不可用」，
    /// 是「持久化层不可用」—— 两句话对用户的意义不一样。
    pub fn arc(&self) -> Result<Arc<Db>, String> {
        match self {
            Self::Ready(db) => Ok(db.clone()),
            Self::Broken(e) => Err(format!("持久化层不可用：{e}")),
        }
    }
}

/// 启动路径的维护动作 —— **双写**：`stderr`（dev 终端顺手）+ JSONL（release 唯一能看见的地方）。
///
/// # ⚠️ 级别只能是 `Warn` / `Error` —— 写 `Info` 在 release 包里等于没写
///
/// [`LogLevel::default_for_build`] 在 release 是 **`Warn`**，而 [`LogWriter::write`]
/// 第一句就是 `if !self.enabled(level) { return Ok(()) }`。真机实证
/// （`~/.legion/logs/`，2026-12-01 数）：
///
/// | 日志文件 | 行数 | `session_start` | `level=info` |
/// |---|---:|---:|---:|
/// | 11-24 / 11-25 / 11-26 / 11-27 / 11-28 / 12-01（release 包） | 207 / 218 / 1597 / 2003 / 1118 / 2 | **0** | **0** |
/// | 11-29（`cargo tauri dev`，`debug_assertions`） | 1393 | 2 | 182 |
///
/// ⇒ 那几天程序明明跑过（几百上千行 warn），`session_start` 却一条都没有。
/// **所以「换成 `logging` 就完事了」是假的**：写成 `Info`，修完照样搜不到（#1095）。
///
/// 附带后果（同族，另单）：release 包的崩溃哨兵也读不到 `session_start`，
/// `find_crashed_sessions` 只能捡到 dev 会话的遗留。
///
/// # 为什么是枚举而不是 `LogLevel`
///
/// 上面那句「级别只能是 Warn / Error」如果只是**写在注释里**，就守不住：
/// 谁把某个出口改成 `LogLevel::Info`，编译照过、测试照绿（测试自己传 level），
/// 而 release 包里那条日志**又变成 0 条** —— 回到 #1095 原来的形状。
///
/// 所以把可选的级别收成两个值，**从类型上**堵死 `Info`。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StartupLevel {
    Warn,
    Error,
}

impl StartupLevel {
    fn as_log_level(self) -> LogLevel {
        match self {
            Self::Warn => LogLevel::Warn,
            Self::Error => LogLevel::Error,
        }
    }
}

fn say_startup(
    log: &LogWriter,
    session: &str,
    level: StartupLevel,
    msg: String,
    fields: Option<serde_json::Value>,
) {
    eprintln!("{msg}");
    let mut rec = LogRecord::new(LogSource::Rust, level.as_log_level(), msg)
        .with_session(session.to_string());
    if let Some(f) = fields {
        rec = rec.with_fields(f);
    }
    if let Err(e) = log.write(rec) {
        // 日志本身坏了，只剩 stderr 这条路（release 下也没有 —— 但不能静默吞）
        eprintln!("[legion] 维护日志写盘失败：{e}");
    }
}

fn init_db(log: &LogWriter, session: &str) -> Result<Db, String> {
    let roots = legion_core::Roots::detect();
    roots
        .ensure_dirs()
        .map_err(|e| format!("建目录失败（{}）：{e}", roots.data().display()))?;

    // ⭐ **skills 根的现状**（#1034）—— 目录刚建好，正好是唯一能看清「新根空着」
    //    而「旧根还有货」的时刻。
    //
    // ## 为什么非要有这一行
    //
    // `7ed9736` 把 skills 根从产出区搬进数据区，没写迁移代码。换根前
    // `ensure_dirs()` 里就有 `self.skills()` ⇒ 老版本**每次启动**都把旧根建出来，
    // 用户的几十本就装在那儿。换根后这里建的是新根**空壳**、旧根原地不动。
    //
    // 而感知层是「这一组空 ⇒ 一个字都不注入、也不打日志」⇒ 那些机器上
    // `skills` 整段消失，跟「真的一本没装」完全同形，**用户和 agent 都没法发现**。
    //
    // ⇒ 这里补一行日志（常态 info / 残留 warn）。**零行为变化**：不碰感知、不碰渲染。
    //   日志时机安全：`main.rs` 里 `logging_bridge::init` 在 `init_db()` 之前
    //   （subscriber 先装好，这里的事件落得下去）。
    legion_core::paths::log_skills_root(&roots);

    let db = Db::open(&roots.legion_db())
        .map_err(|e| format!("打开数据库失败（{}）：{e}", roots.legion_db().display()))?;

    legion_core::todo::migrate(&db).map_err(|e| format!("todo 迁移失败：{e}"))?;
    // ⭐ 闹钟的表（2026-12-08）—— 同一个库、同一个实例。
    //    ⚠️ 忘这行不会在启动时报错：agent 第一次调 `legion_schedule_*` 才炸，
    //    而且那时错误是 `no such table: schedule_alarm` —— 看起来像工具坏了。
    legion_core::schedule::migrate(&db).map_err(|e| format!("schedule 迁移失败：{e}"))?;
    // ⭐ 聊天记录的表也在这里建 —— 同一个库、同一个实例（v6 纪律①）。
    //    ⚠️ 忘了这行不会立刻报错：agent 一轮跑完后 `append_turn` 才炸，
    //    而且错误被 catch 成一条日志 ⇒ 用户看到的是「历史一直空的」。
    legion_core::chat_log::migrate(&db).map_err(|e| format!("chat 迁移失败：{e}"))?;
    // ⭐ 最近打开文档历史的表（#1468）—— 同一个库、同一个实例。
    //    忘这行：前端 `recordDocOpen` 第一次调用才炸 `no such table`，
    //    而错误被 IPC 转成字符串 ⇒ 用户只看到空的最近列表。
    legion_core::doc_history::migrate(&db).map_err(|e| format!("doc_history 迁移失败：{e}"))?;

    // ⭐ 工具历史的 TTL（#1064）。桌面没有 cron ⇒ 启动时做一次（同 `logging` 的判据）。
    //
    // ⚠️ **必须在 `chat_log::migrate` 之后**：v7 在迁移里把 `tool_calls` 瘦成指针。
    //    在它之前跑 TTL 会让「立墓碑」那一步空转 —— 消息里还带着 `arguments`，
    //    等到流水被删掉之后才轮到读路径踩空。
    //
    // ⚠️ 失败**不拦启动**：清理是维护动作，不是启动的前置条件。
    //    （反例：盘满了、库锁住了 —— 那些情况下把人拦在启动外面更糟。）
    //
    // ⚠️ 删了东西就要**说出来**（stderr + JSONL 双写，见 `say_startup`）：这是用户数据，不能静默。
    //    什么都没删时保持安静（跟 `logging` 的 `Ok(0) => {}` 同口径）。
    match legion_core::chat_log::prune_tool_history_on_startup(&db) {
        Ok(None) => say_startup(
            log,
            session,
            StartupLevel::Warn,
            format!(
                "[legion] 工具历史 TTL 关闭（{}={:?} —— 0/负数/解析不了都算「关」）",
                legion_core::chat_log::TOOL_TTL_ENV,
                std::env::var(legion_core::chat_log::TOOL_TTL_ENV).ok()
            ),
            None,
        ),
        Ok(Some((_, st))) if st.is_empty() => {}
        Ok(Some((days, st))) => say_startup(
            log,
            session,
            StartupLevel::Warn,
            format!(
                "[legion] 工具历史 TTL {days} 天：删流水 {} 条 / 参数立碑 {} 条 / 结果立碑 {} 条（cutoff {}）",
                st.tool_calls_deleted, st.messages_marked, st.results_tombstoned, st.cutoff
            ),
            Some(serde_json::json!({
                "days": days,
                "toolCallsDeleted": st.tool_calls_deleted,
                "messagesMarked": st.messages_marked,
                "resultsTombstoned": st.results_tombstoned,
                "cutoff": st.cutoff,
            })),
        ),
        Err(e) => say_startup(
            log,
            session,
            StartupLevel::Error,
            format!("[legion] 工具历史 TTL 清理失败（不影响启动）：{e}"),
            None,
        ),
    }

    // ⭐ 历史图片压缩成无损 WebP（#1083）。
    //
    // 为什么在这里、为什么阻塞：真库 481 张 release 构建实测 **2.2～2.7 秒**（首跑）/
    // **0.1～0.2 秒**（稳态：没东西可转时只扫一遍）
    // （`image` crate 是纯 Rust，比 libwebp 快两个数量级）⇒ 阻塞在启动上可以接受。
    // ⚠️ 早先这里写的「0.6 秒」**复现不出来，已作废**（详见 `chat_log.rs` 同处注释）。
    //    #1088 里我只改了 `chat_log.rs` 那处，漏了这一处 —— 同一个错数留在启动路径的
    //    注释里，下一个读它的人（包括我自己）会再信一次。
    // ⚠️ 若哪天改成 libwebp 去求那个 60.4%（现在是 31.4%），这一步会变成 9 分钟 ——
    //    **那时就必须挪到后台线程**，不能留在启动路径上。
    //
    // ⚠️ 必须在 `chat_log::migrate` 之后（parts 列得存在），同 TTL 的理由。
    //
    // ⚠️ 失败**不拦启动**：同 TTL，压缩是维护动作，不是启动的前置条件。
    //    什么都没改时保持安静（`is_empty`）。
    match legion_core::chat_log::shrink_images_on_startup(&db) {
        Ok(None) => say_startup(
            log,
            session,
            StartupLevel::Warn,
            format!(
                "[legion] 历史图片压缩关闭（{}={:?}）",
                legion_core::chat_log::IMAGE_WEBP_ENV,
                std::env::var(legion_core::chat_log::IMAGE_WEBP_ENV).ok()
            ),
            None,
        ),
        Ok(Some(st)) if st.is_empty() => {}
        Ok(Some(st)) => say_startup(
            log,
            session,
            StartupLevel::Warn,
            format!(
                "[legion] 历史图片转无损 WebP：改 {} 条消息 / 转 {} 张 / 跳过 {} 张（转完变大）/ 失败 {} 张；base64 {} → {}（省 {}，{:.1}%）",
                st.messages_touched,
                st.images_converted,
                st.images_skipped_bigger,
                st.images_failed,
                st.bytes_before,
                st.bytes_after,
                st.saved(),
                if st.bytes_before == 0 {
                    0.0
                } else {
                    st.saved() as f64 / st.bytes_before as f64 * 100.0
                }
            ),
            Some(serde_json::json!({
                "messagesTouched": st.messages_touched,
                "imagesConverted": st.images_converted,
                "imagesSkippedBigger": st.images_skipped_bigger,
                "imagesFailed": st.images_failed,
                "bytesBefore": st.bytes_before,
                "bytesAfter": st.bytes_after,
                "saved": st.saved(),
            })),
        ),
        Err(e) => say_startup(
            log,
            session,
            StartupLevel::Error,
            format!("[legion] 历史图片压缩失败（不影响启动）：{e}"),
            None,
        ),
    }
    // ⭐ 会话附件（贴图）的过期清理（#1097）。
    //
    // 贴图以前落系统临时目录、交给 OS 清 —— 实测 103 个里 28 个不可预期地没了，
    // 而且没人能说清是哪一天、因为什么。现在落 `~/.legion/attachments/<日期>/`，
    // 保留期自己管：到期删掉整天的目录，不涨。
    //
    // ⚠️ **只动磁盘，不碰 `chat_message`**：图没了之后那段 markdown 仍指向
    //    一个不存在的文件，渲染侧 `img-fallback.ts` 把它降级成「文件已失效」占位。
    //    反过来（去改消息正文）就是**篡改历史**，而且不可逆 —— 用户哪天把
    //    保留期调大也回不来了。
    //
    // ⚠️ 失败**不拦启动**：同 TTL / WebP，清理是维护动作。
    // ⚠️ 删了东西就要说出来（同 TTL 的口径，双写见 `say_startup`；#1095 已修）。
    match legion_core::attachment_store::prune_attachments_on_startup(&roots.attachments()) {
        None => say_startup(
            log,
            session,
            StartupLevel::Warn,
            format!(
                "[legion] 附件清理关闭（{}={:?}）",
                legion_core::attachment_store::ATTACHMENT_TTL_ENV,
                std::env::var(legion_core::attachment_store::ATTACHMENT_TTL_ENV).ok()
            ),
            None,
        ),
        Some((_, st)) if st.is_empty() => {}
        Some((days, st)) => say_startup(
            log,
            session,
            StartupLevel::Warn,
            format!(
                "[legion] 附件清理 {days} 天：删 {} 天目录 / {} 个文件 / {} 字节（cutoff {}，失败 {} 天）",
                st.days_removed, st.files_removed, st.bytes_freed, st.cutoff, st.failures
            ),
            Some(serde_json::json!({
                "days": days,
                "daysRemoved": st.days_removed,
                "filesRemoved": st.files_removed,
                "bytesFreed": st.bytes_freed,
                "failedDays": st.failures,
                "cutoff": st.cutoff,
            })),
        ),
    }

    // ⭐ 传呼中心的四张表（#817）。
    //
    // ⚠️ 跟上面 chat_log 完全是同一个坑：忘了这行**不会立刻报错** ——
    //    `send_msg` 一调才报 `no such table: mail_thread`，而那个错会
    //    包在工具返回里交给 agent，看起来像「工具坏了」。
    //
    // ⚠️ 这里**只管建表**。泵（投递循环）不在这里起 —— 它是「后台线程」，
    //    按本文件顶那一段「壳归壳」的判据不该出现在壳里。
    legion_mail::schema::migrate(&db).map_err(|e| format!("mail 迁移失败：{e}"))?;

    Ok(db)
}

mod agent_admin;
mod agent_cmds;
mod asr_cmds;
mod audit_cmds;
/// ⭐ 登录四条 IPC 的 Rust 侧（issue #594）—— 契约在前端 `lib/ipc/contract.ts`。
///
/// ⚠️ 它**不属于** `agent_cmds`：`agent_cmds` 管的是「agent 怎么拿到凭据」，
/// 这里管的是「用户怎么拿到登录态」—— 两者共用 `DgcAccount`，但入口完全不同。
mod auth_cmds;
/// ⭐ **开机自启动**（#1719）—— 设置 → 通用 最顶上第一张卡（开关读写走官方 autostart 插件）。
mod autostart_cmds;
mod change_events;
/// ⭐ 剪贴板平台原语（文件 / 图片 / 文本）—— 粘贴附件走这条路，见文件头注释。
mod clipboard_cmds;
mod doc_presenter;
/// ⭐ 保存对话框 + 落盘（issue #334）—— 见文件头：为什么它在壳里而不在 core。
mod file_cmds;
/// ⭐ 快捷键配置的 IPC 转发（业务在 `legion_core::hotkeys`）。
mod hotkey_cmds;
mod logging_bridge;
/// ⭐ **模型选择的 IPC**（#612）—— 输入框那两个选择器要的 `list_models` / `set_agent_model`。
///
/// ⚠️ 跟 `model_refresh` 分工：那个管**平台默认**，这个管**单个 agent 的选择**。
/// 两条路都落到同一张路由表 ⇒ 「谁决定这个 agent 用哪个模型」只有一处答案。
mod model_cmds;
mod notification_cmds;
/// ⭐ dgc 遥测三端点的壳侧出口（#1557）—— 埋点 / 报错 / 反馈共用（为什么在 Rust 发见文件头）
mod telemetry_cmds;
/// ⭐ todo 改完通知界面（2026-12-03 阶段三）—— 见文件头：为什么它住在壳里。
mod todo_notifier;
mod tts_cmds;
// ⭐ 闹钟改完通知界面（2026-12-08）—— 跟 `todo_notifier` 同一个缺口、同一条纪律。
mod schedule_notifier;
// ⭐ MCP 装/卸后通知界面刷启动台（#1691）—— 跟 `todo_notifier` 同一条纪律。
mod mcp_notifier;
// ⭐ MCP 通道装配的判据（#1229）—— 纯函数，判据能测。
mod mcp_mail_channels;
// ⭐ agent 开浏览器后让界面亮出投屏口（A 方案）—— 跟 `todo_notifier` 同一条纪律。
mod browser_notifier;
// ⭐ 电脑操控活跃检测（#1688）—— 顶部指示条的壳那一半（轮询读数 + 全局鼠标钩子）。
mod desktop_activity_cmds;

/// ⭐ **组织关系（总管 / 部门）的 IPC**（#1102）。
///
/// ⚠️ 它跳两个 store：`org.toml` 记「谁是总管」、`profiles/` 记「有没有这个人」。
/// 只读前者会得到一个可能指向死人的 id —— 具体见文件头。
mod org_cmds;

/// ⭐ **provider → 已解析的凭据**（#487 / #622）。
///
/// # ⚠️⚠️ 为什么它是独立函数，不是 `main()` 里的闭包
///
/// 它要在**两个时机**跑：
///
/// | 时机 | 为什么 |
/// |---|---|
/// | 启动时 | custom provider（用户自己配的 key）不需要登录，启动就该能用 |
/// | **登录成功后** | dgc 那条这时才拿得到凭据（#622）|
///
/// 写两份必然漂 —— 两份「dgc 登录了没」的判断会在不同时刻得出不同答案，
/// 表现为「上游用一组凭据、模型清单用另一组」。
///
/// # 返回
///
/// **有凭据的** provider 列表（顺序 = `providers.toml` 的顺序）。
/// 空列表 = 一条都没有（首次安装、还没登录）—— 那是**合法状态**。
///
/// # ⚠️ dgc 那条拿不到凭据时**跳过，不是报错**
///
/// 「还没登录」不是故障。真把它当错误，首次安装的用户一启动就看见一堆红字。
/// 调用方（`Server::sync_llm_providers`）拿到空表时自己会吭声（503 那条日志）。
pub(crate) fn resolve_provider_sources(
    data_root: &std::path::Path,
) -> Vec<legion_core::model_catalog::ProviderSource> {
    use legion_core::credentials::CredentialSource as _;
    let prov_list = legion_core::providers::load(data_root)
        .map_err(|e| eprintln!("[providers] ⚠️ providers.toml 读不了：{e}"))
        .ok()
        .flatten()
        .unwrap_or_else(legion_core::providers::default_list);

    // ⚠️⚠️ **不能直接遍历 `prov_list`**（#646）。
    //
    // `providers.toml` 存在时，`load()` 给的就是**文件里那几条**（整体替换，
    // 不是追加）—— 于是用户为了用 BYOK 加一条 magpie，dgc 就没了。
    // 而模型清单那边（`available-models`，走登录态）照常给 dgc 的模型
    // ⇒ 用户能选到一个**永远发不出去的模型** ⇒ 502。
    //
    // ⇒ 过 [`legion_core::providers::with_platform_entries`]：dgc 恒在最前。
    let entries = legion_core::providers::with_platform_entries(&prov_list);

    let mut out = Vec::new();
    let secrets_dir = data_root.join("secrets");

    for p in &entries {
        match p.kind {
            // dgc：凭据来自登录态（运行时换的临时 sk）
            legion_core::providers::ProviderKind::Dgc => {
                match legion_ides::dgc_account::DgcAccount::from_env() {
                    Ok(acc) if acc.is_signed_in() => match acc.llm_credentials() {
                        Ok(c) => out.push(legion_core::model_catalog::ProviderSource {
                            id: p.id.clone(),
                            base_url: c.base_url,
                            api_key: c.api_key,
                            // dgc 的模型清单由平台下发，不用手工清单
                            manual_models: Vec::new(),
                        }),
                        // ⚠️ 这条以前是静静吞掉的 —— 而它的现象就是「菜单里有 dgc 的模型、
                        //    但一发就 502」，排障时会往网络/网关方向查半天。
                        Err(e) => eprintln!(
                            "[providers] ⚠️ 已登录但拿不到 dgc 的凭据（{e}）⇒ 云端模型这次发不出去"
                        ),
                    },
                    // 没登录不是错 —— 首次安装的用户就是这样。
                    _ => {}
                }
            }
            // custom：凭据来自 provider 自己（明文 key 或 secrets/，二选一 —— #630）
            legion_core::providers::ProviderKind::Custom => {
                let Some(base) = p.base_url.clone() else {
                    continue;
                };
                // ⚠️ 取 key 的判据**只在 `ProviderEntry::resolve_api_key` 一处**。
                //    以前这里是手写的 `read_from(&secrets_dir, &secret)`，
                //    而 `legion-ides/src/account.rs` 里另有一份 ——
                //    两份分叉的现象是「装配用了一个 key、拉清单用了另一个」。
                match p.resolve_api_key(&secrets_dir) {
                    Ok(Some(key)) => out.push(legion_core::model_catalog::ProviderSource {
                        id: p.id.clone(),
                        base_url: base,
                        api_key: key,
                        // ⭐ 手工模型清单（#902）：火山这类数据面没有 `/models` 的上游
                        //    只能靠它 —— 不给传下去，用户填了也白填。
                        manual_models: p.models.clone().unwrap_or_default(),
                    }),
                    // 「本来就没配 key」—— `validate` 已拦，这里是防御
                    Ok(None) => {}
                    // ⚠️ 这里跟 `account.rs` 不同：那边要报错（它是兜底路径，
                    //    拿不到就得明确失败）；这边是**一条 provider 失败不影响其它**，
                    //    所以只吭一声就跳。
                    Err(msg) => eprintln!("[providers] ⚠️ {msg} ⇒ 跳过"),
                }
            }
        }
    }
    eprintln!(
        "[providers] 目录 {} 条（dgc 恒在）⇒ 拿到凭据的：{:?}",
        entries.len(),
        out.iter().map(|s| s.id.as_str()).collect::<Vec<_>>()
    );
    out
}

/// ⭐ `legion://` 深链（2026-12-22）—— 系统 URL protocol 注册 + URL 队列（给前端 `deep_link_take` 取）。
mod deeplink;
/// ⭐ 授信名单的 IPC 转发（#1283）—— 投影 / 打标都在 `legion_mail::trust`，壳里只转。
mod mail_contact_cmds;
/// ⭐ **平台模型清单的刷新**（#612）—— 拿 JWT 拉 `available-models`，
/// 把 `default_model` 填进路由表。
///
/// ⚠️ 它会调两次：server 起来之后一次、**登录成功之后再一次**。
/// 只调一次就是 #609 那个坑（启动时判死、之后永不更新）——
/// 而默认模型的来源恰恰是「登录 + 网络」，启动那一刻两者都可能没就绪。
mod model_refresh;
/// ⭐ 偏好设置的 IPC 转发（业务在 `legion_core::preferences`）。
mod pref_cmds;
/// ⭐ MCP hub 产品页 iframe 预览的动态临时放行（守卫命中即放行，其余外链照旧拦）。
mod preview_nav;
/// ⭐ 后台任务的 IPC 转发（业务在 `legion_core::processes`，issue #571）。
///
/// ⚠️ 这个文件之前不存在 —— `processes` 从 #495 起就只服务 agent 工具，
/// UI 一直没有入口（`invoke_handler` 里一条 `process_*` 都没有）。
mod process_cmds;
/// ⭐⭐ **模型供应商设置页的 IPC 转发**（#614）—— 业务在 `legion_core::providers`。
///
/// ⚠️ 三条硬约束写在文件头：key **绝不回前端**、保存后**热更 router 不重启**、
/// 测试连接**不落盘**、删 provider **不删 `secrets/`**。
mod providers_cmds;
/// ⭐ 退出确认 —— 拦 Cmd+Q，先问一句再退（见文件头：为什么必须在 Rust 侧）。
mod quit_guard;
/// ⭐ MCP 订阅源 + hub 缓存的转发（#355 P2）
mod registry_cmds;
/// ⭐ 首次运行 seed 一个默认伙伴（随机英文名，会成为总管）（2026-12-22）—— 新装用户不用先建第一个 agent。
mod seed;
/// ⭐ 单实例守卫（2026-12-12）—— 只允许一个 legion 进程；隔离验证实例走逃生舱。
mod single_instance;
/// ⭐ `/` 技能补全面板的 IPC（#4 阶段 2）—— 数据源跟感知块同一份。
mod skill_cmds;
// ⭐ 「设置 → 开源许可」的数据源（#1587）—— 读 resource 里的 THIRD-PARTY-NOTICES.md
mod license_cmds;
mod todo_cmds;
/// ⭐ 系统托盘（2026-12-12：关窗=隐藏、左键显示、菜单退出）—— 见文件头三条判据。
mod tray;
// ⭐ 闹钟的 IPC 转发（2026-12-08）。
//
// ⚠️ 这个文件跟 `todo_cmds` 同一条纪律：**只转发，不判断**。
// 左边栏「闹钟」入口要能真的点开，缺的就是这几个命令。
/// ⭐ 最近打开文档历史的 IPC 转发（#1468）—— 只转发，去重/裁剪/排序全在 core。
mod doc_history_cmds;
mod schedule_cmds;
/// ⭐ **自更新**（#700 S4b）—— 检查 / 下载 / 安装。
///
/// ⚠️ 为什么在壳不在 core：`install()` 要**退出/重启进程**、`pkexec` 弹的是
/// 这个进程的父窗口 —— core 不依赖 tauri，也没有「进程」这个概念。
mod update_cmds;
/// ⭐ **「你的消息」用户通知中心**（#1467）—— 只读地把 user@legion.local 的已投递信
/// 转成前端卡片列表数据，一行业务判断都没有（全在 legion-mail）。
mod user_messages_cmds;
/// ⭐ 视频站的封面 + 标题（#719 第二刀）—— **纯翻译**，业务在 `legion_core::video`。
mod video_cmds;
// ⭐ 微信 iLink 的绑定入口（扫码登录 / 绑定状态 / 解绑）—— 2026-11-29
//
// ⚠️ 它跟 `agent_cmds::start_weixin_loops` 是一对：那个负责**用** token
//    （进程启动时的装配），这个负责**拿** token（用户扫码）。两件事的失败
//    形态完全不同，混在一起会让「登录失败」和「adapter 起不来」共用一条日志。
/// ⭐ **webhook 接收端点**（#1534）—— Gitea / CI POST 进来 → 传呼 inbox。
///
/// ⚠️ 它是个**独立 listener**（不是 `local_server` 的一部分）：
/// `local_server` 只绑 127.0.0.1，而 Gitea / runner 在别的机器上。
/// 业务全在 `legion_core::webhook` + `legion_ides::webhook_inbox`，
/// 这里只做「启动时起一次 + IPC 转发」。
mod webhook_cmds;
mod weixin_cmds;

/// 建主窗口 —— **并且在 webview 层把导航拦死**。
///
/// # 为什么窗口不在 `tauri.conf.json` 里声明了（2026-10-31）
///
/// 因为**必须挂 `on_navigation`**，而它只在 [`tauri::WebviewWindowBuilder`] 上
/// —— config 声明的窗口挂不了（`tauri::Builder` 上没有这个 hook，
/// 只能构建期设，建完再设不行）。
///
/// ⇒ 把窗口从 config 挪到代码。**配置参数一个都没丢**，见下面逐行对应。
/// （先例：IDES 也是代码建窗口，它的 `app.windows` 同样是空的。）
///
/// # ⚠️ 为什么必须拦
///
/// legion 是**单页应用**，而 webview 的**默认行为是允许导航**。
/// 任何没被前端拦住的跳转，都会：
///
/// ```text
/// 点一个链接 → webview 真的去加载那个页面 → legion 界面被整个换掉
/// ```
///
/// ⇒ 用户看到的是「点一下链接，legion 没了」，而且**回不来**
/// （地址栏都没有，没法后退）。
///
/// ## 前端拦了不够吗
///
/// 不够。`link-click.ts` 只覆盖「**左键点击 md 里的 `<a>`**」这一条路径：
///
/// | 路径 | 前端拦得住吗 |
/// |---|---|
/// | 左键点 md 里的链接 | ✅ |
/// | 中键点击 | ❌ |
/// | 右键「在新标签页打开」 | ❌ |
/// | JS `location.href = ...` | ❌ |
/// | 拖拽链接进窗口 | ❌ |
/// | `interactive={false}` 时（拦截根本没挂） | ❌ |
///
/// ⇒ 前端是**功能实现**（决定去哪），这里是**安全网**（保证出不去）。
///
/// # 判据：只放行「本来就在 legion 里的」URL
///
/// ```text
/// tauri://localhost / http://tauri.localhost   ← 生产：legion 自己的资源
/// http://localhost:1420                        ← 开发：vite
/// ```
///
/// ⚠️ **别的方案「拦外链、放内链」是反的** —— 白名单要写「内链长什么样」，
/// 因为内链只有 2-3 个，外链无穷多。写成黑名单必然漏。
fn build_main_window(app: &tauri::App) -> tauri::Result<tauri::WebviewWindow> {
    use legion_core::logging::{LogLevel, LogRecord, LogSource};
    use tauri::Manager;

    let is_dev = cfg!(debug_assertions);
    // ⚠️ clone 一份日志句柄进闭包 —— 壳里没有 `tracing`（只有 core 有），
    //    而 `eprintln!` 在 release 下用户看不到 ⇒ 要进日志文件。
    let log = app.state::<logging_bridge::AppLog>().0.clone();
    // ⭐ 动态放行集合的句柄 —— 跟 IPC 命令拿到的是同一个 Arc（见 preview_nav）。
    //    ⚠️ 必须 deref 后 clone **内部 Arc**：直接 .clone() 克隆的是 State<'_,T>
    //    （生命周期绑 app），闭包要 'static 会报 borrowed data escapes。
    let preview_nav_allow = (*app.state::<preview_nav::PreviewNavAllowlist>()).clone();
    // ⚠️ 这份是给下面「关浏览器加速键」用的：`log` 会被 `on_navigation` 的闭包
    //    `move` 走（见下面 `log.write`）—— 不先 clone 一份，后面 borrow after move。
    #[cfg(windows)]
    let keys_log = log.clone();

    let builder = tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
        // ↓ 以下对应原来 tauri.conf.json 的 app.windows[0]
        .title("legion")
        .inner_size(1280.0, 800.0)
        // ⭐ 最小窗口 **840 × 560**（v18，煊 2026-11-10 拍板）。
        //
        // 这不是「限制用户」，是把「三档」变成**完整的**三档：
        // 没有下限时，窗口能被拖到 100px 宽 —— 那是一个「比小档还小」的**第四态**，
        // 界面在那一档没有任何合理表达，却得为它单独设计（或者干脆崩）。
        //
        // ## ⚠️ 为什么从 480 提到 840（v17 → v18）
        //
        // v17 取 480 = 小档聊天最小可读宽（375）+ 图标栏（56）+ 边距 ——
        // **只算了「放得下」，没算「好不好用」**。煊在慢通道拖到 480~640 实测：
        // 那一档里抽屉一开就占满、聊天区只剩一条缝，**没有任何一件事能好好做**。
        //
        // 840 = **medium 下界（641）+ 左栏图标（56）+ 边距（20）+ 余量**，
        // 也正好是 M3 的 `expanded` 门槛 —— 到这一档才有「边看边干」的空间。
        // ⇒ 判据：**下限该定在「最小可用」，不是「最小放得下」。**
        //
        // ⚠️ 后果：`small` 档（< 641）在真窗口里**够不到**了。
        //    但 CSS/单测里那一档**必须留着** —— 它仍是「窗口被拖到极限」时的兜底形态
        //    （比如将来做移动端 / 嵌入式 / 浏览器调试），且单测直接测 `tierOfWindow`。
        //
        // 560 是竖向：够放下「抬头 + 一轮对话 + 输入框」，再矮就只剩滚动条。
        .min_inner_size(840.0, 560.0)
        .resizable(true)
        .on_navigation(move |url| {
            // ⭐ MCP hub 预览的第三方 homeUrl 由前端在挂 iframe 前经 IPC 注册。
            //    命中就放行（等价于 11-26 放行 srcdoc 的手法，只是 URL 是运行时集合）。
            //    ⚠️ 只在白名单判 false 时兜底放行 —— 内链逻辑一行没动。
            let ok = preview_nav_allow.allows(url) || navigates_within_legion(url, is_dev);
            if !ok {
                // ⚠️ 这条 warn 要留：用户报「点链接界面没了 / 点了没反应」时，
                //    它是唯一能说明「哪一次跳转被拦下」的证据。
                let _ = log.write(
                    LogRecord::new(
                        LogSource::Rust,
                        LogLevel::Warn,
                        format!("拦下 webview 导航（不让外部页面顶掉 legion 界面）：{url}"),
                    )
                    .with_fields(serde_json::json!({ "url": url.as_str(), "dev": is_dev })),
                );
                // 终端也打一份 —— dev 时最方便（日志文件要翻）
                eprintln!("[legion] 拦下导航：{url}");
            }
            ok
        });

    /*
     * ⭐⭐ **露原生标题栏**（2026-11-11 用户拍板）
     *
     * ## 为什么改回来
     *
     * 原来是 `Overlay` + `hidden_title(true)`：原生标题栏藏起来，红绿灯**浮在 HTML 上**。
     * 配合当时 `AppShell.svelte` 里那个自带 `data-tauri-drag-region` 的 `.titlebar`，
     * 看着像“自绘标题栏 + 左边红绿灯”（网易云那种）。
     *
     * 2026-11-11 的 shadcn 重构把 `AppShell` 退休了，那个 `.titlebar` 一起没了
     * ⇒ **窗口拖不动、双击也没法放大**（用户："这次重构把 titlebar 搞没了"）。
     *
     * 用户最后拍板：**干脆露原生算了**。
     *
     * ## 这么改的好处（比自绘拖拽带强在哪）
     *
     * | | 自绘拖拽带 | 原生标题栏 |
     * |---|---|---|
     * | 拖动 | 要自己铺 `data-tauri-drag-region` | 系统自带 |
     * | 双击放大 | 同上（同一属性） | 系统自带 |
     * | 红绿灯避让 | 要自己算位置、生怕盖住内容 | 布局自动给它留位 |
     * | 全屏 / 缩放 / 双击行为 | 自己跟苹果的习惯对 | **就是苹果自己** |
     * | 以后改布局 | 可能又把它碰掉 | **碰不到** |
     *
     * 最后一条是决定性的：自绘那套每次改布局都可能再丢一次（这次就是这么丢的），
     * 原生标题栏是**结构性的**，碰不到。
     *
     * ## 代价
     *
     * 顶部多 28px 系统灰带，侧栏不再“顶到窗口边”——
     * 这是 macOS 标准窗口模样（Finder / Safari / Xcode 都这样）。
     */
    #[cfg(target_os = "macos")]
    let builder = builder.title_bar_style(tauri::TitleBarStyle::Visible);

    let builder = match debug_webview_args() {
        Some(args) => {
            // ⚠️ **命中必须可观测** —— 否则「我设了环境变量，为什么端口没开」
            //    只能靠猜。一行 eprintln 的成本，换一次不用怀疑。
            eprintln!("[legion] 🧪 webview 启动参数（来自 {ENV_WEBVIEW_ARGS}）：{args}");
            builder.additional_browser_args(&args)
        }
        None => builder,
    };

    let window = builder.build()?;

    // ⭐ **关掉 WebView2 自带的浏览器加速键**（2026-12-01，煊拍板）
    //
    // F5 重载 / Ctrl+F 页内查找 / Ctrl+P 打印 —— 这些是**浏览器**的行为，
    // 放进桌面应用里没有一个有用：F5 一按，正在输入的内容全丢。
    //
    // ⚠️ **前端拦不住**：`keydown` 到达页面之前就已经被 WebView2 的 controller
    //    吃掉了，`preventDefault()` 对这几个键**根本不生效**（引擎层，不是 DOM 层）。
    //    唯一的开关在 WebView2 的 settings 上，见 [`disable_browser_accelerator_keys`]。
    //
    // ⚠️ **dev 不关**：开发时 F5 硬刷是刚需（vite HMR 偶尔要它救场），
    //    release 里用户没有理由按 F5。跟着 `devtools` 一样按编译模式分。
    #[cfg(windows)]
    if !is_dev {
        let session = app.state::<logging_bridge::SessionId>().0.clone();
        disable_browser_accelerator_keys(&window, keys_log, session);
    }

    Ok(window)
}

/// 关掉 WebView2 自带的**浏览器加速键**（Windows）。
///
/// # 关掉的是什么
///
/// `AreBrowserAcceleratorKeysEnabled = false` 关的是**一整类**键
/// （微软文档 `CoreWebView2Settings.AreBrowserAcceleratorKeysEnabled` 原文）：
///
/// | 关掉 | 不受影响 |
/// |---|---|
/// | `Ctrl+F` / `F3` 页内查找 | `Ctrl+C` / `V` / `X` / `A` |
/// | `F5` / `Ctrl+R` 重载 | `Ctrl+Z` 撤销 |
/// | `Ctrl+P` 打印 | `Home` / `End` / `PageUp` / `PageDown` |
/// | `Ctrl+加` / `Ctrl+减` 缩放 | **`Ctrl+滚轮` 缩放**（走 `IsZoomControlEnabled`，另一个开关）|
/// | `Ctrl+Shift+C` / `F12` devtools | |
/// | 键盘上的**浏览器**前进 / 后退 / 搜索键 | |
///
/// 右边这一列是「移动和文本编辑」类，微软保证它们不受这个开关影响。
///
/// 左边**没有一个该留**：F5 会丢掉正在输入的内容；
/// `Ctrl+F` 弹出来的是 WebView2 的查找条，不是 legion 自己的搜索界面。
///
/// # ⚠️ 为什么不是「只拦 F5 和 Ctrl+F」
///
/// 另一条路是挂 `AcceleratorKeyPressed` 事件、按 `VirtualKey` 逐个放行。
/// 没选它：那个回调要自己管 COM 生命周期（`add_AcceleratorKeyPressed` 拿到 token、
/// 窗口销毁前 `remove_`），**没挂上时是静默失效** —— 用户看到「F5 还能按」，
/// 而代码里没有任何一处知道。用一个设置位换掉一整类「静默失效」，值。
///
/// # ⚠️ 三种结果都留痕，但只有失败是「现场可见」的
///
/// `cast::<ICoreWebView2Settings3>()` 依赖运行时 WebView2 的版本
/// （Settings3 是 1.0.721-prerelease 才有的接口）。老机器上 cast 失败 ⇒
/// 这段代码什么都不会发生。所以三种结果都要能查：
///
/// | 结果 | 日志 | 默认级别（Warn）下能看见 |
/// |---|---|---|
/// | 读回 `false`（成了）| `info`「⌨️ …已关闭」| ❌ 要 `LEGION_LOG=debug` |
/// | 读回 `true`（Set 成功但没生效）| `warn` | ✅ |
/// | 调用报错（cast 不到等）| `warn` | ✅ |
///
/// ⇒ 用户报「F5 还能刷新」时：日志里有 `warn` 就是这段代码的问题；
/// **一条都没有也不是「验过了」** —— 那只是「没报错」，跟「没跑到」长得一样。
/// 真要确认这条链跑到了，`LEGION_LOG=debug` 重启一次看那条 `info`。
///
/// ⚠️ 为什么成功不写成 `warn`：那会把一个正常状态装成异常，
/// 以后真正的 `warn` 就没人看了。
#[cfg(windows)]
fn disable_browser_accelerator_keys(
    window: &tauri::WebviewWindow,
    log: std::sync::Arc<legion_core::logging::LogWriter>,
    session: String,
) {
    use legion_core::logging::LogLevel;
    use webview2_com::Microsoft::Web::WebView2::Win32::ICoreWebView2Settings3;
    use windows::core::Interface;

    // 闭包要 `move`，所以两份句柄都得先 clone 出来 —— 外面那条错误分支还要用。
    let cb_log = log.clone();
    let cb_session = session.clone();

    let dispatched = window.with_webview(move |webview| {
        // ⭐ **改完读回**，不只看 `Set` 的返回码。
        //
        // `SetAreBrowserAcceleratorKeysEnabled(false)` 成功只说明调用没报错；
        // 真正说明「现在到底是关的」的是 getter 读回来的值。
        // 读回 true = 设置没生效（比如引擎又把它重置了），这跟失败是两回事，
        // 但后果一样：用户按 F5 照样刷新。
        let outcome = unsafe {
            webview
                .controller()
                .CoreWebView2()
                .and_then(|core| core.Settings())
                .and_then(|settings| settings.cast::<ICoreWebView2Settings3>())
                .and_then(|settings3| {
                    settings3.SetAreBrowserAcceleratorKeysEnabled(false)?;
                    // ⚠️ 初值故意给 `true`（fail-closed 方向）：万 getter 没写回这块，
                    //    结果会算成「读回 true → 没生效」，报一条 warn ——
                    //    宁可误报一次，不可把没生效说成生效。
                    let mut readback = windows::core::BOOL(1);
                    settings3.AreBrowserAcceleratorKeysEnabled(&mut readback)?;
                    Ok(readback.as_bool())
                })
        };

        match outcome {
            Ok(false) => {
                // 成功也留一条 **Info**：release 默认级别是 Warn ⇒ 它落不了盘（零噪音），
                // 但 `LEGION_LOG=debug` 跑一次就能看见「读回 false」——
                // 这是「代码真跑到了、设置真落下了」的**唯一正面证据**，不给就只剩「没报警」。
                let msg = "[legion] ⌨️ WebView2 浏览器加速键已关闭（读回 false）：F5 / Ctrl+F / Ctrl+P 不再生效";
                eprintln!("{msg}");
                logging_bridge::write_log(&cb_log, &cb_session, LogLevel::Info, msg);
            }
            Ok(true) => {
                let msg = "[legion] ⚠️ WebView2 浏览器加速键：Set 成功但**读回仍是 true** —— 没生效，F5 仍会刷新";
                eprintln!("{msg}");
                logging_bridge::write_log(&cb_log, &cb_session, LogLevel::Warn, msg);
            }
            Err(err) => {
                let msg = format!(
                    "[legion] ⚠️ 关 WebView2 浏览器加速键失败（F5 / Ctrl+F 仍会生效）：{err}"
                );
                eprintln!("{msg}");
                logging_bridge::write_log(&cb_log, &cb_session, LogLevel::Warn, &msg);
            }
        }
    });

    if let Err(err) = dispatched {
        let msg = format!("[legion] ⚠️ 关 WebView2 浏览器加速键：派发到 webview 线程失败：{err}");
        eprintln!("{msg}");
        logging_bridge::write_log(&log, &session, LogLevel::Warn, &msg);
    }
}

/// 环境变量名：给 WebView2 加启动参数（调试 / e2e 用）。
const ENV_WEBVIEW_ARGS: &str = "LEGION_WEBVIEW_ARGS";

/// ⚠️ **wry 自带的默认值，设了 `additional_browser_args` 就会丢**。
///
/// tauri 2.12.3 `webview_window.rs:1078` 的原话：
///
/// > By default wry passes `--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection`
/// > so if you use this method, you also need to disable these components by yourself if you want.
///
/// 这三个是「关掉 WebView2 自带的 UI / PDF 组件 / SmartScreen」——
/// legion 的 PDF 预览走**自己的 pdfjs**（`public/pdfjs/`），
/// 所以「msPdfOOUI 被关掉」是**必须保持**的状态，不是可有可无的优化。
///
/// ⇒ 不补回来 = 悄悄把 pdfjs 和有内置查看器时的行为换掉。
/// 「悄悄错」比「当场炸」毒，所以这里补。
const WRY_DEFAULT_DISABLE_FEATURES: [&str; 3] =
    ["msWebOOUI", "msPdfOOUI", "msSmartScreenProtection"];

/// `--disable-features=` 的前缀（拼串和抠值两处都得用同一个）。
const DISABLE_FEATURES_PREFIX: &str = "--disable-features=";

/// 把调用方给的额外参数补成 wry 能直接用的完整串。**纯函数，可单测。**
///
/// # 规则（⚠️ 这里有个设计取舍，不是「怎么都行」）
///
/// - 空 / 全空白 ⇒ 只有默认的 `--disable-features`
/// - 自己写了 `--disable-features=X` ⇒ **X 和默认三项合并、去重**
/// - 其它情况 ⇒ 末尾追加默认的 `--disable-features`
///
/// # ⚠️ 为什么不「尊重调用方」（原样用）
///
/// 第一版就是这么写的，结果主断言直接炸了 —— 因为两条规则打架：
/// 「三个 feature 永远在」跟「原样用调用方的值」不能同时成立。
///
/// 选「合并」的理由：
///
/// 1. `--disable-features` 写错会**悄悄换掉 PDF 预览行为**，而不是报错；
///    这个口子是「让 agent 能操作窗口」，不是「让 agent 调 WebView2 的 feature 集」。
/// 2. 调用方的意图（`X`）不丢 —— 合并而不是覆盖，不制造隐性丢失。
/// 3. 真想去掉某一项（比如专门调 SmartScreen），该改代码 ——
///    那种场合需要看得见 review，不该走环境变量静默生效。
fn compose_browser_args(extra: &str) -> String {
    fn with_defaults(features: &str) -> String {
        let mut out: Vec<&str> = Vec::new();
        // ⚠️ 连调用方**自己内部**的重复也要去 —— 只对「默认项 vs 调用方」去重是不够的：
        //    写 `--disable-features=msPdfOOUI,msPdfOOUI` 时第一版会留下两个
        //    （这条是测试炸出来的，不是谁提醒的）。
        for part in features.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            if !out.contains(&part) {
                out.push(part);
            }
        }
        for f in WRY_DEFAULT_DISABLE_FEATURES {
            if !out.contains(&f) {
                out.push(f);
            }
        }
        out.join(",")
    }

    let extra = extra.trim();
    if extra.is_empty() {
        return format!(
            "{DISABLE_FEATURES_PREFIX}{}",
            WRY_DEFAULT_DISABLE_FEATURES.join(",")
        );
    }

    let Some(pos) = extra.find(DISABLE_FEATURES_PREFIX) else {
        return format!(
            "{extra} {DISABLE_FEATURES_PREFIX}{}",
            WRY_DEFAULT_DISABLE_FEATURES.join(",")
        );
    };

    let start = pos + DISABLE_FEATURES_PREFIX.len();
    // 值到下一个空白为止（不假设它是最后一个参数）
    let end = extra[start..]
        .find(char::is_whitespace)
        .map_or(extra.len(), |i| start + i);

    format!(
        "{}{}{}",
        &extra[..start],
        with_defaults(&extra[start..end]),
        &extra[end..]
    )
}

/// 从环境变量读调试参数（**纯函数版**，测试用它，避免 `set_var` 的并发污染）。
fn debug_webview_args_from(raw: Option<&str>) -> Option<String> {
    let raw = raw?.trim();
    if raw.is_empty() {
        return None;
    }
    Some(compose_browser_args(raw))
}

/// 从环境变量读调试参数。
///
/// # 这个开关是干什么的
///
/// 让 **agent / CI 能自己操作真 Tauri 窗口**，不用人肉点。
/// 典型用法（Windows，开 CDP 端口）：
///
/// ```text
/// LEGION_WEBVIEW_ARGS=--remote-debugging-port=9222
/// ```
///
/// 之后 `curl http://127.0.0.1:9222/json/version` 就有响应，
/// 可以用任何 CDP 客户端读写 DOM、点按钮、调 `__TAURI_INTERNALS__.invoke`。
///
/// # 为什么走环境变量，不走 `tauri.conf.json`
///
/// 曾经的做法是 `src-tauri/tauri.e2e.conf.json` + `--config` 覆盖。
/// **那个做法从 2026-10-31 起就是废的**：窗口从 config 挪到了代码
/// （[`build_main_window`] 的文档写了原因 —— 要挂 `on_navigation`），
/// 所以 conf 里再声明一个 `windows[0]` 会直接撞
/// `a webview with label 'main' already exists`。
///
/// ⇒ 环境变量**不参与窗口声明**，只是给 wry 塞一串启动参数，不撞。
/// 而且它天然**不进 release 包**（没人设就没这回事），
/// 比「一份专门给 e2e 的配置文件」更不容易被误用。
///
/// # ⚠️ 平台边界
///
/// tauri 文档：`additional_browser_args` 在 **macOS / Linux / Android / iOS 上 Unsupported**
/// （是静默无效，不是编译错误）。
/// ⇒ **只有 Windows + WebView2 这条路成立。**
/// macOS 的 WKWebView 用的是 WebKit inspector 协议，没有 CDP 那套，
/// 慢通道在 Mac 上仍然是人肉验收（`docs/e2e-dogfood.md` §4.5）。
fn debug_webview_args() -> Option<String> {
    debug_webview_args_from(std::env::var(ENV_WEBVIEW_ARGS).ok().as_deref())
}

/// 站方视频卡播放器 iframe 的 origin 白名单（issue #1536）。
///
/// 这两个域固定、可信，iframe 带 `sandbox`（无 `allow-top-navigation`），
/// 子 frame 顶不掉 legion 主界面 —— 这是静态放行安全的前提。
/// 跟 `preview_nav.rs` 的动态放行不同：那边 homeUrl 是无穷多的第三方站点、
/// 写不死才用运行时注册；视频卡就两个域，写死最省事也最不容易漏。
const VIDEO_EMBED_ORIGINS: [&str; 2] = [
    "https://player.bilibili.com",
    "https://www.youtube-nocookie.com",
];

/// URL 是不是站方视频卡的播放器 origin。
///
/// ⚠️ 用 `Url::origin()` 的 ASCII 序列化做**精确**比较，而不是 host 子串：
/// scheme / host / 默认端口全锁死，path 和 query 不限（iframe 的 `src` 带
/// bvid / 分P / rel 等参数，都属同一 origin）。这样 lookalike host
/// （`player.bilibili.com.evil.com`）和别的 scheme（`http://`）得到不同的
/// origin 串，天然放行不了 —— 否则就是给「外部页面顶掉 legion 界面」开后门。
fn is_video_embed_origin(url: &tauri::Url) -> bool {
    let origin = url.origin().ascii_serialization();
    VIDEO_EMBED_ORIGINS.contains(&origin.as_str())
}

/// 这个 URL 是不是「还在 legion 自己里面」。
///
/// ## 为什么要按 scheme + host 判，而不是按路径前缀
///
/// 因为**开发和生产用的是不同的 origin**：
///
/// | 模式 | origin | 说明 |
/// |---|---|---|
/// | 生产 | `tauri://localhost` | Tauri 自定义协议（macOS/Linux） |
/// | 生产（Win） | `http://tauri.localhost` | Windows 上用 http 主机的形式 |
/// | 开发 | `http://localhost:1420` | vite dev server |
///
/// ⚠️ 路径判断不可靠：`/index.html`、`/assets/...` 之外还有前端路由。
/// 而 origin 是**有限集合**，判它最省事也最不容易漏。
///
/// ⚠️ **页内锚点**（`#foo`）不会触发导航（同文档跳转），不用管。
fn navigates_within_legion(url: &tauri::Url, is_dev: bool) -> bool {
    // ① Tauri 自定义协议（生产，macOS / Linux）
    if url.scheme() == "tauri" {
        return true;
    }

    // ② `srcdoc` iframe 的文档 URL —— **不是离开 legion，是 legion 里的一块内容**
    //
    // HTML 报告档（`HtmlReportView.svelte`）用 `<iframe srcdoc>` 装报告，
    // 而 srcdoc iframe 的文档 URL 恒为 `about:srcdoc`。它**没有 host**，
    // 所以会掉进下面那条「没有 host 一律不放行」⇒ Cancel ⇒ iframe 停在
    // `about:blank`，用户看到**整片白**。
    //
    // 2026-11-26 真机复现：日志里 11 条「拦下 webview 导航：about:srcdoc」，
    // 而前 7 天的日志里这条串出现 **0 次** —— 不是新引入的 bug，是这条路
    // 从没在真机上验过。
    //
    // ⚠️ 为什么非得在这里放行：wry 的 `navigation_policy`
    //    （macOS 侧 `wkwebview/navigation.rs`）**不区分主 frame 和子 frame**，
    //    子 frame 的导航同样问到这里，返回 false 就 `WKNavigationActionPolicy::Cancel`。
    //    判据只拿到一个 URL 字符串，拿不到 isMainFrame。
    //
    // ⚠️ 只放行这**一个** URL，不是整个 `about:` 前缀 —— `about:blank` 必须继续拦
    //    （见 `blocks_external_pages`）。大小写不敏感是因为这里放行的东西没有
    //    第二种含义：`about:srcdoc` 只有在 `<iframe srcdoc>` 的语境里才有内容，
    //    主 frame 导航过去是一条空白页（它没有 srcdoc 属性可读），顶不掉界面。
    if url.scheme() == "about" && url.path().eq_ignore_ascii_case("srcdoc") {
        return true;
    }

    let Some(host) = url.host_str() else {
        // 没有 host 的（`about:blank` / `data:` / `file:`）一律不放行 ——
        // 那些都意味着「已经离开 legion 了」。
        return false;
    };

    // ③ Windows 的生产形态（`http://tauri.localhost/...`）
    if host == "tauri.localhost" {
        return true;
    }

    // ④ 开发：vite dev server
    //
    // ⚠️ **只在 dev 放行**。release 里如果也放行 localhost，等于给
    //    「本地有个服务占了这个端口」开后门 —— 那可能不是 vite（是别的程序，也可能是攻击者）。
    //
    // ⚠️ 三个 host 都要放行 —— 它们**不是同一个 origin**（2026-10-30 踩过）：
    //
    //     `localhost:1420`  ≠  `127.0.0.1:1420`  ≠  `[::1]:1420`
    //
    //     vite 默认只听 IPv4 / 或只听 IPv6，取决于配置和系统。
    //     只认 `localhost` 的话，某天 vite 换成 `127.0.0.1` 监听，
    //     窗口就白屏了 —— 而报错是「导航被拦」，看起来像这段代码坏了。
    if is_dev && url.port() == Some(1420) && matches!(host, "localhost" | "127.0.0.1" | "[::1]") {
        return true;
    }

    // ⑤ 站方视频卡播放器 iframe 的 origin（issue #1536）。
    //
    // wry 在 macOS 对**每个 frame** 的导航都问到这里（拿不到 isMainFrame），
    // 子 frame 判 false ⇒ Cancel ⇒ iframe 停在 about:blank ⇒ 16:9 白板。
    // 前端两个 embed 域固定可信、iframe 带 sandbox，静态放行安全网不动。
    if is_video_embed_origin(url) {
        return true;
    }

    false
}

/// Windows release：**分配一个隐藏的 console**（issue #532 —— MCP 子进程弹窗）。
///
/// # 现象
///
/// release 包启动后，**每个 MCP server 都会弹一个黑色控制台窗口**。
/// 装几个 server 就弹几个。
///
/// # 根因
///
/// 本文件第 2 行：`windows_subsystem = "windows"` ⇒ release 包是 **GUI 程序，
/// 自己没 console**。而 MCP server 大多是 **console 程序**（`npx` / `uvx` / `node`）。
///
/// Windows 的规则：**console 子进程没有父 console 可继承时，系统给它新建一个**
/// —— 而且是**可见的**。于是每个 server 一个窗口。
///
/// # ⭐ 为什么**不**给子进程加 `CREATE_NO_WINDOW`（反直觉，重要）
///
/// 那是第一反应，但**错**，而且错得很隐蔽：
///
/// ```text
/// app ─┬─ mcp_server （加了 CREATE_NO_WINDOW，没 console）
///      └─ 它再起的孙进程（uvx → python / npx → node）—— 孙进程**没得继承**
///         ⇒ 重新弹窗
/// ```
///
/// 而 MCP 的主流形态恰恰是**两层**：`npx some-server` / `uvx some-server`。
/// 剥掉子进程的 console 只是把弹窗往下推一层，**而且更乱**（你改了子进程，
/// 但真正弹的是孙进程，ST 在中间看不到因果关系）。
///
/// # ⭐ 正确解法：给**自己**配一个隐藏 console
///
/// 主进程先 `AllocConsole`（现在整条链有 console 可继承了），
/// 立即 `SW_HIDE` 把它藏起来。之后：
///
/// ```text
/// app（隐藏 console）─┬─ mcp_server（继承它）─┐
///                     │                     └─ 孙进程（也继承它）
///                     └─ 另一个 mcp_server（同理）
/// ```
///
/// 整条链都有 console，**一个窗口都不会弹**。
///
/// # 为什么 debug 模式不需要它
///
/// debug 包是 `windows_subsystem = "console"` ⇒ 自带一个控制台（开发者开着的那
/// 个终端）。子进程有东西可继承 ⇒ 本来就不弹。
/// 这个函数只是把 release 的那个缺失的 console “补上并藏起来”，让两种模式行为一致。
///
/// ⚠️ **必须在 `main()` 最开头调**：只要有任何 spawn 发生在它之前，
/// 那个子进程就已经弹过窗了（弹了不会收回去）。
///
/// # ⚠️ 为什么带 `not(debug_assertions)`（比 ides 更窄）
///
/// ides 那边是 `#[cfg(windows)]` —— **无条件**调。那样在 debug 模式下：
///
/// ```text
/// tauri dev（带 console）→ AllocConsole 失败（已有 console）
///                        → GetConsoleWindow() 拿到**开发者那个终端窗口**
///                        → SW_HIDE 把它藏起来 ⇒ 终端直接消失
/// ```
///
/// 而 debug 模式**本来就不需要这个函数**（自带 console，子进程有得继承）。
///
/// ⇒ 用跟第 2 行 `windows_subsystem` **一模一样的判据**：
///   那两个 `cfg` 表达的是同一件事「这个二进制是不是无声的 GUI 程序」，
///   写成两种就迟早分叉。
///
/// # ⚠️ 为什么判别放在**调用处**用 `cfg!`，不是这里的 `#[cfg]`
///
/// 那样写（`#[cfg(all(windows, not(debug_assertions)))]`）会让**整个函数在
/// debug 构建里消失** —— 而 CI 的 windows job 跑的是 `cargo test` / `clippy`，
/// **全是 debug**。⇒ **CI 根本不会编译这段代码**。
///
/// 那就成了一个盲区：它可能在 Windows 上根本编不过，而 CI 全绿。
///
/// ⇒ 函数只按平台门控（`#[cfg(windows)]`，debug 下也编），
///   「要不要调」在 `main()` 里用运行时的 `cfg!(debug_assertions)` 判。
///   `cfg!` 在 release 下会被常量折叠，没有运行时开销。
#[cfg(windows)]
fn alloc_hidden_console() {
    use windows::Win32::System::Console::{AllocConsole, GetConsoleWindow};
    use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};

    // SAFETY: 两个调用都是进程自己的 console，没有跨线程共享状态。
    // `AllocConsole` 失败（比如已经有 console）也无所谓 —— 那就本来不会弹窗。
    unsafe {
        let _ = AllocConsole();
        let hwnd = GetConsoleWindow();
        // ⚠️ 用 `is_invalid()` 而不是 `hwnd.0.is_null()`（ides 那边是后者）——
        //    两者**完全等价**（前者的实现就是后者），但前者不依赖
        //    `HWND` 的 `.0` 是裸指针这个**实现细节**。
        if !hwnd.is_invalid() {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
    }
}

fn main() {
    // ⚠️⚠️ **必须是第一件事** —— 在任何 spawn 之前（issue #532）。
    //
    // 它只做一件事：给进程自己配一个**隐藏的** console。
    // 为什么这是对的解法（而不是给子进程加 `CREATE_NO_WINDOW`）见函数注释。
    //
    // ⚠️ **判别用运行时 `cfg!`，不是 `#[cfg]`** —— 理由见函数注释：
    //    编译期排除会让 CI（跑 debug）完全验不到这段代码。
    //    条件本身跟第 2 行的 `windows_subsystem` **同一个**（`not(debug_assertions)`）。
    #[cfg(windows)]
    {
        if !cfg!(debug_assertions) {
            alloc_hidden_console();
        }
    }

    // ⭐ **日志最先装配** —— 后面每一步（包括持久化层起不来）都该留下证据。
    //
    // 这是 ides 的教训：它把粒度写死成 ERROR，正常跑一个字节都不写，
    // 出事时**根本无从查起**。这里反着来：先有日志，再谈别的。
    let roots = legion_core::Roots::detect();
    // ⭐ **第一行就说清「我在用哪个库」**（issue #30）。
    //
    // 判据：用户报「记忆不对 / 聊天记录没了」时，第一个要回答的就是这句。
    // 没有它，只能靠猜「是不是 LEGION_HOME 还开着」—— 那是查不出来的。
    //
    // ⚠️ 两个根都打：数据根（身份）和产出区（工作区）**可以不是同一个地方**
    // （设了 LEGION_HOME 时），只说一个会让人以为它们还在一起。
    //
    // ⚠️ **只打路径，不写「默认 / 覆盖」** —— 那需要第二份判断（`detect()` 里
    //    已经判过「相对路径忽略」），两处判断早晚会漂，而**日志说谎比日志少一行危险**。
    //    路径本身就是事实：是 `~/.legion` 就是默认，不是就是被覆盖了。
    //
    // ⚠️⚠️ **这条 eprintln 只到 stderr —— 打包版看不到**（2026-11-04 实测）。
    //    从 Finder / Launchpad 双击启动时没人接 stderr。
    //    ⇒ 真正的落点是 `logging_bridge::startup_fields()` 写进 jsonl 的那份，
    //    这里留着是为了 **dev 时终端里第一眼就能看见**（不用去翻日志文件）。
    //    **别只改这一处就以为修好了。**
    eprintln!("[legion] 数据根 = {}", roots.data().display());
    eprintln!("[legion] 产出区 = {}", roots.output().display());

    // ⚠️⚠️ **`.env` 的加载归这里**（煊 2026-11-16 拍板）。
    //
    // # 为什么从这里搬过来
    //
    // 以前它藏在 `FakeAccount::from_file()` 里 —— **副作用藏在类型构造里**：
    // 为了「把 .env 注进进程环境」，得先构造一个叫 account 的对象，
    // 然后（在 main.rs 那处）把返回值 `let _ =` 丢掉。
    // 而且「读哪个文件」这件事被一个**凭据类型**决定了 —— 职责错位。
    //
    // 现在：
    //
    // | 事 | 归谁 |
    // |---|---|
    // | 加载 `.env` 到进程环境 | **这里**，入口处一次 |
    // | 凭据从哪来 | `providers.toml`（跟 `.env` 无关） |
    //
    // # ⚠️ `.env` 里现在还剩什么
    //
    // `IDES_*` 三个**已退役**（凭据和模型都归 `providers.toml` / `legion.toml` 了）。
    // 剩下的主要就是 `DGC_BASE_URL` —— dev 想连 dev server 时用。
    //
    // # ⚠️ 为什么用 `#[cfg(dev)]` 而不是 `cfg!(debug_assertions)`
    //
    // `tauri build --debug` 打出来的包 `dev=false` 但 `debug_assertions=true`
    // （2026-11-06 实测）。用后者会把「给用户的调试包」误判成开发态。
    // `cfg(dev)` 是 tauri 自己给的，它才真正区分三种构建。
    //
    // ⚠️ 所以**整个块编译期消失**，不是运行期「跳过」——
    //    release 产物里连 `dotenvy` 这个符号都不该有。
    #[cfg(dev)]
    {
        let env_path = roots.credentials_env(false);
        if env_path.exists() {
            // ⚠️ 失败不中断启动：dev 没有 .env 是**正常状态**
            //    （凭据在 providers.toml，不在这儿）。
            if let Err(e) = dotenvy::from_path(&env_path) {
                eprintln!(
                    "[legion] ⚠️ {} 读不了（{e}）—— 继续启动",
                    env_path.display()
                );
            }
        }
    }

    let session = logging_bridge::new_session_id();
    let log = logging_bridge::init(&roots, &session);
    logging_bridge::install_panic_hook(log.clone(), session.clone());

    // ⭐⭐ **修地基：把 PATH 拿全**（issue #200）。
    //
    // ## 为什么必须在这里做
    //
    // legion 是 launchd 启动的 GUI app ⇒ 继承到的 PATH 只有
    // `/usr/bin:/bin:/usr/sbin:/sbin` —— **系统目录以外的整个世界都不在**。
    // 实测后果：`uv` `uvx` `node` `npm` `npx` `cargo` 全部找不到
    // （凡是不在 `/bin`、`/usr/bin` 里的都找不到）。
    //
    // 而 `Command::new` 默认**继承父进程全部 env** ⇒ 主进程 PATH 修好之后，
    // bash 工具 / MCP transport / browser / 以后所有 spawn 全部自动受益。
    // **修消费者是每处，修地基是一处。**
    //
    // ## 为什么在这里（时机）
    //
    // `tauri::Builder::default()` 还没起 —— 那时还没有别的线程在读环境变量。
    //
    // ⚠️ `set_var` 在多线程下是有风险的（有线程同时在读 env 就是 UB 级别的）。
    //    workspace 是 edition 2021 ⇒ 不需要 `unsafe`，但**这个约定是隐式的**。
    //    这就是为什么它必须在**单线程初始化段**里调，不能挪到 setup 里。
    //
    // ⚠️ **日志不在这里打**：壳归壳（§3），日志纪律跟着逻辑走（§5.5）。
    //    `ensure_path()` 自己往 tracing 里写（subscriber 上面已经装好了）。
    //    这里只留一行 dev 用 的 stderr —— 打包版看不到，不当真。
    legion_core::spawn::ensure_path();

    // ⭐ 持久化层：一个实例，模块共用（v6 纪律①）
    let db = match init_db(&log, &session) {
        Ok(db) => TodoDb::Ready(Arc::new(db)),
        Err(e) => {
            eprintln!("[legion] 持久化层起不来：{e}");
            // ⭐ **不用内存库兜底** —— 那样 todo 命令会"成功返回空列表"，
            //    等于告诉用户「你没有任何待办」。而事实是「读不到」。
            //    这两件事必须分开（跟「好看的假数据比空界面危险」同一条纪律）。
            TodoDb::Broken(e)
        }
    };

    // ⭐ agent 服务（2026-10-24）—— 跟 db 同一个取舍（`TodoDb::Ready/Broken`）：
    //    **起不来不兜底**，也不 panic（其他功能还能用），而是记下来让命令报错。
    //
    // ⚠️ 为什么不 panic：没有 API key 时整个 app 打不开，用户连 Todo 都用不了 ——
    //    代价太大。为什么不造个假服务：那会让前端「已投递」成功，实际啥也没发生，
    //    比明确报错危险得多（同一个理由见 `TodoDb::Broken` 那段注释）。
    // ⭐ 聊天记录落盘用**同一个库实例**（`db.arc()`）。
    //    库坏了就不装 hook —— 但服务照起（跟上面「起不来不兜底、也不 panic」一致）。
    let chat_log_db = db.arc().ok();

    // ⭐ MCP manager（2026-11-02 提前到这儿造）：
    //    原来它在 `.manage(PlatformState { mcp: Arc::new(...) })` 里 inline 造，
    //    现在 **agent 服务也要拿它**（工作台工具的执行通道是这个 Arc 的适配器）——
    //    ⇒ 必须先有一个能 clone 的 `Arc`，两处各持一份。
    let mcp = Arc::new(Mutex::new(McpManager::new()));

    // ⭐ **侧载 MCP 配置加载**（issue #174）—— 从 `~/.legion/mcp/*.toml` 读。
    //
    // 在这之前 manager 是纯内存的：要靠代码里 `register()`，
    // 用户没有任何办法装 MCP（「没地方装侧载 MCP」的准确形态）。
    //
    // ⚠️ **一个坏文件不能拖垮全部** —— `load_from_dir` 逐文件独立成败，
    //    坏的记进 report，其余照常注册。
    // ⚠️ **加载 ≠ 启动**：这里只 register（进程一个都不起）。
    //    什么时候起由 `attach` 决定（#175）。
    {
        match mcp.lock() {
            Ok(mut g) => {
                // ⭐⭐ 加载**全部**：公共（`~/.legion/mcp/`）+ 每个 agent 私有的
                //    （`~/.legion/profiles/<agent>/mcp/`）—— #465，C 方案。
                //
                // 私有目录里的文件 id 自动加 `<agent>.` 前缀 ⇒ 注册表 key 全局唯一，
                // 于是 `HashMap<String, Entry>` 不用改，**不需要元组索引**。
                //
                // ⚠️ 归属由目录决定，**覆盖** toml 里自称的 owner（见 `load_one_in`）。
                let report = legion_core::mcp::loader::load_all(&mut g, &roots);
                if !report.loaded.is_empty() {
                    eprintln!(
                        "[legion] 侧载 MCP 加载 {} 个：{}",
                        report.loaded.len(),
                        report.loaded.join(", ")
                    );
                }
                // ⚠️ 失败要**逐条**打出来（含文件路径 + 原因），
                //    否则用户只会看到「某个 MCP 没了」而不知道为什么
                //
                // ⚠️⚠️ **必须同时进日志文件**（2026-11-13 踩的）：
                //    打包版 legion 的 stdout / stderr **都指向 `/dev/null`**
                //    （实测 `lsof -p <pid>` 看到 `1u /dev/null`、`2u /dev/null`）。
                //    ⇒ 只 `eprintln!` 等于**什么都没说**。
                //
                // 🐛 具体事故：一个 `owner="t1"` 的配置因为 secret 作用域 bug
                //    加载失败，日志里**一个字都没有**（`grep probe-stage5` 命中 0 次），
                //    只能靠「它没出现在 list 里」反推 —— 那是最难查的形态。
                for f in &report.failed {
                    let msg = format!(
                        "[legion] MCP 配置加载失败 {}：{}",
                        f.path.display(),
                        f.reason
                    );
                    eprintln!("{msg}");
                    logging_bridge::write_log(
                        &log,
                        &session,
                        legion_core::logging::LogLevel::Warn,
                        &msg,
                    );
                }
            }
            Err(e) => {
                let msg = format!("[legion] MCP manager 锁中毒，跳过配置加载：{e}");
                eprintln!("{msg}");
                logging_bridge::write_log(
                    &log,
                    &session,
                    legion_core::logging::LogLevel::Error,
                    &msg,
                );
            }
        }
    }

    // ⭐ **启动即拉起**（#314 批 1，2026-11-10）
    //
    // ## 为什么必须在这儿拉起（而不是等 attach）
    //
    // 以前是**懒启动**：没人 attach 就不起进程。代价不是「慢」，是
    // **`tools/list` 根本拿不到** ⇒ capability 空 ⇒ HUD 和 `legion-mcp list`
    // 都报不出工具 ⇒ agent 读成「这东西不存在」，而它其实存在。
    //
    // 判据：**对 agent 可见的每一条信息，都必须指得回一个当下真实的状态。**
    //
    // ## 为什么在后台线程
    //
    // `uvx` 冷启动好几秒，同步跑的话窗口要等它才出来。
    // 线程由 core 开（`spawn_start_all`）—— 壳不写后台线程（铁律 2）。
    //
    // ⚠️ 起不来**不阻塞**：坏 server 落 `failed` 打日志，其余照常起。
    //
    // ⭐⭐ #1657：spawn 刻意放到下面装完 BearerSource 槽之后 ——
    //    `start_all` 在后台线程里同步连 dgc MCP，若槽没装就连接，dgc server
    //    会当场报「没有装好的凭据源」→ 装完就 Failed。所以必须先装槽再 spawn。
    //    （见下面账户装配块末尾的 spawn 调用。）

    // ⭐⭐ **账户数据源**（余额那半段）—— 界面和 `legion_account` 工具共用。
    //
    // ## ⚠️ 为什么「没登录也要装」
    //
    // 不装的话 `current()` 走的是「没装数据源」那条分支，返回 `signed_out()`。
    // 结果**看起来一样**，但那意味着「未登录」和「根本没接」分不开 ——
    // 而这两件事的处置完全不同（前者是用户该登录，后者是我们该改代码）。
    //
    // ⇒ `DgcAccount::from_env()` 成功就装，它自己会判有没有 session。
    //
    // ## ⚠️ 装不上时要说出来
    //
    // 失败基本只有一种：**没有 `DGC_BASE_URL`**（dev 用 `.env` 跑、或构建配置缺失）。
    // 那种情况下余额显示「未登录」是**正确**的 —— 但没有 dgc 就等于没有账户体系，
    // 排障的人需要知道这一点，所以打一行日志。
    {
        use legion_ides::dgc_account::DgcAccount;
        match DgcAccount::from_env() {
            Ok(dgc) => {
                let signed_in = dgc.is_signed_in();
                // ⭐⭐ #1657：**同一个 Arc 装两个槽** —— 余额那半段用 AccountSource，
                //    MCP 注入那半段用 BearerSource，两者必须是同一实例（共享
                //    single-flight refresh + TTL 缓存），不能各 new 一个 DgcAccount。
                let dgc: Arc<DgcAccount> = Arc::new(dgc);
                legion_core::domain::account::install_source(
                    dgc.clone() as Arc<dyn legion_core::domain::account::AccountSource>
                );
                legion_core::credentials::install_bearer_source(
                    dgc.clone() as Arc<dyn legion_core::credentials::BearerSource>
                );
                // ⭐ #1657 尾巴（leevirs 评论 25696）：走 `say_startup` —— stderr + JSONL 双写。
                //    ⚠️ 不能只 `eprintln!`：`windows_subsystem = "windows"` 的 release 包没
                //    console，`~/.legion/logs/legion-*.jsonl` 里也 grep 不到 [account]。
                //    而 #1669 的文案就指着这行看。
                say_startup(
                    &log,
                    &session,
                    StartupLevel::Warn,
                    format!(
                        "[account] 账户数据源 + MCP BearerSource 已装上（{}）",
                        if signed_in {
                            "已登录"
                        } else {
                            "未登录 —— 界面会显示「—」"
                        }
                    ),
                    None,
                );
            }
            Err(e) => {
                // ⚠️ **不是错误，是配置状态**。dev 用 .env 跑时本来就没有 dgc。
                // ⭐ 同上（#1657）：走 say_startup，release 的 JSONL 里才看得到。
                say_startup(
                    &log,
                    &session,
                    StartupLevel::Warn,
                    format!("[account] 没有账户数据源（{e}）⇒ 余额一律显示「未登录」"),
                    None,
                );
            }
        }
    }

    // ⭐ 装完槽了，现在才让后台线程去连（#1657，见上面 spawn 处的说明）。
    // ⚠️ 句柄留着（#1229：`setup` 里等它跑完再对一遍 MCP 通道 —— server 是**后台线程**
    //    异步起的，`AgentService::new` 那一刻它们还没 Ready）
    let mcp_start_all = legion_core::mcp::spawn_start_all(Arc::clone(&mcp)).ok();

    // ⚠️ **在 `roots` 被 move 进 `PlatformState` 之前取出来**（那是 1730 行）。
    //    取一次，别在下面各处重复 `Roots::detect()` ——
    //    那样「providers.toml 在哪」就有了第二个答案。
    let data_root = roots.data().to_path_buf();
    // ⚠️ #612：后台线程（拉商品清单）也要它。
    //    克隆一份 PathBuf 很便宜；比「线程里再 `Roots::detect()` 一次」好得多 ——
    //    那会让「数据根在哪」出现第二个答案。
    let data_root_for_models = data_root.clone();

    // ⭐ **文档展示口**（2026-11-23）—— `legion_show` 的 HTML 那条路靠它进右栏。
    //
    // ⚠️ 这里**拿不到 `AppHandle`**（`tauri::Builder::build()` 还没开始），
    //    窗口句柄由下面 `setup` 填。时序是**结构性**的：`setup` 早于任何 IPC
    //    命令（窗口没起来就没人能发命令，而第一个 agent 是命令 `agent_prewarm` 建的）。
    //    详见 `doc_presenter` 的文件头。
    let doc_presenter = Arc::new(doc_presenter::TauriDocPresenter::new());

    // ⭐ **agent 管理**（2026-12-07）—— 建 / 改 / 移除伙伴的工具侧出口。
    //
    // ⚠️ 跟 `doc_presenter` **同一个时序**：这里还拿不到 `AppHandle`，
    //    所以句柄是 `OnceLock`、`setup` 里补（`AgentService::attach_agent_admin`）。
    // ⚠️ 传给 `AgentService::new` 的就是同一份 `Arc` —— 传两份等于两个事件源。
    let agent_admin = Arc::new(agent_admin::TauriAgentAdmin::new());

    // ⭐ **todo 通知口**（2026-12-03 阶段三）—— 9 条写工具改完数据靠它让面板自己刷。
    //
    // ⚠️ 跟上面 `doc_presenter` **同一个时序理由**：这里还拿不到 `AppHandle`，
    //    由下面 `setup` 填（第一个 agent 是 `agent_prewarm` 命令建的，那时窗口已起）。
    let todo_notifier = Arc::new(todo_notifier::TauriTodoNotifier::new());

    // ⭐ **闹钟通知口**（2026-12-08）—— agent 用 `legion_schedule_*` 改完，面板自己刷。
    //
    // ⚠️ 跟 `todo_notifier` 同一个时序理由（这里还没有 `AppHandle`，`setup` 里补）。
    //    ⚠️ 漏接的后果不报错：**agent 建了一个闹钟，用户开着的面板纹丝不动** ——
    //    这次不留「将来再补」（todo 那个 `Agent` 变体挂了两个月没人接）。
    let schedule_notifier = Arc::new(schedule_notifier::TauriScheduleNotifier::new());

    // ⭐ **MCP 清单通知口**（#1691）—— agent 用 `legion_mcp install/remove` 装/卸后，
    //    右栏启动台自己刷。跟 `todo_notifier` 同一个时序理由（这里还没有 `AppHandle`，`setup` 里补）。
    let mcp_notifier = Arc::new(mcp_notifier::TauriMcpNotifier::new());

    // ⭐ **浏览器开屏通知口**（A 方案）—— agent 开浏览器后让右栏亮出投屏。
    //
    // ⚠️ 跟 `todo_notifier` 同一个时序理由（这里还没有 `AppHandle`，`setup` 里补）。
    let browser_notifier = Arc::new(browser_notifier::TauriBrowserNotifier::new());

    // ⭐⭐ **skill 架子的唯一构造点**（2026-11-26 重构）
    //
    // ## ⚠️ 为什么只能在这里构造
    //
    // 三个根有两个来源：主根和生态根是 `legion_core::paths` 的事（纯路径），
    // 而内置根在 `resource_dir()` 里 —— 那是 **tauri 的概念**，`legion-core`
    // 不许 import tauri（铁律）。所以 core 能做两个、做不了第三个，
    // 而「拼成一组」这个动作必须在两者都能看到的地方 —— 就是这里。
    //
    // ## ⚠️ 以前是四处拼接
    //
    // 感知装配、`/` 面板、两个 example 各拼了一遍 `vec![primary] + push(eco)`。
    // 加内置根时数出来是四处，而漏掉任何一处的后果都是静默的
    // （agent 看不见书 / 面板里搜不到，都不报错）。详见
    // `legion_core::skill_shelf` 模块文档。
    //
    // ## ⚠️ `generate_context!()` 从下面 `.build(..)` 处**提前**到这里
    //
    // 为了拿 `package_info()` 算 `resource_dir()`。它只能调一次
    // （它会把资源嵌进来），所以下面那个 `.build()` 改成接这个变量。
    let app_ctx = tauri::generate_context!();
    // ⭐ `resource_dir()` 只算**这一处** —— skill 架子的内置根 和 「开源许可」清单的
    //    候选路径共用它（两处各算一遍就是两份「resource 在哪」的答案）。
    let resource_dir =
        tauri::utils::platform::resource_dir(app_ctx.package_info(), &tauri::utils::Env::default())
            .ok();
    let skill_shelf = {
        let shelf = legion_core::skill_shelf::SkillShelf::from_home(roots.skills());
        // ⚠️ `.filter(is_dir)` 不是多余：`resource_dir()` 在 dev（exe 在
        //    `target/debug/`）和打包后（`<程序目录>` / `Contents/Resources`）
        //    的**路径不同但都成立** —— 靠 `is_dir` 判断「这一次有没有真资源」，
        //    不靠 cfg(debug_assertions)。源码跑的 CLI / 测试没有这个目录，
        //    那是常态（内置书架为空，不是错误）。
        let builtin = resource_dir
            .as_ref()
            .map(|dir| dir.join("skills"))
            .filter(|dir| dir.is_dir());
        match builtin {
            Some(dir) => shelf.with_builtin(dir),
            None => shelf,
        }
    };
    // ⭐ 「开源许可」清单的候选路径（#1587）—— 同样要 `resource_dir()`，所以在同一处算。
    let license_candidates = license_cmds::candidates(resource_dir.as_deref());

    // ⭐⭐ **进程内唯一那台授权状态机**（#1615）—— `legion_mcp action=auth` 要跟壳里
    //    `mcp_begin_auth` 用**同一个**实例（新造一个会让「Pending 期间连点不重新注册」当场失效）。
    //    只 `new()` 一次：AgentService 的 host 拿一份 clone，`PlatformState.auth` 拿同一份。
    let auth = AuthCoordinator::new();
    // ⭐ `legion_mcp action=auth` 的「开浏览器」—— core 定 trait（`UrlOpener`）、壳实现。
    let auth_coordinator: Arc<dyn legion_ides::mcp_manager_tool::McpAuthCoordinator> =
        Arc::new(auth.clone());
    let auth_opener: Arc<dyn legion_core::ports::UrlOpener> = Arc::new(TauriUrlOpener);
    let mcp_auth = Arc::new(legion_ides::mcp_manager_tool::McpAuthDeps {
        coordinator: auth_coordinator,
        opener: auth_opener,
    });

    let agent_state = match agent_cmds::AgentService::new(
        chat_log_db,
        Arc::clone(&mcp),
        // ⭐ agent 自己装 MCP 的配置目录（issue #175）—— 跟启动加载同一个
        roots.mcp(),
        // ⭐ 凭据目录（`<data>/providers.toml` + `<data>/secrets/`）—— #487
        //
        // ⚠️ 传的是 **data 根**，不是某个具体文件名。
        //    「凭据从哪个文件读」这件事由 `legion_core::providers` 决定，
        //    不该由调用方拼一个路径塞进来（那正是上一版 `credentials_env` 的毛病：
        //    一个叫 account 的类型在决定「读哪个 .env」）。
        roots.data().to_path_buf(),
        // ⭐ 文档展示口（HTML → 右栏）。Service 留一份，`setup` 靠它填窗口句柄。
        Arc::clone(&doc_presenter),
        // ⭐ todo 通知口（改完让面板自己刷）。同样留一份给 `setup` 填句柄。
        Arc::clone(&todo_notifier),
        // ⭐ 闹钟通知口（同上）。agent 建/改/删闹钟之后，用户开着的面板要跟着动。
        Arc::clone(&schedule_notifier),
        // ⭐ MCP 清单通知口（同上）。agent 装/卸 server 后，用户开着的启动台要跟着刷。
        Arc::clone(&mcp_notifier),
        Arc::clone(&browser_notifier),
        // ⭐⭐ skill 架子 —— 跟 `/` 面板**同一个值**（上面构造的那份）。
        skill_shelf.clone(),
        // ⭐ agent 管理（2026-12-07）—— 工具侧出口；`setup` 里再补 `AppHandle`。
        Some(Arc::clone(&agent_admin)),
        // ⭐⭐ MCP OAuth 发起口（#1615）—— 跟 `PlatformState.auth` **同一份** `AuthCoordinator`。
        mcp_auth,
    ) {
        Ok(svc) => agent_cmds::AgentState::Ready(Arc::new(svc)),
        Err(e) => {
            eprintln!("[legion] agent 服务起不来：{e}");
            agent_cmds::AgentState::Broken(e)
        }
    };

    let builder = tauri::Builder::default();

    /*
     * ⭐⭐ **退出要确认 —— 但只在 macOS 上靠菜单拦**（2026-11-11 加，2026-11-18 收窄）
     *
     * Cmd+Q 是 macOS 的**应用菜单**快捷键，AppKit 在菜单层就吃掉了 ——
     * webview 的 `keydown` 根本收不到，所以**纯前端拦不住**。
     *
     * ⇒ 在 mac 上把默认菜单里那个 `Quit` 项换成「先弹确认」的版本。
     * ⚠️ **只换那一项**，其余菜单原样保留 —— macOS 的 Cmd+C / Cmd+V
     * 依赖 Edit 菜单项存在，重建时漏一个就是静默失效。
     * 详见 `quit_guard.rs` 的头注释（含“拦不住的退出路径”那张表）。
     *
     * ══════════════════════════════════════════════════════════════
     * ⚠️⚠️ **Windows / Linux 不建菜单**（issue #657，用户 2026-11-18 要求）
     * ══════════════════════════════════════════════════════════════
     *
     * 这两行原本是**无条件**挂上去的（当年只考虑了 mac 的 Cmd+Q），
     * 而 `Menu::default()` 在**非 mac 平台照样造**出 File / Edit / Window / Help
     * 四个子菜单（`tauri/src/menu/menu.rs` 的 `default()`，`File` 那段带
     * `#[cfg(not(any(target_os = "linux", ...)))]`，Windows 命中）
     * ⇒ Windows 窗口顶上平白多一条菜单栏，点开全是灰的。
     *
     * ⚠️ 别以为这是 Tauri 自动加的：`tauri/src/app.rs` 里那段自动塞默认菜单的代码
     * 带 `#[cfg(target_os = "macos")]` —— **只有 mac 会自动加**。
     * Windows 上这条菜单百分百是这里挂的。
     *
     * ## 去掉之后 Windows 丢掉什么（逐条评估过）
     *
     * | 项 | 影响 |
     * |---|---|
     * | `File → Exit` / `Ctrl+Q` | 入口消失。但红灯 / Alt+F4 / 任务栏关闭走的是
     *   `CloseRequested` → `quit_guard::on_close_requested`，确认 + drain 一条不少，
     *   **不会断片** |
     * | `Edit` 的 Ctrl+C / V / X / Z | **不受影响** —— WebView2 自带编辑快捷键，
     *   不靠菜单项转发（只有 macOS 依赖 Edit 菜单存在） |
     * | `Window` / `Help` | 纯装饰，无功能 |
     *
     * ⇒ 判据：**菜单是 mac 的必需品，是 Windows 的装饰品。**
     *    所以要按平台分，不是整块删掉。
     */
    #[cfg(target_os = "macos")]
    let builder = builder
        .menu(quit_guard::build_menu)
        .on_menu_event(|handle, event| quit_guard::on_menu_event(handle, event.id()));

    /*
     * ⭐⭐ **单实例守卫**（2026-12-12）—— 第二个 legion 进程在启动时被插件关掉，
     *    回调在第一个实例里跑，把它的主窗口叫到前面（含从托盘隐藏态恢复）。
     *
     * ⚠️ 必须注册在**所有其他 plugin 之前**：官方插件要求 first registered，
     *    否则「先起了别的 plugin、再发现是第二实例」会让那些 plugin 的初始化
     *    白跑一遍（update 检查 / 文件对话框等），甚至起副作用。
     *
     * ⚠️ 逃生舱：`tauri-shell-cdp-verify` 靠 `WEBVIEW2_USER_DATA_FOLDER` 开隔离实例
     *    验真壳，这类实例**不注册**单实例插件（否则第二实例起不来，验真壳的
     *    方法论就废了）。正常用户不设这个变量，照常受单实例限制。判据纯函数
     *    在 `single_instance.rs`，单测 + 变异验证钉死。
     */
    let builder = if single_instance::enforce_from_env() {
        builder.plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            single_instance::reveal_existing_window(app);
        }))
    } else {
        eprintln!(
            "[single-instance] 检测到隔离验证实例（设了 {}）—— 跳过单实例限制",
            single_instance::WEBVIEW2_DATA_DIR_ENV
        );
        builder
    };

    let app = builder
        // ⭐ `legion://` 深链（2026-12-22）—— 必须排在 single-instance **之后**（它要求自己是第一个 plugin）。
        .plugin(tauri_plugin_deep_link::init())
        // ⭐ 开机自启动（#1719）—— 设置 → 通用 最顶上第一张卡。
        //    macOS 用默认 LaunchAgent（煊 2026-12-21 拍板；别擅自切 AppleScript）。
        //    插件在这里**只**读 `current_exe()` 建档，不写任何东西 —— 写只在用户点开关 /
        //    release 启动对齐时发生（判据见 autostart_cmds.rs 的 may_touch）。
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        /*
         * ⭐⭐ **关窗也要确认**（2026-11-11 用户拍板 B）
         *
         * 之前**没处理任何关窗事件** ⇒ 走 Tauri 默认：窗口没了，全没了就退应用。
         * 也就是说 **红灯 ≈ 直接退出，没有提示**，而且不走上面那个 Cmd+Q 的确认框。
         *
         * 用户明确要求：「先保证我不会误操作把你们 kill 断片」。
         * ⇒ 红灯 / Cmd+W 走**同一套**：拦下 → 确认 → drain（abort 在跑的 agent、
         *   等落库）→ 才退。
         *
         * ⚠️ 为什么挂在 `Builder` 上而不是 `WebviewWindowBuilder`：
         *    Builder 级的是**全局**的（将来加多窗口也自动覆盖），
         *    而且拿到的是 `tauri::Window`，与 `quit_guard::on_close_requested` 签名对得上。
         */
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                quit_guard::on_close_requested(window, api);
            }
        })
        // ⭐ **主窗口在这里建**（不在 tauri.conf.json）—— 因为要挂 `on_navigation`。
        //    见 `build_main_window` 的注释（为什么必须拦、拦什么）。
        .setup(move |app| {
            // ⭐ 首次运行 seed 一个默认伙伴（2026-12-22）—— 在窗口建出来**之前**做，
            //    这样前端第一次 `listAgents` 就已经能看到它（不用额外发事件）。
            //    一个档案都没有才 seed；已有任何 agent 就什么都不碰（判据在 seed.rs）。
            crate::seed::seed_on_startup();
            build_main_window(app)?;
            // ⭐ `legion://` 深链（2026-12-22）—— 冷启动 URL 入队 + 登记热路径（运行中又来的）
            //    + （release 构建）把 `legion://` 注册到系统。
            //    前端 onMount 先 `listen("deeplink:changed")` 再 `deep_link_take` 把队取走。
            deeplink::setup(app.handle());
            // ⭐ 开机自启动（#1719）—— 系统里已开着 ⇒ 用当前 exe 路径重写一遍（升级 / 挪位置后
            //    修掉悬空的旧路径）；关着 ⇒ 不碰。dev / 隔离实例什么都不做（见 autostart_cmds.rs）。
            autostart_cmds::setup(app.handle());
            // ⭐ 系统通知点击回调（2026-12-21）—— 必须在发通知之前注册，
            //    插件规定「监听器建立之前发出的通知不报告点击」。
            notification_cmds::register_click_handler(app.handle());
            // ⭐ 电脑操控活跃检测（#1688）：把阈值读进内存 + 挂全局鼠标钩子。
            //    ⚠️ 得在窗口起来之后：钩子那条线程要一个消息循环（它自己起了一个）。
            desktop_activity_cmds::init();
            // ⭐ webhook 接收端点（#1534）—— 读 `~/.legion/webhook.json`；
            //    `enabled` 才起 listener（默认不启用，也不默认露 LAN）。
            {
                use tauri::Manager as _;
                match app.state::<TodoDb>().arc() {
                    Ok(db) => webhook_cmds::init(db, &app.state::<webhook_cmds::WebhookState>()),
                    Err(e) => eprintln!("[webhook] 持久化层不可用，webhook 没起：{e}"),
                }
            }
            /*
             * ⭐ 系统托盘（2026-12-12）—— 必须在主窗口建好之后：
             *    图标的左键事件要能立刻找到 label=main 的窗口。
             *    建失败不 panic：tray::setup 内部降级为「关窗仍走确认退出」。
             */
            tray::setup(app.handle());
            /*
             * ⭐ **给文档展示口填窗口句柄**（2026-11-23）。
             *
             * 为什么不在这里造 presenter：`AgentService::new` 已经把它交给 host 了
             * （那时还没有 `AppHandle`）。这里只补上那一格。
             *
             * ⚠️ 填不上不 panic —— `present` 会如实返回「窗口还没起来」，
             *    agent 会把这句话原样告诉用户（不会假装已打开的）。
             */
            //
            // ⚠️ 走 `AgentState`（已经 manage 过的那个）而不是给它新开一个 State：
            //    `tauri_state_types.rs` 按**类型名**校验 managed state，而
            //    `Arc<T>` 在它眼里只读到 `Arc` —— 新开一个就得把 `"Arc"` 加白名单，
            //    那等于这条防线以后拦不住任何 `Arc<..>`。
            {
                use tauri::Manager as _;
                match &*app.state::<agent_cmds::AgentState>() {
                    agent_cmds::AgentState::Ready(svc) => {
                        svc.attach_doc_presenter(app.handle().clone());
                        // ⭐ todo 改完通知界面（2026-12-03 阶段三）—— 同一时序、同一句。
                        svc.attach_todo_notifier(app.handle().clone());
                        // ⭐ 闹钟同理（2026-12-08）—— 同一时序、同一句。
                        svc.attach_schedule_notifier(app.handle().clone());
                        // ⭐ MCP 清单通知（#1691）—— 同一时序、同一句。
                        svc.attach_mcp_notifier(app.handle().clone());
                        // ⭐ 浏览器开屏通知（A 方案）—— 同一时序、同一句。
                        svc.attach_browser_notifier(app.handle().clone());
                        // ⭐ agent 管理（2026-12-07）—— 同一时序、同一句。
                        //    ⚠️ 漏了这一行 ⇒ agent 建了新伙伴，界面不刷新（不报错）。
                        svc.attach_agent_admin(app.handle().clone());
                        // ⭐ 移除 agent 前先卸载运行态（#1523）—— 同一时序、同一句。
                        //    ⚠️ 漏了这一行 ⇒ 移除预热过的 agent 仍撞 redb 锁（不报错，
                        //       只在 rename 时失败）—— 跟上面几条同类的静默失效。
                        svc.attach_agent_unloader();
                        // ⭐ 投递前按需预热（方案 B）—— 同一时序、同一句。
                        //    ⚠️ 漏了这一行 ⇒ 总管建的人若前端没预热，传呼叫不醒（不报错）。
                        svc.attach_delivery_ensurer(app.handle().clone());
                        // ⭐ MCP 通道装配（#1229）—— 等 `spawn_start_all` 跑完再对一遍。
                        //    ⚠️ 必须在 `spawn_blocking` 里：probe 是同步的 `mail_status` 调用
                        //       （最长 120 秒），压在 setup 线程上就是卡启动。
                        if let Some(handle) = mcp_start_all {
                            let svc = std::sync::Arc::clone(svc);
                            tauri::async_runtime::spawn_blocking(move || {
                                let _ = handle.join();
                                svc.sync_mcp_mail_channels();
                            });
                        }
                    }
                    agent_cmds::AgentState::Broken(why) => {
                        // ⚠️ agent 服务没起来 ⇒ 不会有人调 legion_show，
                        //    但要说一声，别让「文档打不开」这件事无迹可查。
                        eprintln!("[doc] agent 服务没起来，文档展示口没接上：{why}");
                    }
                }
            }
            /*
             * ⭐ **启动时回收上一回留下的孤儿浏览器**（2026-11-12 煊拍板）。
             *
             * 退出时关（`quit_guard::close_agent_spawned`）只能堵「正常退出」。
             * 这三种情况那条路根本不跑：
             *
             * ```text
             * kill -9 / 崩溃 / 断电  →  进程直接没了，退出流程不执行
             * ```
             *
             * ⇒ 必须还有一层**不依赖「上次好好退出了」**的兜底 —— 就是这里。
             *   判据（PPID==1 + 命令行里真有那个 profile）在
             *   `legion_core::browser::reclaim::is_orphan`，**不是孤儿的一律不碰**。
             */
            let reclaimed = legion_core::browser::reclaim::reclaim_all();
            for o in &reclaimed {
                eprintln!(
                    "[browser] 启动清理：回收上一回留下的孤儿 pid {}（{}）",
                    o.pid,
                    o.profile.display()
                );
            }
            /*
             * ⭐ **信号守卫**（SIGTERM / SIGINT）—— 退出前先把在跑的 agent 叫停、
             * 等它们的这一轮落完库（用户 2026-11-11 要求）。
             *
             * 为什么不在 `RunEvent` 做：macOS 的 `kill <pid>` / 系统关机
             * 走的是 SIGTERM，**根本不经过 Tauri 的事件循环** —— 收不到任何 RunEvent。
             * ⇒ 必须自己装 handler。详见 `quit_guard::install_signal_guard`。
             */
            quit_guard::install_signal_guard(app.handle().clone());
            Ok(())
        })
        // ⭐ 用系统默认程序打开文件（点附件卡片）—— 见 `open_with_default` 的注释
        .plugin(tauri_plugin_opener::init())
        // ⭐ 文件选择框（输入框的「＋」）—— 只为了拿**绝对路径**，见 clipboard_cmds.rs
        .plugin(tauri_plugin_dialog::init())
        // ⭐ agent turn 结束失焦时弹系统通知（2026-12-21）。声音交给 Windows 系统。
        .plugin(tauri_plugin_notification::init())
        // ⭐ 自更新（#700 S4b）。
        //
        // ⚠️ 这里**只用默认配置**（端点 / 公钥 / `requireSignedVersion` 全在
        //    `tauri.conf.json` 的 `plugins.updater` 里）—— 一条都不在这儿重复。
        //    理由跟 `auth_cmds` 那段一样：两个事实源迟早会漂，而漂了之后
        //    「界面说有新版、实际去另一个端点」这种错是静默的。
        .plugin(tauri_plugin_updater::Builder::new().build())
        // ⚠️ 用上面那个 `mcp`（不是再造一个）—— agent 那边的 caller 和
        //    这里的命令必须操作**同一批**连接，否则「命令能列出 server、
        //    agent 调工具却找不到」（两个 manager 实例）。
        .manage(PlatformState {
            mcp,
            roots,
            skill_shelf,
            license_candidates,
            // ⚠️ **跟上面 `mcp_auth` 里那份是同一个**（见字段注释：连点幂等靠它）
            auth: auth.clone(),
        })
        // ⭐ webhook 接收端点（#1534）—— 配置 + 跑着的 listener（- 启动时按配置起）
        .manage(webhook_cmds::WebhookState::default())
        .manage(db)
        // ⭐ agent 服务（2026-10-24 接上）—— 起不来说明适配器/凭据有问题，
        //    但**不让整个 app 起不来**（用户还能用别的功能，且能看到日志）。
        .manage(agent_state)
        // ⭐ 日志（IPC 命令要用 —— 前端不自己写文件，单一写入者）
        .manage(logging_bridge::AppLog(log.clone()))
        .manage(logging_bridge::SessionId(session.clone()))
        // ⭐ 更新器手上那一次更新（检查到 → 下载 → 装，三段要同一个版本）
        .manage(update_cmds::UpdateState::default())
        // ⭐ `legion://` 深链队列（2026-12-22）—— 命令 `deep_link_take` 的 State，类型名在白名单里登记（tauri_state_types.rs）
        .manage(deeplink::DeepLinkQueue::default())
        // ⭐ MCP hub 预览的动态放行集合（守卫 + 两条 IPC 命令共用同一个 Arc）
        .manage(preview_nav::PreviewNavAllowlist::default())
        .invoke_handler(tauri::generate_handler![
            // ⭐ 日志（前端 console 的 error/warn 走这里落盘）
            logging_bridge::log_write,
            logging_bridge::log_session_id,
            logging_bridge::log_dir,
            greet,
            get_version,
            // ⭐ 构建模式原语（issue #486 §5.2）—— 前端不许自己判 dev/release
            build_info,
            // ⭐ 模型选择两条（#612）—— 输入框的「模型 / 思考强度」下拉框
            model_cmds::list_models,
            model_cmds::set_agent_model,
            // ⭐ 登录四条（issue #594 / 契约 #587）—— 发码 / 登录 / 登出 / 读登录态
            auth_cmds::auth_state,
            auth_cmds::auth_request_code,
            auth_cmds::auth_login,
            auth_cmds::auth_logout,
            // ⭐ 剪贴板平台原语（粘贴附件）—— 读文件路径 / 图片落盘 / 纯文本
            clipboard_cmds::read_clipboard_files,
            clipboard_cmds::read_clipboard_image,
            clipboard_cmds::read_clipboard_text,
            // ⭐ 文件选择框（「＋」按钮）—— 契约早就声明了，Rust 侧之前一直没实现
            clipboard_cmds::pick_files,
            // ⭐ 另存为对话框（issue #334）—— 目录下载的「用户选路径」那一半
            file_cmds::save_text_file,
            // ⭐ 平台信息原语（issue #2）—— 「壳开原语」的模板
            os_info,
            list_agents,
            create_agent,
            delete_agent,
            list_disabled_agents,
            restore_agent,
            // ⭐ 组织关系（#1102）—— 「谁是总管」的真相源出口 + 设/清总管
            org_cmds::org_get,
            org_cmds::org_set_chief,
            update_agent_nickname,
            update_agent_avatar,
            // ⭐ 音色偏好可改（#1510）—— 工牌男女 Toggle，人定，agent 工具侧碰不到
            update_agent_voice,
            // ⭐ 备注标签可改（2026-12-14）—— 左栏名字那一行显示，纯展示不进上下文
            update_agent_note,
            // ⭐ 评价标签可改（issue #772）—— 只放开 tags，四轴锁死
            update_agent_tags,
            // ⭐ agent（2026-10-24）—— 发消息 + 读忙闲
            agent_cmds::agent_prewarm,
            // ⭐ 等级 / 经验条（issue #443）—— 每个 agent 攒了多少条记忆
            agent_cmds::agent_growth,
            // ⭐ 感知层（issue #145 §9.2）—— 告诉平台「用户在看哪个 agent」
            agent_cmds::set_active_agent,
            // ⭐ #1668：工作台 ui/update-model-context 快照写入
            agent_cmds::set_workbench_context,
            agent_cmds::agent_submit_message,
            agent_cmds::agent_get_messages,
            agent_cmds::agent_get_active_days,
            // ⭐ 工具调用记录（记录查询弹窗的「工具记录」tab）
            audit_cmds::agent_get_tool_calls,
            audit_cmds::agent_get_tool_call,
            // ⭐ 2026-10-27：历史真读了（之前只有个返回空数组的占位）
            agent_cmds::agent_get_turn,
            agent_cmds::agent_get_recent_turns,
            agent_cmds::agent_count_turns,
            agent_cmds::agent_is_busy,
            agent_cmds::agent_abort,
            // ⭐ 语音输入转文字（#1490 B 阶段）—— 输入框长按录音送 dgc ASR
            asr_cmds::transcribe_audio,
            // ⭐ 聊天消息块朗读（#1509）—— 消息 done 那一刻送 dgc TTS（壳侧有缓存）
            tts_cmds::speak_text,
            // ⭐ dgc 遥测上报（#1557）—— `/api/v0/events` · `/errors` · `/feedback`
            telemetry_cmds::telemetry_post,
            // ⭐ 前端把 install_id 同步给壳（#1557 → #1228）—— Rust panic 上报要用它
            telemetry_cmds::telemetry_set_install_id,
            // ⭐ `/` 技能补全（#4 阶段 2）—— 数据源跟感知块同一份；
            // 前端拿它填面板，也拿 `path` 插附件卡
            skill_cmds::list_skills,
            // ⭐ 视频站的封面 + 标题（#719 第二刀）—— 卡片上不再是白卡。
            // ⚠️ 收 `provider + id`，**不收 URL**（域名写死在 core 里）。
            video_cmds::video_meta,
            list_platform_tools,
            get_account,
            diagnose_llm_auth,
            // 充值（#655）—— ⚠️ 只注册 IPC，**不要**把它们包成 agent tool
            payment_plans,
            create_payment_order,
            payment_order,
            show_doc,
            open_in_browser,
            read_current_doc,
            open_external,
            // ⭐ Phase2 · 右栏投屏（用户点界面触发，非 agent tool）
            cast_start,
            cast_close,
            cast_close_tab,
            // ⭐ Phase3 · 右栏 toolbar 导航控制面（同上，非 agent tool）
            cast_nav,
            // ⭐ Phase3 · C 阶段：投屏输入回传（同上，非 agent tool）
            cast_input,
            // ⭐ Phase3 · E 视口地基：面板尺寸 → 浏览器窗口尺寸（同上）
            cast_fit,
            open_with_default,
            reveal_in_folder,
            // 气泡文件卡：批量判存在（#1285）
            paths_exist,
            save_file_as,
            save_bytes_as,
            // ⭐ #1668 后续：工作台报来的 model-context 附件（图/音频/资源）→ 落盘、返回绝对路径
            save_workbench_blob,
            show_mode,
            doc_info,
            // ⭐ 最近打开文档历史（#1468）—— 三条命令：记一笔 / 读列表 / workspace 路径。
            doc_history_cmds::record_doc_open,
            doc_history_cmds::recent_docs,
            doc_history_cmds::agent_workspace_path,
            // ⭐ 设置 → 开源许可（#1587）—— 读随包的 THIRD-PARTY-NOTICES.md
            license_cmds::read_third_party_notices,
            read_doc_file,
            read_doc_annotations,
            add_doc_highlight,
            register_mcp_server,
            install_mcp_server,
            read_mcp_server_config,
            update_mcp_server,
            remove_mcp_server,
            list_mcp_servers,
            set_mcp_server_enabled,
            start_mcp_server,
            stop_mcp_server,
            call_mcp_tool,
            read_mcp_ui_resource,
            // ⭐ OAuth 授权（#1058 阶段 3a-2）—— 界面上「连接 / 断开」走这三条
            mcp_auth_status,
            mcp_begin_auth,
            mcp_cancel_auth,
            mcp_disconnect_auth,
            // ⚠️ 第四条：授权成功后**重连**。不能复用 `start_mcp_server` ——
            //    它对 `Ready` 的 server 直接短路，而要登录的 server 恰好就是 Ready。
            mcp_restart_server,
            // ⭐ MCP 订阅源 + hub 缓存（#355 P2）—— 落盘 `~/.legion/registries.toml`
            //    和 `~/.legion/mcp/hub-cache/<id>.json`，业务全在 legion-core
            registry_cmds::list_mcp_registries,
            registry_cmds::save_mcp_registries,
            registry_cmds::get_mcp_hub_cache,
            registry_cmds::mark_mcp_registry_fetched,
            // ⭐ 工作台注册（2026-11-02）—— 开/关 tab 只记「拥有什么」，
            //    真正装工具在 turn 开始时（见 legion-ides 的 workbench_refresh）
            agent_cmds::attach_workbench,
            agent_cmds::detach_workbench,
            agent_cmds::registered_servers,
            // ⭐ 快捷键配置（#304 基建）—— 存 ~/.legion/hotkeys.json
            hotkey_cmds::read_hotkeys,
            hotkey_cmds::write_hotkeys,
            // ⭐ 偏好设置（#308 收编 submitMode）—— ~/.legion/preferences.json
            pref_cmds::read_preferences,
            // ⭐ 用户在场（#155）—— 感知层的输入口 + badge 的读回口
            //
            // ⚠️ 五条命令分工：
            //    3 个写入（activity / visible / manual）—— 前端往 Rust 推事实
            //    1 个阈值（set_user_idle_threshold）—— 写内存 + 落盘，**一个入口**
            //    1 个读回（user_presence_state）—— badge 和设置页自检行的唯一数据源
            agent_cmds::report_user_activity,
            agent_cmds::set_user_visible,
            agent_cmds::set_user_manual_away,
            agent_cmds::set_user_idle_threshold,
            agent_cmds::user_presence_state,
            // ⭐⭐ 微信 iLink 绑定入口（#1227 前端 tab 的后端）—— 2026-11-29
            //
            // 四个命令：一个读（现在谁绑着）+ 一个开登录 + 一个取消 + 一个解绑。
            //
            // ⚠️ 三条判据都落在 Rust 侧，前端不重算：
            //   • 「谁绑着」= **扫盘**，不是界面上次显示什么
            //   • 「能不能绑」= 先看别人绑没绑，已绑就直接拒
            //   • 「活跃值」= 落盘只写 token / base_url（不写 bot_id、user_id）
            weixin_cmds::weixin_bind_state,
            weixin_cmds::weixin_login_start,
            weixin_cmds::weixin_login_cancel,
            weixin_cmds::weixin_unbind,
            pref_cmds::write_preferences,
            // ⭐ MCP attach 的 TTL（#1135）—— 一个入口，只写盘；消费侧每 turn 现读
            pref_cmds::set_mcp_attach_ttl_secs,
            // ⭐ 消息附件保留天数（#1678 C2）—— 一个入口，只写盘；传呼泵在 sweep 节流点现读
            pref_cmds::set_mail_attach_keep_days,
            // ⭐ 电脑操控活跃检测的阈值（#1688）—— 写盘 + 写内存（当次生效）
            pref_cmds::set_desktop_activity_ttl_secs,
            // ⭐ agent turn 结束系统通知开关（2026-12-21）—— 一个入口，只写盘；Rust 侧每 turn 现读
            pref_cmds::set_notify_on_done,
            // ⭐ 开机自启动（#1719）—— 真值在**系统**（不读 preferences.json）：
            //    读 = is_enabled()；写 = 插件 enable/disable 之后回读 is_enabled()
            autostart_cmds::autostart_status,
            autostart_cmds::set_autostart,
            // ⭐ 授信名单（#1283）—— 见过的地址投影（只读）+ 打标 / 去标（只写 `mail_contact`）
            mail_contact_cmds::list_mail_contacts,
            mail_contact_cmds::set_mail_contact_label,
            mail_contact_cmds::delete_mail_contact,
            // ⭐ 电脑操控活跃检测（#1688）—— 指示条读数 + 「继续」/「×」两个动作
            desktop_activity_cmds::desktop_activity_status,
            desktop_activity_cmds::desktop_activity_resume,
            desktop_activity_cmds::desktop_activity_cancel,
            // ⭐ webhook 接收端点（#1534）—— 读状态 / 存配置并生效 / 轮换 token
            webhook_cmds::webhook_status,
            webhook_cmds::webhook_save,
            webhook_cmds::webhook_rotate_token,
            // ⭐⭐ 模型供应商设置页（#614）—— ~/.legion/providers.toml
            //
            // ⚠️ 四条命令**都在这里**是故意的：它们构成一个完整的「配置面」。
            //    少一条（比如只给出 save 不给 test）就会逼前端去拼半截行为。
            //    `save` / `delete` 返回的是**新视图 + 生效说明**，
            //    前端不需要再调一次 `list`。
            providers_cmds::list_providers,
            providers_cmds::save_provider,
            providers_cmds::delete_provider,
            providers_cmds::test_provider,
            // ⭐ Todo（平台模块第一个真实现）
            todo_cmds::list_todo_tree,
            // ⭐ 读条目只有一个入口：智能视图 / 列表视图都是它（query 参数不同而已）
            todo_cmds::query_todo_items,
            // 改名 / 移动归属（2026-10-19）
            todo_cmds::rename_todo_list,
            todo_cmds::rename_todo_group,
            todo_cmds::move_todo_list,
            // 废纸篓（2026-10-19）：删=扔进废纸篓组，清空=软删除
            todo_cmds::restore_todo_list,
            todo_cmds::trash_todo_buckets,
            todo_cmds::trash_todo_item,
            todo_cmds::restore_todo_items,
            todo_cmds::empty_todo_trash,
            todo_cmds::create_todo_group,
            todo_cmds::create_todo_list,
            todo_cmds::create_todo_item,
            todo_cmds::update_todo_item,
            todo_cmds::delete_todo_item,
            todo_cmds::delete_todo_list,
            todo_cmds::delete_todo_group,
            // ⭐ 通知总开关（省 token）—— 读 / 写
            todo_cmds::get_todo_notify_enabled,
            todo_cmds::set_todo_notify_enabled,
            // ⭐ 用户主动摇铃叫 assignee 来看（#1474）—— 跟总开关无关
            todo_cmds::ring_todo_bell,
            // ⭐ 闹钟（2026-12-08）—— 界面入口的全部后端命令。
            //
            // ⚠️ 加一个命令就得在这儿加一行：**漏了不报错**，
            // 只在真环境报 `Command not found`（快通道 mock 不走 Rust）。
            // 而 `crates/legion-webui` 那边没有「命令清单」闸门能替你兜住。
            // ⭐ #1467 用户通知中心：给用户看的消息列表（只读）。
            user_messages_cmds::user_messages,
            // ⭐ #1467 后续：点开卡片时按 id 取全文（视野跟列表一模一样：只认 delivered）。
            user_messages_cmds::user_message_detail,
            schedule_cmds::schedule_board,
            schedule_cmds::list_schedule_alarms,
            schedule_cmds::get_schedule_alarm,
            schedule_cmds::create_schedule_alarm,
            schedule_cmds::update_schedule_alarm,
            schedule_cmds::delete_schedule_alarm,
            schedule_cmds::set_schedule_alarm_enabled,
            // ⭐ 后台任务（issue #571）—— UI 的入口。
            //
            // ⚠️ 这三个之前**一条都不存在**：`processes` 从 #495 起只服务
            //    agent 工具（`process_list` / `process_output` / `process_stop`）。
            process_cmds::list_processes,
            process_cmds::process_tail,
            process_cmds::stop_process,
            process_cmds::list_watchdogs,
            process_cmds::stop_watchdog,
            // ⭐ 自更新（#700 S4b）—— 五条：查 / 下 / 装 / 丢 / 重启。
            //
            // ⚠️ 五条缺一不可：只有「查」的话，用户点了下载就没下文；
            //    缺「丢」的话，几十 MB 的包会一直压到进程退出。
            //    前端状态机就在这五条上转（见 `contract.ts` 的 `UpdateStatus`）。
            update_cmds::update_check,
            update_cmds::update_download,
            update_cmds::update_install,
            update_cmds::update_discard,
            update_cmds::update_relaunch,
            // ⭐ MCP hub 预览的动态临时放行（挂 iframe 前注册 / 离开时注销）
            preview_nav::allow_preview_nav,
            preview_nav::unallow_preview_nav,
            // ⭐ `legion://` 深链（2026-12-22）—— 前端 listen 之后取一次（drain-once）
            deeplink::deep_link_take
        ])
        .build(app_ctx)
        .expect("error while building tauri application");

    // ⭐ **起本地 HTTP server**（给外部浏览器窗口供 viewer 页面 + 文件 API）。
    //
    // ## 页面从哪来 —— dev / prod 两条路
    //
    // | 构建 | AssetSource | 谁供页面 |
    // |---|---|---|
    // | dev | `Vite { origin }` | vite（1420）⇒ **白嫖 HMR** |
    // | prod | `Embedded(getter)` | ⭐ 内嵌资源（`asset_resolver()`） |
    //
    // ⚠️ `getter` 是**闭包**：core 不许依赖 tauri（铁律），
    //    所以这里把 `asset_resolver().get()` 包成「路径 → 字节」的形状传进去。
    //
    // ## ⚠️ 光看 `debug_assertions` 不够（2026-11-05 真踩到）
    //
    // 原来写的是 `if cfg!(debug_assertions) { Vite { .. } }`，那**假设了**
    // 「debug 构建 == 开发环境」。这两件事是独立的：
    //
    // ```text
    // debug_assertions  只是关了编译优化
    // 开发环境          有 vite dev server 在 1420 跑
    // ```
    //
    // 出现「debug 构建 + 生产环境」时（把 debug 包 cp 进 /Applications 就是这样），
    // 本地 server 会给一个**跳板页**，把浏览器重定向到 `http://localhost:1420` ——
    // 而那里没人接。用户看到「打不开的页面」，而 `legion_show` 照样返回
    // `{"showing": true}`。**静默失效，agent 完全不知道。**
    //
    // ⇒ 探一次：vite 在跑才走 Vite，不在就跑 Embedded。
    //    判据：**让「假设失效」有明确行为，而不是跳到一个空地址。**
    {
        let handle = app.handle().clone();
        const VITE_ORIGIN: &str = "http://localhost:1420";
        // 只有在 debug 构建里才可能用 vite —— release 永远 Embedded。
        let vite_alive =
            cfg!(debug_assertions) && legion_core::local_server::origin_reachable(VITE_ORIGIN);
        if cfg!(debug_assertions) {
            // 打一行日志：装的是 debug 包时，这一行是**唯一**能看出
            // 「viewer 走哪条路」的地方（用户在界面上看不出来）。
            if vite_alive {
                eprintln!("[server] debug 构建 + vite 可达 ⇒ viewer 页面走 {VITE_ORIGIN}");
            } else {
                eprintln!(
                    "[server] ⚠️ debug 构建但 {VITE_ORIGIN} 不可达 ⇒ 降级用内嵌资源。\n\
                     [server]    （装的是 debug 包却没跑 vite dev server 时就是这个情况）"
                );
            }
        }

        let assets = if vite_alive {
            legion_core::local_server::AssetSource::Vite {
                origin: VITE_ORIGIN.to_string(),
            }
        } else {
            legion_core::local_server::AssetSource::Embedded(std::sync::Arc::new(
                move |path: &str| {
                    let resolver = handle.asset_resolver();
                    resolver.get(path.to_string()).map(|a| {
                        let mime = a.mime_type.clone();
                        (a.bytes, mime)
                    })
                },
            ))
        };

        // ⭐⭐ **LLM router 的上游**（#548 第 1 步：直通）
        //
        // 这一步**不改写任何东西** —— `model` 原样传、key 用配置里这个。
        // 验的是「多一跳会不会出问题」，尤其**流式**。
        //
        // ⚠️ **agent 现在还不走这条路**（`build_llm` 没改）。这一步只把端点立起来，
        //    可以用 curl 验。把它接给 agent 是第 2 步的事（那时要先有逻辑名）。
        // ⭐⭐ **provider → 已解析的凭据**（#487）。
        //
        // ⚠️ 抽成闭包是为了**只解析一次**：
        //    `llm_upstream` 装配要它、模型清单拉取也要它。
        //    写两遍的后果是两处各判一次「dgc 登录了没」——
        //    而登录态是**会变的**，两次判断之间可能不同 ⇒ 上游用一组、清单用另一组。
        let sources = resolve_provider_sources(&data_root);

        // ⭐ **默认 provider 的 id —— 即使一条凭据都没有也要知道**（#622）
        //
        // 它只有一个用途：`RouteTable.default_provider`（逻辑名查不到时落到哪）。
        // **没凭据也仍然是个确定的名字** —— providers.toml 里第一条的 id 是配置，
        // 不是运行时状态。
        //
        // ⚠️ 别用 `sources.first()` —— 那是「**有凭据的**第一条」，
        //    没登录时它是空的，而我们正要处理那种情况。
        let default_provider_id = {
            let pl = legion_core::providers::load(&data_root)
                .ok()
                .flatten()
                .unwrap_or_else(legion_core::providers::default_list);
            pl.providers
                .first()
                .map(|p| p.id.clone())
                .unwrap_or_else(|| {
                    legion_core::local_server::llm_router::DEFAULT_PROVIDER_ID.to_string()
                })
        };
        let llm_upstream = {
            // ⭐⭐ **上游从 `providers.toml` 来**（#487）—— 不再读环境变量。
            //
            // ⚠️ `IDES_*` 三个环境变量已退役（煊 2026-11-16 拍板）。
            //    凭据解析在 `sources` 里已经做过一次（`resolve_sources` 闭包）。

            // ⭐⭐⭐ **路由表里没有「默认模型」这个概念了**（#648）
            //
            // 历史上这里换过三种形状，每一种都在兜底：
            //
            // | 形状 | 问题 |
            // |---|---|
            // | 写死 `default_model = "deepseek-flash"` | 靠 magpie 裸名透传碰巧能跑，换网关就 404 |
            // | 构造时空 + `set_default_model()` 热填（#612）| 多一层「拉到之前是错的」状态 |
            // | 现在：**没有这个概念** | —— |
            //
            // 煊 2026-11-18：
            //
            // > 「默认模型自动策略我觉得 router 不用管，应该是 model-selector 的行为。
            // >  router 静默兜底越兜越莫名其妙。」
            //
            // ⇒ 「用哪个模型」的唯一来源是 `legion.toml`（经 `load_from_profiles` 进表）。
            //    查不到就报错（`RouteError::LogicNameNotConfigured`），文案指向
            //    「去选择器里选一个」。
            //
            // ⚠️ 而「一定有模型」由创建 / 迁移保证（#649 第二步：
            //    建 agent 时就落盘，老 agent 登录时自动补齐）。

            // ⭐⭐⭐ **无条件建，能填什么填什么**（#622，2026-11-17）
            //
            // ## 以前是什么样（「倒反天罡」）
            //
            // ```ignore
            // match sources.split_first() {
            //     None => None,                    // ← 一条凭据都没有 ⇒ **没有 router**
            //     Some(def) => Some(LlmUpstream::new(..)),
            // }
            // ```
            //
            // 首次安装的用户**启动那一刻必然没登录** ⇒ `sources` 空（dgc 那条
            // 拿不到凭据）⇒ `llm = None`。而 `local_server::init` 是**幂等**的
            // （起了就不再起）⇒ **登录之后永远填不进来**。
            //
            // 实测（#622 日志）：
            //
            // ```text
            // [models] 拉到了默认模型 "deepseek-flash"，但没起 router ⇒ 不填
            // ```
            //
            // 清单拉到了、默认模型拿到了，**但填不进去**——因为 router 不存在。
            //
            // ## 现在
            //
            // 启动建一个**空表的** `LlmUpstream`（`is_configured()` = false，
            // `/v1/*` 回 503 并说清缺什么 —— 那是「还没就绪」该有的样子），
            // **登录成功后 `sync_llm_providers()` 把凭据填进去**。
            //
            // ⚠️ custom provider（用户自己配的 key）**不需要登录**，所以启动时
            //    就该能用 ⇒ 正确形状不是「只在登录后建」，而是**两个时机都做**。
            //    只是以前只有启动那一次，登录后那次根本不存在。
            let token = legion_core::local_server::auth::new_token();
            // dev 才打 token（方便 curl 验）；release 不打 —— 那是长期凭据，
            // 日志文件在 `~/.legion/logs/`，没必要让它在盘上多躺一份。
            if cfg!(debug_assertions) {
                eprintln!("[llm-router] curl 用的 token: {token}");
            }

            // ⚠️ 第一个参数是 **provider_id**，必须是配置里第一条的 id ——
            //    固定用 DEFAULT_PROVIDER_ID 的话，用户配了 `provider = "magpie"`
            //    会查不到上游 ⇒ 502（回归测试抓过这个）。
            let up = legion_core::local_server::llm_router::LlmUpstream::pending(
                default_provider_id,
                token,
            );

            let n = up.sync_providers(&sources);
            if n == 0 {
                // ⚠️ **不静默降级成「不校验」** —— 那等于开一个无鉴权代理。
                //    宁可整条 `/v1/*` 503，而且日志里说清楚缺什么。
                eprintln!(
                    "[llm-router] ⚠️ 还没有可用的 provider ⇒ /v1/* 会回 503。\n\
                     [llm-router]    要么登录 dgc（登录后会自动填），要么配 {}",
                    legion_core::providers::path(&data_root).display()
                );
            } else if cfg!(debug_assertions) {
                for s in &sources {
                    eprintln!("[llm-router] provider {} → {}", s.id, s.base_url);
                }
            }
            Some(std::sync::Arc::new(up))
        };

        // ⭐⭐ **模型候选清单**（#487）—— 标准 OpenAI `/models`，各 provider 拉一遍合并。
        //
        // # ⚠️ 为什么在后台线程拉
        //
        // N 个 provider = N 次网络请求。启动路径上同步拉的话：
        // - 离线时每个都要等超时（最坏 N × 超时秒数）⇒ **启动挂住**
        // - 有缓存时它其实不必等（缓存立刻可用）
        //
        // ⇒ 启动先用缓存，**后台**刷新。
        //
        // # ⚠️ 缓存过期也照用（只标 stale）
        //
        // 「外出想本地 test」时缓存是唯一数据源。过期就删等于「没网啥都选不了」。
        {
            let catalog_path_root = data_root.clone();
            // 先把缓存读出来打个日志（界面上还没做选择器，但排障要看得出有没有）
            match legion_core::model_catalog::load_cache(&catalog_path_root) {
                Ok(Some(c)) => {
                    let fresh = c.is_fresh(legion_core::model_catalog::now_secs());
                    eprintln!(
                        "[models] 缓存 {} 条（{}）",
                        c.models.len(),
                        if fresh {
                            "新鲜"
                        } else {
                            "已过期，仍可用"
                        }
                    );
                }
                Ok(None) => eprintln!("[models] 还没有缓存 ⇒ 后台拉一次"),
                Err(e) => eprintln!("[models] ⚠️ 缓存坏了（{e}）⇒ 当成没有，后台重拉"),
            }

            if !sources.is_empty() {
                let srcs = sources.clone();
                std::thread::spawn(move || {
                    let t = std::time::Instant::now();
                    // ⭐ 走 `fetch_and_store`（#890）—— 跟「保存/删除 provider 之后」
                    //    那次重拉是**同一份实现**。以前这里是手写的
                    //    `fetch_all` + `all_failed` + `save_cache` 三步，跟新路径
                    //    几乎是两份拷贝 —— 而两份一旦漂，现象是「启动拉得好、
                    //    保存后拉不好」这种用户报得出来、没人查得动的怪事。
                    let out = legion_core::model_catalog::fetch_and_store(
                        &catalog_path_root,
                        &srcs,
                        std::time::Duration::from_secs(20),
                    );
                    for (id, err) in &out.failures {
                        // ⚠️ 一个 provider 挂了**不中断**，但必须吭声 ——
                        //    否则现象是「模型列表少了几个」而没人知道为什么。
                        eprintln!("[models] ⚠️ provider {id:?} 拉取失败：{err}");
                    }
                    if !out.stored {
                        // 全挂 / 没 source ⇒ 保留旧缓存不动（宁可旧，不要空）
                        eprintln!("[models] ⚠️ {}", out.skipped.as_deref().unwrap_or("没落盘"));
                        return;
                    }
                    eprintln!(
                        "[models] ✅ {} 条（{} 个 provider，耗时 {:?}）",
                        out.models,
                        out.providers,
                        t.elapsed()
                    );
                });
            }
        }

        match legion_core::local_server::init(legion_core::local_server::ServerOptions {
            assets,
            llm: llm_upstream,
        }) {
            Ok(()) => {
                // ⭐ 后台拉一次价表（用了算 ≈USD）—— 不挡启动，不挡请求。
                //    缓存新鲜时 `cost::resolve` 直接返缓存，不碰网络。
                legion_core::local_server::usage_ledger::spawn_price_refresh();
                if let Some(srv) = legion_core::local_server::global() {
                    eprintln!("[server] http://127.0.0.1:{} （viewer 用）", srv.port);

                    // ⚠️ **只 `detect()` 一次** —— 迁移和装表共用同一个 `Roots`，
                    //    否则「profile 在哪」就有了第二个答案。
                    let r = legion_core::Roots::detect();

                    // ⭐⭐ **启动时就补 model**（#660）
                    //
                    // # 为什么这里也要跑一次
                    //
                    // 迁移原来只挂在 `prime_after_login`（登录路径）。⇒ **session
                    // 还有效的人升级包后永远不会被迁移** —— 他不重新登录，就永远走不到
                    // 那条路；而 #648/#653 之后，缺 `model` 的 agent 不是「静默用错模型」
                    // 而是**硬报 400，一句话都说不出**，且他自己没有任何动作能触发修复。
                    //
                    // 迁移需要的东西（`available-models.json` 缓存 + 各 `legion.toml`）
                    // **全在盘上**，跟「这次是不是重新登录了」毫无关系 ——
                    // 绑在登录上是历史原因，不是必要条件。
                    //
                    // # ⚠️ 为什么放在**装表之前**
                    //
                    // 装表是从盘读全表装进 router。迁移改的是盘 ⇒ 先迁后装，
                    // 表里直接就是迁好的值，**零窗口**。换个顺序（比如放进下面那个
                    // 后台线程、等 `refresh()` 回来再迁）就会有「已启动但还没迁」的
                    // 几秒窗口 —— 恰好砸在本来就坏掉的那批用户身上。
                    //
                    // # ⚠️ 用的是**缓存里**的默认模型，可能不如刚拉的新鲜
                    //
                    // 这是拿「旧」换「零窗口」。旧模型是**看得见的 404**（表里有条目、
                    // 上游不认），不是静默 —— 按「宁可见错不要静默」的判据，这个代价更小。
                    {
                        let migrated = auth_cmds::migrate_missing_models(&r);
                        if migrated > 0 {
                            eprintln!(
                                "[migrate] 启动时补了 {migrated} 个 agent 的 model \
                                 （session 还有效、没走过登录路径的那些）"
                            );
                        }
                    }

                    // ⭐ **把用户给每个 agent 配的模型装进路由表**（#548 第 2 步）。
                    //
                    // ⚠️ 这一步不做的话整条链是**断的**：`AgentProfile.model`
                    //    躺在磁盘上，而 router 每请求查的是表 ——
                    //    现象是「改了配置、重启、什么都没变」，且不报错。
                    //
                    // ⚠️ 读失败不当错误：老 profile 可能没有 legion.toml。
                    //    拿不到 ⇒ 表是空的 ⇒ 所有逻辑名落回平台默认模型，
                    //    也就是「第 2 步之前的行为」。**这是可用的降级，不是故障。**
                    if let Some(routes) = srv.routes() {
                        // ⚠️ 走临界区（#721）：`load_from_profiles` 内部是
                        //    「读全表 → `replace_all` 整表替换」—— 跟写盘后的
                        //    重载是同一个不变量，两条调用链必须拿同一把锁。
                        //    否则「同一时刻只有一个写者在换整表」只在一处成立。
                        let loaded = model_cmds::with_table_write(|| {
                            FsProfileStore::new(r.profiles()).list().map(|profiles| {
                                legion_core::local_server::model_routes::load_from_profiles(
                                    &routes, &profiles,
                                )
                            })
                        });
                        match loaded {
                            Ok(n) => eprintln!("[llm-router] 装入了 {n} 个 agent 的模型配置"),
                            Err(e) => {
                                // ⚠️ 要说出来 —— 否则「配了 model 没生效」查不到原因
                                eprintln!("[llm-router] ⚠️ 读 profile 列表失败，路由表为空：{e}");
                            }
                        }
                    }

                    // ⭐⭐ **拉平台默认模型**（#612）—— 后台线程，不阻塞启动。
                    //
                    // ⚠️ 为什么不在这里同步拉：要发一次网络请求（打 dgc），
                    //    离线时最坏等满超时 ⇒ **窗口半天不出来**。
                    //    「启动路径上不做网络 IO」跟模型清单那条是同一个判据。
                    //
                    // ⚠️ 而且**没登录时它什么都不做**（返回 Ok(None)，静默）——
                    //    首次安装的用户就是这样，那时候默认模型就该是「未知」。
                    //    登录成功后 `auth_cmds::after_auth_state_changed` 会再刷一次。
                    {
                        let data_root = data_root_for_models;
                        // ⭐ 拉完要**通知前端**（2026-11-17）——
                        //    不然「启动时后台拉到了」跟前端一点关系都没有，
                        //    用户点开模型菜单还是要再拉一遍。
                        //
                        // ⚠️ AppHandle 是 Clone + Send ⇒ 可以 move 进线程。
                        let handle = app.handle().clone();
                        std::thread::spawn(move || match model_refresh::refresh(&data_root) {
                            Ok(_) => change_events::emit_domain_changed(
                                &handle,
                                "models",
                                change_events::ChangedBy::System,
                            ),
                            Err(e) => eprintln!("[models] ⚠️ 拉商品清单失败：{e}"),
                        });
                    }
                }
            }
            Err(e) => eprintln!("[server] 起不来：{e}"),
        }
    }

    app.run(move |_app, event| {
        // ⭐ **正常退出才写 `session_end`** —— 没有这条，下次启动会把它当崩溃。
        //    反过来说：这里**永远不会**在「被强杀」时执行，那正是哨兵能工作的前提。
        if let tauri::RunEvent::Exit = event {
            logging_bridge::write_session_end(&log, &session);
        }

        // ⭐ **浏览器在哪个点关**（2026-11-12 煊拍板，翻了 2026-10-17 的定案）
        //
        // 2026-10-17 当时写的是：
        //
        // > 「浏览器进程没必要纠结跟 legion 生命周期对齐。**让用户自己关吧。**」
        // > 「僵尸了就不帮用户管了，他自己会关。」
        //
        // 那条的**全部依据**是「浏览器窗口用户看得见」。而 `#374` 把
        // `legion_browser` 改成**默认无头**之后，无头浏览器**没有窗口** ——
        // 用户看不见、也没 ✕ 可点 ⇒ 「让用户自己关」不是一个选项。
        //
        // 用户 2026-11-12 拍板：
        // > 「当时故意留余地，看后面有没有问题，有问题就做清理。」
        // > 「其实随着 legion 一起杀也是合理。**因为毕竟是 legion agent 起的。**」
        //
        // ⇒ 那一版是**临时决定**，现在翻了。三层各管一段：
        //
        // | 层 | 挂在哪 | 堵什么 |
        // |---|---|---|
        // | 退出时 | `quit_guard::close_agent_spawned`（菜单/关窗/信号三条路共用） | Cmd+Q / SIGTERM / SIGINT |
        // | 撞墙时 | `browser::launch::open`（是孤儿就自收，不报错） | 当下卡着的那一个 |
        // | 启动时 | 上面 `setup` 里的 `reclaim_all` | `kill -9` / 崩溃 / 断电 |
        //
        // ⚠️ **为什么不在这个 `RunEvent::Exit` 里关**：能到这里说明进程已经在拆了，
        //    而且信号那条路在仓促情况下不一定走到这里。放在 `quit_guard` 里是
        //    **在 drain 之后、exit 之前** —— 那才是唯一能保证「agent 已落库、浏览器还没关」的那个点。
    });
}

#[cfg(test)]
mod navigation_tests {
    use super::navigates_within_legion;
    use tauri::Url;

    fn u(s: &str) -> Url {
        Url::parse(s).expect("测试里的 URL 必须合法")
    }

    /// ⭐ **生产：legion 自己的资源要放行**，否则窗口白屏、应用起不来。
    ///
    /// ⚠️ 这条最要紧：拦错的方向是「全拦」，那比「全放行」更糟 ——
    /// 应用直接打不开，而且原因看起来像「窗口代码坏了」。
    #[test]
    fn allows_own_assets_in_production() {
        // macOS / Linux：Tauri 自定义协议
        assert!(navigates_within_legion(
            &u("tauri://localhost/index.html"),
            false
        ));
        assert!(navigates_within_legion(
            &u("tauri://localhost/assets/app.js"),
            false
        ));
        // Windows：http 形态
        assert!(navigates_within_legion(
            &u("http://tauri.localhost/index.html"),
            false
        ));
    }

    /// ⭐ **外部页面一律拦** —— 这是这个功能的全部目的。
    #[test]
    fn blocks_external_pages() {
        for bad in [
            "https://example.com",
            "http://example.com/a",
            "file:///etc/passwd",
            "data:text/html,<h1>x</h1>",
            "javascript:alert(1)",
            "about:blank",
        ] {
            assert!(
                !navigates_within_legion(&u(bad), false),
                "外部页面必须拦下来，否则 legion 界面会被顶掉：{bad}"
            );
        }
    }

    /// ⭐ **`srcdoc` iframe 的文档 URL 必须放行** —— HTML 报告档全指着它。
    ///
    /// 这条的判据不是「函数返回什么」，是「真机上 HTML 报告能不能显出来」：
    /// 拦下它 ⇒ iframe 停在 `about:blank` ⇒ 整片白
    /// （2026-11-26 真机，日志里 11 条「拦下 webview 导航：about:srcdoc」）。
    #[test]
    fn allows_srcdoc_iframe_document_url() {
        for dev in [false, true] {
            assert!(
                navigates_within_legion(&u("about:srcdoc"), dev),
                "HTML 报告靠 srcdoc iframe，拦了就是整片白（dev={dev}）"
            );
        }
        // URL 的 path 大小写不由我们控制，而「放行 srcdoc」只有一种含义 ⇒ 不必敏感。
        assert!(navigates_within_legion(&u("about:SRCDOC"), false));
    }

    /// ⚠️ 放行 `about:srcdoc` **不能顺带放开 `about:` 整个前缀**。
    ///
    /// 这条是上面那条的守卫：判据写成 `url.scheme() == "about"` 这一条照样绿，
    /// 但 `about:blank` 就漏进去了 —— 靠 `blocks_external_pages` 那条把它拉红。
    #[test]
    fn only_srcdoc_is_allowed_among_about_urls() {
        for bad in [
            "about:blank",
            "about:srcdoc-x",
            "about:srcdoc/evil",
            "about:config",
        ] {
            assert!(
                !navigates_within_legion(&u(bad), false),
                "只许放行 about:srcdoc 本身，别的 about: 一律不放：{bad}"
            );
        }
    }

    /// ⚠️ **开发放行 vite**，但只在 dev。
    #[test]
    fn allows_vite_only_in_dev() {
        for good in [
            "http://localhost:1420/",
            "http://127.0.0.1:1420/",
            "http://[::1]:1420/",
        ] {
            assert!(
                navigates_within_legion(&u(good), true),
                "dev 下 vite 必须放行，否则窗口起不来：{good}"
            );
        }

        // ⭐ release 下**不许**放行 localhost ——
        //    那等于给「本地占了 1420 的任意程序」开后门。
        for bad in ["http://localhost:1420/", "http://127.0.0.1:1420/"] {
            assert!(
                !navigates_within_legion(&u(bad), false),
                "release 下不该信任 localhost（可能是别的程序占的）：{bad}"
            );
        }
    }

    /// ⚠️ 端口必须是 1420 —— 别的端口的本地服务不是我们的。
    #[test]
    fn rejects_other_local_ports_even_in_dev() {
        assert!(!navigates_within_legion(&u("http://localhost:3000/"), true));
        assert!(!navigates_within_legion(&u("http://127.0.0.1:8080/"), true));
    }

    /// ⭐ **视频站播放器 iframe 的 origin 必须放行**（issue #1536）。
    ///
    /// 站方视频卡点播放键后把 iframe 的 `src` 设成 `player.bilibili.com` /
    /// `www.youtube-nocookie.com`。macOS 的 wry 对**每个 frame** 的导航都问
    /// `on_navigation`，子 frame 返回 false ⇒ `WKNavigationActionPolicy::Cancel`
    /// ⇒ iframe 停在 `about:blank` ⇒ 玩家看到 16:9 白板（Windows 只挂 top-level
    /// `NavigationStarting`，子 frame 不过守卫，所以正常）。
    ///
    /// 判据：必须是**完整 origin** 精确匹配 —— scheme、host、默认端口都要对。
    /// 只按 host 子串放行会把 `player.bilibili.com.evil.com` 也放进来，
    /// 那等于给「外部页面顶掉 legion 界面」开后门。
    #[test]
    fn allows_video_embed_player_origins() {
        for good in [
            "https://player.bilibili.com/player.html?bvid=BV1x&p=1",
            "https://www.youtube-nocookie.com/embed/abcdefghijk?rel=0",
            "https://player.bilibili.com", // 无 path 也是同一 origin
        ] {
            assert!(
                navigates_within_legion(&u(good), false),
                "播放器 iframe 的 origin 必须放行，否则 macOS 视频卡白板：{good}"
            );
        }
    }

    /// ⚠️ 视频放行**不能**顺带放开 lookalike / 别的 scheme / 别的域 ——
    /// 这是上一条的守卫（同 `only_srcdoc_is_allowed_among_about_urls` 的手法）。
    #[test]
    fn video_embed_allow_is_origin_exact() {
        for bad in [
            "http://player.bilibili.com/player.html", // scheme 错
            "https://player.bilibili.com.evil.com/x", // host 后缀把戏
            "https://evilplayer.bilibili.com/x",      // host 前缀把戏
            "https://www.youtube-nocookie.com.evil.com/x",
            "https://www.youtube.com/embed/abc", // 不是 nocookie 域
            "https://player.bilibili.com:8443/x", // 非默认端口
        ] {
            assert!(
                !navigates_within_legion(&u(bad), false),
                "只允许精确的播放器 origin，其它一律拦：{bad}"
            );
        }
    }

    /// ⚠️ `tauri.localhost` 只在**没有端口或标准端口**时成立；
    /// 带端口的 `tauri.localhost:9999` 不是我们的（虽然现实里不会出现，
    /// 但这说明判断是按 origin 而不是按 host 子串）。
    #[test]
    fn does_not_allow_lookalike_hosts() {
        assert!(!navigates_within_legion(
            &u("https://tauri.localhost.evil.com/"),
            false
        ));
        assert!(!navigates_within_legion(
            &u("https://localhost:1420/"),
            false
        ));
    }
}

/// **`McpServerView` 到底往 UI 传了什么**（#473 / S1）。
///
/// # ⚠️ 为什么必须测「序列化后的 JSON」而不是「结构体里有这个字段」
///
/// 这个 bug 的形状就是「结构体里有、但没传」：
///
/// ```text
/// McpServerConfig 有 owner ✅
/// manager.list() 也返回了 cfg ✅
/// 但 view_of 没往外抄 ❌  ⇒ 前端 grep owner 0 命中
/// ```
///
/// 判据只能是**序列化出来的那个 JSON 里有没有** —— 那才是前端收到的。
#[cfg(test)]
mod mcp_view_tests {
    use super::{login_entry_of, view_of, McpServerView};
    use legion_core::domain::agent::ToolDescriptor;
    use legion_core::{
        AuthChallenge, CapabilityProbe, DeclaredCapabilities, McpCost, McpError, McpServerConfig,
        McpServerStatus, McpTransport, ResourceRef, ServerCapability,
    };

    fn tool(name: &str) -> ToolDescriptor {
        ToolDescriptor {
            name: name.into(),
            description: Some("一个工具".into()),
            input_schema: Some(serde_json::json!({"type": "object"})),
            ui_resource: None,
            icons: vec![],
            visibility: None,
            entrypoints: None,
        }
    }

    fn cap_with(tools: Vec<ToolDescriptor>) -> ServerCapability {
        ServerCapability {
            server_name: "probe".into(),
            server_version: "1.0".into(),
            protocol_version: "2025-06-18".into(),
            description: None,
            title: None,
            instructions: None,
            icons: vec![],
            website_url: None,
            cost: McpCost::probe(&tools),
            tools,
            resources: vec![],
            declared: Default::default(),
            probe: CapabilityProbe::Fetched,
        }
    }

    /// 一个「`tools/list` 回了 401，但手上有登录入口」的 capability。
    ///
    /// ⚠️ **`tools` 是空的，`cost` 也是 0** —— 正是这个组合让旧界面
    /// 把它渲染成「0 个工具 / 0 tok」，看着像「装好了但没工具」。
    fn cap_needs_auth(entry: &str) -> ServerCapability {
        let mut c = cap_with(vec![]);
        c.probe = CapabilityProbe::Unavailable {
            reason: McpError::NeedsAuth {
                resource_metadata: entry.into(),
                detail: "HTTP 401，需要登录".into(),
            },
        };
        c
    }

    /// 一个「取不到、但不是登录问题」的 capability（超时）。
    fn cap_timed_out() -> ServerCapability {
        let mut c = cap_with(vec![]);
        c.probe = CapabilityProbe::Unavailable {
            reason: McpError::Timeout {
                detail: "等 30s 没回包".into(),
                streak: None,
            },
        };
        c
    }

    /// server 自报「我有 tools 能力」的 capability（用来看 `declaresTools`）。
    fn cap_declaring_tools(tools: Vec<ToolDescriptor>) -> ServerCapability {
        let mut c = cap_with(tools);
        c.declared = DeclaredCapabilities {
            tools: true,
            resources: false,
        };
        c
    }

    fn cfg(owner: Option<&str>) -> McpServerConfig {
        McpServerConfig {
            dgc_credential: false,

            owner: owner.map(str::to_string),
            enabled: true,
            id: "x.y".into(),
            name: "X".into(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "echo".into(),
                args: vec![],
                env: vec![],
            },
        }
    }

    fn to_json(v: &McpServerView) -> serde_json::Value {
        serde_json::to_value(v).expect("McpServerView 该能序列化")
    }

    /// `cfg_owner(id, owner)` —— `cfg()` 的显式 id 版本（测 config_path 相关）。
    fn cfg_owner(id: &str, owner: Option<&str>) -> McpServerConfig {
        let mut c = cfg(owner);
        c.id = id.into();
        c.name = id.into();
        c
    }

    /// 一个临时的假 home —— 测 `config_present` 用。
    ///
    /// ⚠️ 每个测试用不同的 tag，否则并行跑时互相删目录。
    fn fake_roots(tag: &str) -> (legion_core::Roots, std::path::PathBuf) {
        let home =
            std::env::temp_dir().join(format!("legion-473-view-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        (legion_core::Roots::from_home(&home), home)
    }

    /// ⭐⭐ **`owner` 必须真的到前端** —— 这是整个 MCP hub 的归属轴。
    ///
    /// 红的样子：JSON 里没有 `owner`，UI 只能把所有 server 平铺（分不了组）。
    #[test]
    fn owner_传到前端了() {
        let (r, _home) = fake_roots("owner");
        let j = to_json(&view_of(
            &cfg(Some("t1")),
            &McpServerStatus::Stopped,
            &r,
            None,
        ));
        assert_eq!(
            j["owner"], "t1",
            "profile 装的 server，owner 该是那个 agent：{j}"
        );

        // 公共的（owner=None）⇒ 显式 null，不是字段消失
        let j = to_json(&view_of(&cfg(None), &McpServerStatus::Stopped, &r, None));
        assert!(
            j.get("owner").is_some(),
            "公共 server 也要有 owner 这个键（值为 null），否则前端分不清\
             「公共」和「老版本没这字段」：{j}"
        );
        assert!(j["owner"].is_null(), "公共的 owner 该是 null：{j}");
    }

    /// ⭐ **`enabled` 是人的开关**，跟 `status` 不是一回事。
    ///
    /// 红的样子：UI 会把「人关掉了」显示成「挂了」，或者反过来。
    #[test]
    fn enabled_和_status_是两个字段() {
        let (r, _home) = fake_roots("enabled");
        let mut c = cfg(None);
        c.enabled = false;
        let j = to_json(&view_of(&c, &McpServerStatus::Stopped, &r, None));
        assert_eq!(j["enabled"], false, "人关掉了：{j}");
        assert_eq!(j["status"], "stopped", "状态是另一条轴：{j}");
    }

    /// ⭐⭐ **「有调用在飞」要真的到前端**（#858）。
    ///
    /// 红的样子：`in_flight` 在 core 里算得对，但 `view_of` 没往外抄 ——
    /// 前端就永远看不到它。**跟 `owner` 那个 bug 同一个形状**
    /// （结构体里有、序列化出来没有），所以这里只断 JSON。
    #[test]
    fn 没调用在飞时是_null() {
        let (r, _home) = fake_roots("inflight-none");
        let j = to_json(&view_of(&cfg(None), &McpServerStatus::Stopped, &r, None));
        // ⚠️ 断言「键存在且为 null」，不是「没这个键」——
        //    字段整个消失时前端分不清「此刻没调用」和「后端是旧版本」。
        assert!(
            j.get("inFlight").is_some(),
            "没调用在飞也要有 inFlight 这个键（null），不能整个消失：{j}"
        );
        assert!(j["inFlight"].is_null(), "此刻没调用，该是 null：{j}");
    }

    /// ⭐⭐ **在飞的两个数字都要传准，而且不能碰 `status`**（#858）。
    ///
    /// 这条同时钉住 issue 里最贵的那条判据：
    /// **「在飞」和「失败」是两件事** —— 一个 `Ready` 的 server
    /// 完全可以有调用在飞（那是正常），慢调用成功之后也不该变成 `failed`。
    #[test]
    fn 有调用在飞时带几个和多久_且不改状态() {
        use std::time::Duration;
        let (r, _home) = fake_roots("inflight-some");
        let cap = cap_with(vec![tool("a")]);

        let f = legion_core::mcp::manager::InFlight {
            calls: 3,
            oldest: Duration::from_millis(340_512),
        };
        let j = to_json(&view_of(
            &cfg(None),
            &McpServerStatus::Ready(cap),
            &r,
            Some(f),
        ));

        assert_eq!(j["inFlight"]["calls"], 3, "几个在飞：{j}");
        assert_eq!(j["inFlight"]["oldestMs"], 340_512, "最老的多久了：{j}");

        // ⚠️⚠️ 反向控制：把这几个断言单独看，它们也能被「写死返回 3 / 340512」满足 ——
        //    所以再拿另一组值验一次，确保上面两个数字真是从 `InFlight` 里来的。
        let f2 = legion_core::mcp::manager::InFlight {
            calls: 1,
            oldest: Duration::from_secs(5),
        };
        let j2 = to_json(&view_of(
            &cfg(None),
            &McpServerStatus::Ready(cap_with(vec![tool("a")])),
            &r,
            Some(f2),
        ));
        assert_eq!(j2["inFlight"]["calls"], 1, "换一组值要跟着变：{j2}");
        assert_eq!(j2["inFlight"]["oldestMs"], 5_000, "秒要换成毫秒：{j2}");

        // ⭐ 最贵的那条：有调用在飞 **不是** 失败。
        assert_eq!(j["status"], "ready", "在飞不改状态：{j}");
        assert!(j["error"].is_null(), "在飞不是错误：{j}");
    }

    /// ⭐ 阶段 1（2026-12-19）：**目录发现就靠这两个字段过线** ——
    /// `tools[].uiResource`（哪个工具带界面）与 `uiResources`（server 级资源清单）。
    ///
    /// 判据同样打在**序列化后的 JSON** 上：前端看到的只有它。
    #[test]
    fn ready_时_ui_发现字段传到_ui() {
        let (r, _home) = fake_roots("ui-discovery");
        let mut t = tool("create_view");
        t.ui_resource = Some("ui://excalidraw/mcp-app.html".into());
        let mut cap = cap_with(vec![t]);
        cap.resources = vec![ResourceRef {
            uri: "ui://excalidraw/mcp-app.html".into(),
            mime: Some("text/html;profile=mcp-app".into()),
            name: None,
            icons: vec![],
        }];
        let j = to_json(&view_of(&cfg(None), &McpServerStatus::Ready(cap), &r, None));
        assert_eq!(
            j["tools"][0]["uiResource"], "ui://excalidraw/mcp-app.html",
            "tools[].uiResource 必须过线（目录发现读它）：{j}"
        );
        assert_eq!(
            j["uiResources"][0]["uri"], "ui://excalidraw/mcp-app.html",
            "uiResources 必须过线：{j}"
        );
        assert_eq!(j["uiResources"][0]["mime"], "text/html;profile=mcp-app");
    }

    /// ⭐ #146 ②：`tools[].visibility` 必须过线 —— 前端 `oncalltool` 的 `appCallable`
    /// 判据读的就是它（`ServerConnection.toolVisibility`）。字段丢了 = 谁来调都放行。
    #[test]
    fn ready_时_visibility_传到_ui() {
        let (r, _home) = fake_roots("visibility-wire");
        let mut model_only = tool("only_model");
        model_only.visibility = Some(vec!["model".into()]);
        let mut app_only = tool("export_to_excalidraw");
        app_only.visibility = Some(vec!["app".into()]);
        let plain = tool("read_me"); // 没声明 ⇒ 不该有 visibility 键
        let cap = cap_with(vec![model_only, app_only, plain]);
        let j = to_json(&view_of(&cfg(None), &McpServerStatus::Ready(cap), &r, None));
        assert_eq!(
            j["tools"][0]["visibility"],
            serde_json::json!(["model"]),
            "tools[].visibility 必须过线：{j}"
        );
        assert_eq!(
            j["tools"][1]["visibility"],
            serde_json::json!(["app"]),
            "{j}"
        );
        assert!(
            j["tools"][2].get("visibility").is_none(),
            "没声明 ⇒ 不该有 visibility 键（serde skip_serializing_if）：{j}"
        );
    }

    /// ⭐ #1681：`tools[].entrypoints` 必须过线 —— 前端启动台（`isEntrypointTool`）
    /// 就靠它决定能不能把这条 UI 工具列成用户入口。字段丢了 = 启动台永远没卡片。
    #[test]
    fn ready_时_entrypoints_传到_ui() {
        let (r, _home) = fake_roots("entrypoints-wire");
        let mut entry = tool("get-system-info");
        entry.ui_resource = Some("ui://system-monitor/mcp-app.html".into());
        entry.entrypoints = Some(vec!["global".into()]);
        let mut plain = tool("create_view");
        plain.ui_resource = Some("ui://excalidraw/mcp-app.html".into());
        // 没声明 entrypoints ⇒ 不该有 entrypoints 键
        let cap = cap_with(vec![entry, plain]);
        let j = to_json(&view_of(&cfg(None), &McpServerStatus::Ready(cap), &r, None));
        assert_eq!(
            j["tools"][0]["entrypoints"],
            serde_json::json!(["global"]),
            "tools[].entrypoints 必须过线（启动台入口读它）：{j}"
        );
        assert!(
            j["tools"][1].get("entrypoints").is_none(),
            "没声明 ⇒ 不该有 entrypoints 键（serde skip_serializing_if）：{j}"
        );
    }

    /// ⭐ **Ready 才有 cost**，而且数值来自 capability。
    #[test]
    fn ready_时带成本() {
        let (r, _home) = fake_roots("cost");
        let cap = cap_with(vec![tool("a"), tool("b")]);
        let expect = cap.cost.tools_tokens_est;
        let j = to_json(&view_of(&cfg(None), &McpServerStatus::Ready(cap), &r, None));

        assert_eq!(j["status"], "ready");
        assert!(j["cost"].is_object(), "Ready 时 cost 该是个对象：{j}");
        assert_eq!(
            j["cost"]["toolsTokensEst"].as_u64().unwrap() as usize,
            expect,
            "成本该跟 capability 一致：{j}"
        );
        assert_eq!(
            j["cost"]["perTool"].as_array().map(|a| a.len()),
            Some(2),
            "两个工具的细分都要在（UI 要能排序看谁最贵）：{j}"
        );
    }

    /// ⚠️⚠️ **没起的时候 cost 必须是 `null`，不能是 0。**
    ///
    /// 0 会被读成「不花钱」—— 那是假的（静默失效）。
    /// 界面上要显示「未检测」，让人知道「开一下才知道」。
    #[test]
    fn 没起时成本是_null_不是零() {
        let (r, _home) = fake_roots("nullcost");
        let stopped = McpServerStatus::Stopped;
        let failed = McpServerStatus::Failed {
            why: "connection refused".into(),
            auth: None,
        };
        for (st, why) in [(stopped, "未启动"), (failed, "起不来")] {
            let j = to_json(&view_of(&cfg(None), &st, &r, None));
            assert!(
                j["cost"].is_null(),
                "{why} 时 cost 必须是 null（0 会被读成「不花钱」）：{j}"
            );
        }
    }

    /* ═══════════════════════════════════════════════════
    #1058 阶段 0.6 —— 五态接到 UI

    判据全部打在**序列化出来的 JSON** 上，不看结构体：
    前端只看得到 JSON（2026-11-14 #473 那次就是「结构体里有、view_of
    没抄 ⇒ 前端 grep owner 0 命中」）。
    ═══════════════════════════════════════════════════ */

    /// ⭐⭐ **「要登录」必须传到 UI，连入口一起。**
    ///
    /// 红的样子（修复前的真实现）：`capability` 不存在 ⇒ 前端只能看
    /// `status == "ready"` + `tools == []` ⇒ 绿点 +「0 个工具」，
    /// 那句「要登录」永远不会出现在界面上。
    #[test]
    fn needs_auth_要传到_ui_连入口一起() {
        let (r, _home) = fake_roots("probe-auth");
        let cap = cap_needs_auth("https://as.example.com/.well-known/oauth-protected-resource");
        let j = to_json(&view_of(&cfg(None), &McpServerStatus::Ready(cap), &r, None));

        let c = &j["capability"];
        assert!(!c.is_null(), "capability 必须出现在 JSON 里：{j}");
        assert_eq!(c["needsAuth"], true, "要登录：{j}");
        assert_eq!(c["fetched"], false, "没取到工具面：{j}");
        assert_eq!(
            c["loginEntry"], "https://as.example.com/.well-known/oauth-protected-resource",
            "入口地址是数据，不能在后端拼文案时丢掉：{j}"
        );
        // ⚠️ `status` 不改：「它连得上吗」的答案是连上了（握手通了，只是 tools 被拒）。
        //    改它会把「要登录」伪装成「挂了」，那是另一种谎。
        assert_eq!(j["status"], "ready", "握手是通的，状态不变：{j}");
    }

    /// ⚠️⚠️ **取不到工具面时，成本必须是 `null` 不能是 0。**
    ///
    /// `tools/list` 回 401 ⇒ `cap.tools` 空 ⇒ `cap.cost` 是 0 ⇒ 界面显示
    /// 「0 tok」，读作「不花钱」。真相是「不知道它要花多少钱」。
    /// 跟 `Stopped` 同一口径（`None` = 未检测）。
    #[test]
    fn 取不到工具面时成本也是_null() {
        let (r, _home) = fake_roots("probe-nocost");
        for (cap, why) in [
            (cap_needs_auth("https://x/rm"), "要登录"),
            (cap_timed_out(), "超时"),
        ] {
            let j = to_json(&view_of(&cfg(None), &McpServerStatus::Ready(cap), &r, None));
            assert!(
                j["cost"].is_null(),
                "{why} 时 cost 必须是 null（0 会被读成「不花钱」）：{j}"
            );
        }
    }

    /// ⚠️ **反向控制：不是登录问题的不许说成登录。**
    ///
    /// 守的是「入口只能从挑战头里拿」—— 超时那个错上根本没有
    /// `resource_metadata`，不能编一个出来，也不能顺手把 `needsAuth` 置真。
    ///
    /// 没这条的话，把 `needs_auth` 写成恒 `true` 也能过上面两条。
    #[test]
    fn 不是登录问题的不许说要登录() {
        let (r, _home) = fake_roots("probe-notauth");
        let j = to_json(&view_of(
            &cfg(None),
            &McpServerStatus::Ready(cap_timed_out()),
            &r,
            None,
        ));
        let c = &j["capability"];
        assert_eq!(c["needsAuth"], false, "超时不是登录问题：{j}");
        assert!(c["loginEntry"].is_null(), "没入口就是没入口，不许编：{j}");
        assert_eq!(c["fetched"], false, "它确实没取到：{j}");
        assert!(
            c["error"].as_str().is_some_and(|s| s.contains("超时")),
            "要能看出到底是什么原因：{j}"
        );
    }

    /// ⭐ **「取到了但零个工具」和「取不到」是两个不同的值。**
    ///
    /// 再加上 `declaresTools`，就能把「它说自己有工具却一个没给」（可疑）
    /// 和「它本来就没这个能力」（正常）也分开 —— 这里验的是**数据都在**，
    /// 怎么措辞是 UI 的事。
    #[test]
    fn 取到了零个和取不到不是同一个值() {
        let (r, _home) = fake_roots("probe-zero");

        // 真拿到了，只是 0 个工具，而且它自己说没 tools 能力 → 正常
        let j = to_json(&view_of(
            &cfg(None),
            &McpServerStatus::Ready(cap_with(vec![])),
            &r,
            None,
        ));
        assert_eq!(j["capability"]["fetched"], true, "确实取到了：{j}");
        assert_eq!(j["capability"]["declaresTools"], false, "它没说自己有：{j}");
        assert!(
            j["cost"].is_object(),
            "真取到就算 0 个也要给成本（0 是合法的）：{j}"
        );

        // 自报有 tools 能力，却一个都没给 → 可疑
        let j = to_json(&view_of(
            &cfg(None),
            &McpServerStatus::Ready(cap_declaring_tools(vec![])),
            &r,
            None,
        ));
        assert_eq!(j["capability"]["fetched"], true, "取到了：{j}");
        assert_eq!(
            j["capability"]["declaresTools"], true,
            "它说自己有工具，这个事实要传下去：{j}"
        );
    }

    /// **没起 / 挂了的时候，`capability` 必须是 `null`** —— 那是「不知道」，
    /// 不是「没问题」。
    ///
    /// 恒填一个 `fetched: true` 会让「没启动」也看起来像「工具面已确认」。
    ///
    /// ⚠️⚠️ **这条必须罚「字段缺失」，不能只看 `is_null()`**：
    /// 第一版写的就是 `j["capability"].is_null()` —— 它在**修复前也绿**
    /// （旧实现根本没这个字段，`j["capability"]` 照样是 `Null`），
    /// 也就是一条被坏实现满足的无效断言。要用 `get()` 分开
    /// 「没这个字段」和「字段是 null」。
    #[test]
    fn 停止和失败时_capability_字段在且为_null() {
        let (r, _home) = fake_roots("probe-none");
        let failed = McpServerStatus::Failed {
            why: "connection refused".into(),
            auth: None,
        };
        for (st, why) in [(McpServerStatus::Stopped, "没起"), (failed, "挂了")] {
            let j = to_json(&view_of(&cfg(None), &st, &r, None));
            let c = j.get("capability");
            assert!(
                c.is_some(),
                "{why} 时字段本身必须在（缺字段 = 前端拿不到这个键，跟 null 不是一回事）：{j}"
            );
            assert!(c.unwrap().is_null(), "{why} 时是「不知道」，必须 null：{j}");
        }
    }

    /// ⭐⭐ **`config_present`：盘上真有配置文件吗**（煊 2026-11-14 的判据）。
    ///
    /// 界面只显示 `true` 的 —— 因为 hub 回答的是「这份配置在哪些目录里有」。
    /// 没落盘 toml、只在内存注册表里的**没有目录**，出现在界面里
    /// 既无法开关也打不开，纯噪音。
    ///
    /// ⚠️ 红的样子：全 `true` ⇒ 界面把没 toml 的也列出来；
    ///    或者全 `false` ⇒ 界面一个都不显示（更糟，而且看着像「没装」）。
    /// ⭐⭐ **`initialize` 就 401：界面上必须长得出来「连接」按钮**（2026-11-29 真机）
    ///
    /// 跟上面那条是一对：上面守「非登录失败 ⇒ null」，这条守
    /// 「登录失败 ⇒ **不是** null，而且带着入口」。
    ///
    /// # 为什么判 JSON 而不判结构体
    ///
    /// 前端读的就是这串东西。中间的 `camelCase` 改名、`Option` 序列化
    /// 都是能默默错的地方 —— 结构体字段对、JSON 键名错，界面上照样没按钮。
    ///
    /// # 这条红的样子（修复前就长这样）
    ///
    /// ```text
    /// capability: null  ⇒  canConnect() == false  ⇒  不画「连接」
    /// ```
    #[test]
    fn 握手就_401_时_capability_要说要登录且带入口() {
        let (r, _home) = fake_roots("probe-needs-auth");
        let entry = "https://mcp.sentry.dev/.well-known/oauth-protected-resource/mcp";
        let st = McpServerStatus::Failed {
            why: "HTTP 401：这个 server 需要登录才能用".into(),
            auth: Some(AuthChallenge {
                resource_metadata: entry.into(),
            }),
        };

        let j = to_json(&view_of(&cfg(None), &st, &r, None));
        let c = j.get("capability").expect("字段必须在");
        assert!(
            !c.is_null(),
            "要登录不是「不知道」—— 填 null 的话界面 `canConnect()` 就是 false：{j}"
        );
        assert_eq!(
            c.get("needsAuth").and_then(|x| x.as_bool()),
            Some(true),
            "界面判的就是这个字段：{j}"
        );
        assert_eq!(
            c.get("loginEntry").and_then(|x| x.as_str()),
            Some(entry),
            "入口必须是挑战头原值（拼出来的会被 audience restrict 拒）：{j}"
        );
        assert_eq!(
            c.get("fetched").and_then(|x| x.as_bool()),
            Some(false),
            "没握手成功 —— 不许冒充「取到了 0 个」：{j}"
        );

        // `begin` 的前置也是同一个事实 —— 两个出口一起钉住
        assert_eq!(
            login_entry_of(&st).as_deref(),
            Some(entry),
            "`begin` 读不到入口的话，「连接」点了只会报错"
        );
    }

    #[test]
    fn config_present_按真实文件判断() {
        let (r, _home) = fake_roots("present");

        // 公共的真有一份配置
        std::fs::create_dir_all(r.mcp()).unwrap();
        std::fs::write(r.mcp().join("gitea.toml"), "").unwrap();
        // 私有的也真有一份
        std::fs::create_dir_all(r.profile_mcp("t1")).unwrap();
        std::fs::write(r.profile_mcp("t1").join("gitea.toml"), "").unwrap();

        let cases = [
            (cfg_owner("gitea", None), true, "公共 gitea 有 toml"),
            (
                cfg_owner("t1.gitea", Some("t1")),
                true,
                "t1 的 gitea 有 toml",
            ),
            (cfg_owner("t2.gitea", Some("t2")), false, "t2 的目录里没有"),
            (cfg_owner("ghost", None), false, "没有 toml"),
            (cfg_owner("phantom", None), false, "没有 toml"),
        ];

        for (c, expect, why) in cases {
            let j = to_json(&view_of(&c, &McpServerStatus::Stopped, &r, None));
            assert_eq!(
                j["configPresent"], expect,
                "{why} ⇒ config_present 该是 {expect}：{j}"
            );
        }
    }

    /// ⚠️⚠️ **`endpoint` 里绝不能出现环境变量**（安全判据）。
    ///
    /// `McpTransport::Stdio.env` 存的是**展开后的真 token**（加载时
    /// `${secret:gitea}` 就被替换掉了）。它一旦进了 endpoint，就会出现在
    /// 界面截图、issue 附件、别人转发给同事的图里。
    ///
    /// ⚠️ 红的样子：界面副标题上明晃晃写着 `GITEA_ACCESS_TOKEN=ghp_xxx`。
    #[test]
    fn endpoint_绝不带环境变量() {
        let (r, _home) = fake_roots("endpoint");
        let mut c = cfg(None);
        c.transport = McpTransport::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "@magpie/mcp-hub".into()],
            env: vec![("GITEA_ACCESS_TOKEN".into(), "ghp_SUPER_SECRET_VALUE".into())],
        };
        let j = to_json(&view_of(&c, &McpServerStatus::Stopped, &r, None));
        let ep = j["endpoint"].as_str().expect("endpoint 该是字符串");

        // ① 命令和参数要在（那是给人认东西的）
        assert!(ep.contains("npx"), "要能认出怎么起的：{ep}");
        assert!(ep.contains("@magpie/mcp-hub"), "参数要带上：{ep}");
        // ② ⚠️ 密钥一个字都不能有
        assert!(!ep.contains("ghp_"), "密钥泄漏进 endpoint 了：{ep}");
        assert!(
            !ep.contains("GITEA_ACCESS_TOKEN"),
            "环境变量名也不该出现：{ep}"
        );
        assert!(!ep.contains("SUPER_SECRET"), "密钥值泄漏：{ep}");
    }

    /// `endpoint` 的两种传输都要有人话。
    #[test]
    fn endpoint_两种传输都是人话() {
        let (r, _home) = fake_roots("endpoint2");

        let mut c = cfg(None);
        c.transport = McpTransport::Http {
            url: "https://api.example.com/mcp".into(),
            headers: vec![],
        };
        let j = to_json(&view_of(&c, &McpServerStatus::Stopped, &r, None));
        assert_eq!(j["endpoint"], "https://api.example.com/mcp");

        let mut c = cfg(None);
        c.transport = McpTransport::Stdio {
            command: "npx".into(),
            args: vec!["-y".into(), "@magpie/mcp-hub".into()],
            env: vec![],
        };
        let j = to_json(&view_of(&c, &McpServerStatus::Stopped, &r, None));
        assert_eq!(j["endpoint"], "npx -y @magpie/mcp-hub");
    }

    /// 空工具面 ⇒ 成本是 0（不是 null）—— 它**真测过了**，就是一个都没有。
    #[test]
    fn 空工具面是真零不是未检测() {
        let (r, _home) = fake_roots("empty");
        let j = to_json(&view_of(
            &cfg(None),
            &McpServerStatus::Ready(cap_with(vec![])),
            &r,
            None,
        ));
        assert!(j["cost"].is_object(), "Ready 了就该有 cost 对象：{j}");
        assert_eq!(j["cost"]["toolsTokensEst"], 0, "空工具面就是 0：{j}");
    }
}

#[cfg(test)]
mod webview_args_tests {
    use super::{compose_browser_args, debug_webview_args_from, WRY_DEFAULT_DISABLE_FEATURES};

    /// ⭐ **防回归的主断言**：wry 默认关的那三个组件，必须还在参数串里。
    ///
    /// 为什么它是主断言：漏了**不会报错** —— WebView2 会重新启用自带的 PDF 查看器 /
    /// SmartScreen，而 legion 的 PDF 预览走自己的 pdfjs。
    /// 症状是「PDF 预览行为变了」，跟「加了个调试参数」在因果上隔了十万八千里。
    #[test]
    fn 默认的三个_disable_features_永远在() {
        for extra in [
            "",
            "   ",
            "--remote-debugging-port=9222",
            "--remote-debugging-port=9222 --disable-features=foo",
        ] {
            let got = compose_browser_args(extra);
            for feat in ["msWebOOUI", "msPdfOOUI", "msSmartScreenProtection"] {
                assert!(
                    got.contains(feat),
                    "参数串里丢了 {feat}（输入 {extra:?}，得到 {got:?}）—— \
                     这会让 WebView2 重新启用自带组件，PDF 预览行为悄悄改变"
                );
            }
            assert!(
                got.contains("--disable-features"),
                "连 --disable-features 都没有（输入 {extra:?}）"
            );
        }
    }

    #[test]
    fn 空输入只留默认的_disable_features() {
        let want = format!(
            "--disable-features={}",
            WRY_DEFAULT_DISABLE_FEATURES.join(",")
        );
        assert_eq!(compose_browser_args(""), want);
        assert_eq!(compose_browser_args("   "), want);
        assert_eq!(compose_browser_args("\n\t "), want);
    }

    #[test]
    fn 额外的参数被保留且补上默认值() {
        let got = compose_browser_args("--remote-debugging-port=9222");
        assert!(got.starts_with("--remote-debugging-port=9222"));
        assert!(got.contains(&WRY_DEFAULT_DISABLE_FEATURES.join(",")));
        // 两段之间要有空格，不能粘成一个 token
        assert!(got.contains(" "), "拼出来没有分隔符：{got:?}");
    }

    /// ⚠️ 这条钉的是「**合并**而不是覆盖」：调用方写的 feature 不能丢。
    ///
    /// 第一版这条叫「完全尊重」（原样返回），结果跟上面的主断言直接矛盾 ——
    /// 两条规则不可能同时成立。现在改成两边都要。
    #[test]
    fn 自己写的_features_被合并而不是丢掉() {
        let got = compose_browser_args("--remote-debugging-port=9222 --disable-features=foo,bar");

        // 调用方的没丢
        assert!(got.contains("foo"), "调用方的 feature 丢了：{got:?}");
        assert!(got.contains("bar"), "调用方的 feature 丢了：{got:?}");
        // 默认的三项也在
        for feat in WRY_DEFAULT_DISABLE_FEATURES {
            assert!(got.contains(feat), "默认的 {feat} 丢了：{got:?}");
        }
        // 而且**只能有一个** --disable-features（两个同名参数行为取决于解析顺序）
        assert_eq!(
            got.matches("--disable-features=").count(),
            1,
            "出现了多个 --disable-features：{got:?}"
        );
        // 端口参数也还在
        assert!(got.starts_with("--remote-debugging-port=9222"));
    }

    /// 自己写的 `--disable-features` 不在末尾时，后面的参数不能被吃掉。
    #[test]
    fn disable_features_后面还有参数时不丢() {
        let got = compose_browser_args("--disable-features=foo --lang=zh-CN");
        assert!(got.contains("foo"), "{got:?}");
        assert!(got.contains("--lang=zh-CN"), "后面的参数被吃掉了：{got:?}");
    }

    /// 重复写同一个 feature 不能变成重复项（去重）。
    #[test]
    fn 重复的_feature_被去重() {
        let got = compose_browser_args("--disable-features=msPdfOOUI,msPdfOOUI");
        assert_eq!(
            got.matches("msPdfOOUI").count(),
            1,
            "同一个 feature 重复了：{got:?}"
        );
    }

    #[test]
    fn 首尾空白被裁掉() {
        let got = compose_browser_args("  --remote-debugging-port=9222  ");
        assert!(!got.starts_with(' '), "首部还有空白：{got:?}");
        assert!(got.starts_with("--remote-debugging-port=9222"));
    }

    /// 「没设环境变量」和「设了空串」必须都是 None —— 不能把空串当成「要开调试」。
    #[test]
    fn 没设或空白都等于没开() {
        assert_eq!(debug_webview_args_from(None), None);
        assert_eq!(debug_webview_args_from(Some("")), None);
        assert_eq!(debug_webview_args_from(Some("   ")), None);
        assert_eq!(debug_webview_args_from(Some("\t\n")), None);
    }

    #[test]
    fn 设了就把完整的串交出去() {
        let got =
            debug_webview_args_from(Some("--remote-debugging-port=9222")).expect("设了就该有值");
        assert!(got.contains("--remote-debugging-port=9222"));
        assert!(got.contains("msPdfOOUI"), "默认的也要带上：{got:?}");
    }
}

#[cfg(test)]
mod mcp_lock_gate {
    //! **静态闸门**：真往返（调工具 / 读 UI 资源 / 起进程）不许拿整把 manager 锁（#812）。
    //!
    //! # 为什么需要一条闸门
    //!
    //! `Arc<Mutex<McpManager>>` 是**全平台一把**的锁，而 `tools/call` 是一次
    //! 真往返（最长 120s，HTTP/stdio 同值）、`start` 是 spawn + 握手（最长 30s）。拿着它做这些事，
    //! 一个坏 server 就能让所有人的 MCP 操作排队。
    //!
    //! 2026-11-22 拆了锁（`call_tool_shared` / `read_ui_shared` / `start_one_shared`），
    //! 但**这仍然只是调用纪律，不是类型保证** —— 下一个人写 `with_mcp(|m| m.call_tool(…))`
    //! 照样能编过，且单测全绿（测试不碰这层）。
    //!
    //! # 判据 + 三条自检（没有自检的闸门本身就是假绿）
    //!
    //! | 自检 | 防的是 |
    //! |---|---|
    //! | [`扫描器能抓到违规样本`] | 扫描器坏了 ⇒ 什么都不报（静默通过）|
    //! | [`注释里写着不算`] | 只在注释里写一句 `m.call_tool(…)` 就算「有」|
    //! | [`合规写法不被冤枉`] | 无差别报违规 ⇒ 没有区分力 |
    //!
    //! ⚠️ 第二条是本仓库真踩过的坑：`launch.rs` 那条漏锁用例的注释里正好写着
    //! 「必须拿 TEST_SERIAL」，只做子串匹配的扫描器就把它读成「有锁」放过了。

    /// 本模块自己的开头 —— 扫 `main.rs` 时从这里砍掉（闸门不扫自己）。
    const SELF_MARK: &str = "mod mcp_lock_gate {";

    /// 违规形状：**真往返方法**被直接调在 `m` 上。
    const FORBIDDEN: &[&str] = &[
        ".call_tool(",     // 调工具（最长 120s，HTTP/stdio 同值）
        ".read_ui(",       // 读 UI 资源（同样一次真往返）
        ".read_resource(", // 更底层的那一个
        ".start(",         // spawn + 握手（最长 30s）
    ];

    /// 一行是不是**真代码**（不是注释）。
    ///
    /// ⚠️ 只认行首：`//` 开头的是注释，`///` / `//!` 也是（都被 `//` 覆盖）。
    fn is_code(line: &str) -> bool {
        let t = line.trim_start();
        !t.starts_with("//")
    }

    /// 返回 `(行号, 那一行)` 的违规清单。
    fn offences(src: &str) -> Vec<(usize, String)> {
        src.lines()
            .enumerate()
            .filter(|(_, l)| is_code(l))
            .filter(|(_, l)| FORBIDDEN.iter().any(|p| l.contains(p)))
            .map(|(i, l)| (i + 1, l.trim().to_string()))
            .collect()
    }

    #[test]
    fn 扫描器能抓到违规样本() {
        let bad = "let mut m = x.lock()?;\nm.call_tool(&id, &tool, args)";
        let got = offences(bad);
        assert_eq!(got.len(), 1, "违规样本没被抓到，闸门是假的：{got:?}");
        assert!(got[0].1.contains("call_tool"));
    }

    #[test]
    fn 注释里写着不算() {
        let commented =
            "// 以前这里是 m.call_tool(&id, &tool, args)，别写回来\n/// m.start(&id) 也不行";
        assert!(
            offences(commented).is_empty(),
            "注释被当成代码了 —— 那闸门会一直红，人就会去删闸门"
        );
    }

    #[test]
    fn 合规写法不被冤枉() {
        let good = "legion_core::mcp::manager::call_tool_shared(&self.mcp, id, tool, args)\n\
                    legion_core::mcp::manager::start_one_shared(mcp, &id)";
        assert!(
            offences(good).is_empty(),
            "合规写法被误报了：{:?}",
            offences(good)
        );
    }

    /// ⭐ 真正的判据：**本 crate 的源码里一处都不该有**。
    #[test]
    fn 壳里没有拿着整把锁做真往返的地方() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap_or_else(|e| panic!("读不到 {dir:?}：{e}"))
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().map(|x| x == "rs").unwrap_or(false))
            .collect();
        files.sort();
        assert!(!files.is_empty(), "{dir:?} 里一个 .rs 都没有 —— 路径变了？");

        let mut all = Vec::new();
        for f in &files {
            let src = std::fs::read_to_string(f).unwrap_or_else(|e| panic!("读不到 {f:?}：{e}"));
            // ⚠️ 闸门**不扫自己**：本模块里既有那几条 FORBIDDEN 字面量，又有
            //    「违规样本」用例的字符串 —— 扫自己的话它永远红。
            //    代价：写在 `mod mcp_lock_gate` **之后**的代码不在覆盖范围
            //    （它是文件最后一项，实际不会漏）。宁可说清，不要留暗坑。
            let body: &str = if f.file_name().map(|n| n == "main.rs").unwrap_or(false) {
                let i = src.find(SELF_MARK).unwrap_or_else(|| {
                    panic!("main.rs 里找不到闸门自己（{SELF_MARK}）—— 被挪走了？")
                });
                &src[..i]
            } else {
                &src
            };
            for (line, text) in offences(body) {
                all.push(format!("{}:{line}: {text}", f.display()));
            }
        }
        assert!(
            all.is_empty(),
            "这些地方拿着整把 manager 锁做真往返（一个坏 server 会拖住全平台）：\n{}\n\
             ⇒ 改成 `call_tool_shared` / `read_ui_shared` / `start_one_shared`（core 里的三段式）。",
            all.join("\n")
        );
    }
}

#[cfg(test)]
mod paths_exist_tests {
    use super::probe_one_path;

    fn tmp(name: &str) -> std::path::PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!("legion-paths-exist-{}-{name}", std::process::id()));
        p
    }

    /// 三态里两个**明确**的情形（`None` 那一支靠不住，见下面的注释）
    #[test]
    fn 存在是真_不存在是假_不是同一个值() {
        let f = tmp("a.txt");
        std::fs::write(&f, b"x").expect("写临时文件");
        let missing = tmp("never-created.txt");
        let _ = std::fs::remove_file(&missing);

        let got = probe_one_path(f.to_str().expect("utf8 路径"));
        let gone = probe_one_path(missing.to_str().expect("utf8 路径"));
        let _ = std::fs::remove_file(&f);

        assert_eq!(got, Some(true));
        assert_eq!(gone, Some(false));
        // 自检：两个值必须真的不同，否则上面两条断言可以同时成立于「恒返回同一值」
        assert_ne!(got, gone);
    }

    /// 目录也算「在」—— 卡片不只能指向文件（`revealInFolder` 对目录也能用）
    #[test]
    fn 目录也算存在() {
        let d = std::env::temp_dir();
        assert_eq!(probe_one_path(d.to_str().expect("utf8 路径")), Some(true));
    }

    // ⚠️ `None`（不知道）这一支**没有测**：权限不足 / 路径过长的错误 kind
    // 在 Windows 和 Linux 上不同（EACCES vs ERROR_PATH_NOT_FOUND…），
    // 写死任一个都是平台相关假红。要验它只能靠真机上拿一个确实读不了的路径，
    // 而这轮没做 —— 不写成“验过了”。
}

/// #1095 的判据本体 —— **release 的级别下，维护日志必须真落盘**。
#[cfg(test)]
mod say_startup_tests {
    use super::*;
    use legion_core::logging::{LogConfig, LogLevel, LogRecord, LogSource, LogWriter};

    /// 复刻 release：`LogLevel::default_for_build()` 在 release 就是 `Warn`。
    fn writer_at(dir: &std::path::Path, level: LogLevel) -> LogWriter {
        let mut cfg = LogConfig::new(dir);
        cfg.level = level;
        LogWriter::new(cfg)
    }

    fn read_jsonl(dir: &std::path::Path) -> String {
        let mut out = String::new();
        for e in std::fs::read_dir(dir).expect("列日志目录") {
            let p = e.expect("目录项").path();
            if p.extension().and_then(|s| s.to_str()) == Some("jsonl") {
                out.push_str(&std::fs::read_to_string(&p).expect("读日志"));
            }
        }
        out
    }

    /// ⭐ **正负对照在同一份日志里**。
    ///
    /// 正向：`Warn` / `Error` 两个出口都必须落盘（这是 release 下唯一能看见的形式）。
    /// 负向：同一个 writer、同一个目录，直接塞一条 `Info` —— **必须被丢掉**。
    ///
    /// 负向那半格不是凑数的：它验的正是 #1095 的**机制**（`default_for_build()`
    /// 在 release 是 `Warn` ⇒ Info 级静默丢弃）。没有它，「Warn 能写」这条在
    /// debug 构建里也绿，而 release 里照样 0 条 —— 就是这单原来的形状。
    ///
    /// `say_startup` 现在接的是 [`StartupLevel`]，**类型上就传不进 Info**；
    /// 所以这里绕过它直接 `log.write` 验闸门本身。
    #[test]
    fn maintenance_log_lands_at_release_level_but_not_at_info() {
        let tmp = tempfile::tempdir().expect("临时目录");
        let log = writer_at(tmp.path(), LogLevel::Warn);

        // 正：正常路径（Warn）+ 错误路径（Error）
        say_startup(
            &log,
            "s-1",
            StartupLevel::Warn,
            "[legion] 历史图片转无损 WebP：转 380 张".to_string(),
            Some(serde_json::json!({ "imagesConverted": 380 })),
        );
        say_startup(
            &log,
            "s-1",
            StartupLevel::Error,
            "[legion] 工具历史 TTL 清理失败".to_string(),
            None,
        );

        // 负：同一个 writer 下的 Info —— 必须落不了盘
        log.write(LogRecord::new(
            LogSource::Rust,
            LogLevel::Info,
            "这一条不该出现".to_string(),
        ))
        .expect("write 本身不该报错");

        let body = read_jsonl(tmp.path());

        // —— 正对照：两个出口都在，而且字段/会话跟着走
        assert!(body.contains("转 380 张"), "Warn 级维护日志没落盘：{body}");
        assert!(
            body.contains("\"imagesConverted\":380"),
            "结构化字段丢了：{body}"
        );
        assert!(
            body.contains("TTL 清理失败"),
            "Error 级维护日志没落盘：{body}"
        );
        assert!(body.contains("s-1"), "session 没写进去：{body}");
        // 两行都要在：防止「只落了最后一条」也算绿
        let n = body.lines().filter(|l| l.contains("[legion]")).count();
        assert_eq!(
            n, 2,
            "应该恰好 2 行维护日志（Warn + Error），实际 {n} 行：{body}"
        );

        // —— 负对照：Info 必须被闸门丢掉（这就是 #1095 的机制）
        assert!(
            !body.contains("这一条不该出现"),
            "Warn writer 竟然落了 Info —— 级别闸门失效，整个修法的前提没了：{body}"
        );
    }

    /// ⭐⭐ #1657 尾巴：两条 `[account]` 启动日志必须走 `say_startup`（stderr + JSONL 双写）。
    ///
    /// `windows_subsystem = "windows"` 的 release 包没 console，`eprintln!` 直写等于
    /// 没写（leevirs 评论 25696：`~/.legion/logs/*.jsonl` 里 grep 不到 `[account]`）。
    /// 漏了它：#1669 的文案「正式版仍报请看启动日志里 [account] 那行」就指回一个空处。
    ///
    /// 源码闸门（`main()` 里那块装配不好单测）：截掉 `#[cfg(test)]` 之后的生产代码，
    /// 钉住两点——没有 `eprintln!("[account]…` 直写；两条 `[account]` 消息仍在。
    #[test]
    fn account_lines_go_through_say_startup() {
        let src = include_str!("main.rs");
        let cut = src.find("#[cfg(test)]").unwrap_or(src.len());
        let prod = &src[..cut];
        assert!(
            !prod.contains("eprintln!(\"[account]"),
            "又有 [account] 行走 eprintln! 直写 —— release 包看不见"
        );
        assert!(
            prod.contains("\"[account] 账户数据源"),
            "生产代码里找不到「已装上」那条 [account] 消息"
        );
        assert!(
            prod.contains("\"[account] 没有账户数据源"),
            "生产代码里找不到「没有账户数据源」那条 [account] 消息"
        );
    }
}

/// ⭐ **装成功翻译的判据测试**（install_mcp_server 把 needs-auth 翻成带 capability 的成功）。
///
/// ⚠️ 这个模块必须放在文件**最末尾**：`providers_cmds` 的静态闸门用 `include_str!("main.rs")`
/// 并在**第一个** `#[cfg(test)]` 处截断当「生产代码」。放中间会让它截掉后面的生产函数
/// （`resolve_provider_sources`）而误报红。放末尾不改变那个截点（仍是原来的第一处）。
#[cfg(test)]
mod install_result_for_webui_tests {
    use super::install_result_for_webui;
    use legion_core::domain::mcp::AuthChallenge;
    use legion_core::mcp::install::{InstallError, Installed};
    use std::path::PathBuf;

    fn needs_auth_error() -> InstallError {
        InstallError::Handshake {
            id: "sentry-mcp".into(),
            path: PathBuf::from("/mcp/sentry-mcp.toml"),
            reason: "HTTP 401，需要登录".into(),
            auth: Some(AuthChallenge {
                resource_metadata:
                    "https://mcp.sentry.dev/.well-known/oauth-protected-resource/mcp".into(),
            }),
        }
    }

    /// ⭐ 核心：needs-auth 从「错误文字墙」变成「带结构化 capability 的成功」。
    /// 界面据此走成功回执 + 跳「已安装」展开，不再把 RFC 9728 拍到用户脸上。
    #[test]
    fn 要登录的握手失败翻成带_needs_auth_的_installed() {
        let out = install_result_for_webui(Err(needs_auth_error())).expect("该是 Ok");
        assert_eq!(out.id, "sentry-mcp");
        assert_eq!(out.toml, PathBuf::from("/mcp/sentry-mcp.toml"));
        let cap = out.capability.expect("必须带 capability");
        assert!(!cap.fetched, "工具面没取到");
        assert!(cap.needs_auth, "界面靠这个字段画「连接」按钮");
        assert_eq!(
            cap.login_entry.as_deref(),
            Some("https://mcp.sentry.dev/.well-known/oauth-protected-resource/mcp"),
            "入口必须是挑战头原值，不拼不猜"
        );
        assert_eq!(cap.error.as_deref(), Some("HTTP 401，需要登录"));
    }

    /// 负控：auth:None 的握手失败（命令不在 PATH 那种）**不许**被翻成成功。
    #[test]
    fn 非登录的握手失败仍是错误() {
        let e = InstallError::Handshake {
            id: "broken".into(),
            path: PathBuf::from("/mcp/broken.toml"),
            reason: "command not found".into(),
            auth: None,
        };
        let err = install_result_for_webui(Err(e)).expect_err("该是 Err");
        assert!(err.contains("command not found"), "原错误不能丢：{err}");
        assert!(!err.contains("needsAuth"), "别暴露内部字段给文本错误");
    }

    /// 负控：其它真实失败（写盘）原样透传。
    #[test]
    fn 写盘失败原样透传() {
        let e = InstallError::Write {
            path: PathBuf::from("/mcp/x.toml"),
            reason: "permission denied".into(),
        };
        let err = install_result_for_webui(Err(e)).expect_err("该是 Err");
        assert!(err.contains("permission denied"), "{err}");
    }

    /// Ok 直通：正常安装不被改动（含它自己的 capability）。
    #[test]
    fn 正常安装直通() {
        let ok = Installed {
            id: "healthy".into(),
            toml: PathBuf::from("/mcp/healthy.toml"),
            replaced: true,
            tool_count: 3,
            tools: vec!["a".into(), "b".into(), "c".into()],
            capability: None,
            warnings: vec![],
        };
        let out = install_result_for_webui(Ok(ok)).expect("该是 Ok");
        assert_eq!(out.id, "healthy");
        assert_eq!(out.tool_count, 3);
        assert!(out.replaced, "直通不丢 replaced");
    }
}

/// ⭐ **`buildInfo` 的 JSON 键契约**（#1608）—— `contract.ts::buildInfo` 读的是
/// `profile` / `isDev` / `version` / `buildId`，这里逐个钉住。
///
/// ⚠️ 这个模块必须放在文件**最末尾**：`providers_cmds` 的静态闸门用 `include_str!("main.rs")`
/// 并在**第一个** `#[cfg(test)]` 处截断当「生产代码」。#1608 第一版就把它插在
/// `build_info()` 下面，把 `resolve_provider_sources` 一起截掉 ⇒ 闸门红（#1287 同一坑）。
#[cfg(test)]
mod build_info_tests {
    use super::*;

    /// 负向验证：把 `#[serde(rename_all = "camelCase")]` 删掉 ⇒ 这里红（#1608 闸门那一格的 Rust 侧）。
    #[test]
    fn build_info_json_keys_match_contract() {
        let v = serde_json::to_value(build_info()).unwrap();
        assert_eq!(v["isDev"], serde_json::Value::Bool(cfg!(dev)));
        assert_eq!(v["profile"], if cfg!(dev) { "dev" } else { "release" });
        assert!(v["version"].is_string());
        assert!(v["buildId"].is_string());
        assert!(
            v.get("is_dev").is_none() && v.get("build_id").is_none(),
            "旧 snake_case 键会让前端读 undefined（isDev）/ v0.8.4 · undefined（buildId）"
        );
    }
}
