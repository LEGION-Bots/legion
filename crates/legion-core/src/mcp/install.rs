//! **装一个 MCP server** —— 写盘 + 注册 + 握手，唯一一份实现。
//!
//! ## 为什么在 core，不在 tool 里（issue #798）
//!
//! 这段逻辑原来住在 `legion-ides/src/mcp_manager_tool.rs::action_install`
//! （287 行），**唯一入口是 agent 工具**。后果：
//!
//! | 谁想装 | 能不能 |
//! |---|---|
//! | agent（调 `legion_mcp action=install`） | ✅ |
//! | **人（点界面上的卡片）** | ❌ 没有这条路 |
//!
//! 于是界面上那个「安装」根本没有实现 —— `installTarget` 设了，没人渲染。
//! 而现在要在 core 里做，是因为**两个调用方**（tool / IPC）必须走同一段逻辑：
//! 抄一遍就一定会分叉，而分叉的症状是「agent 装的对、人装的不对」。
//!
//! ## 它到底做几件事
//!
//! ```text
//! ① 校验短名 + 拼完整 id        （唯一一处拼 id 的地方）
//! ② 展开 ${secret:}            ← 失败 ⇒ 一个字节都不写盘
//! ③ 落盘（引用形式，原子写）
//! ④ 短锁：替换旧注册 + 注册新的
//! ⑤ 锁外：握手（最长 30 秒）    ← 绝不能持锁
//! ⑥ 短锁：收编结果
//! ```
//!
//! ## ⚠️ 两条纪律，都是踩坑换来的
//!
//! **落盘用引用、注册用展开后的** —— 两者**不能是同一份**：
//!
//! | 位置 | 该是什么 | 为什么 |
//! |---|---|---|
//! | 磁盘 toml | `"${secret:t1gitea}"` | 配置可以到处飞，真值只留在原地 |
//! | 内存 config | 真值 | 起进程要真值，它是 `Command::env()` 的参数 |
//!
//! 2026-11-13 混用过一次：进程 env 里是字面量 `${secret:t1gitea}`，
//! gitea-mcp 报 `invalid token`，**必须重启 legion 才好**（重启走 `load_one`，它天然会展开）。
//!
//! 其中 ④⑤ 与「删」相反：`remove` 是 **收进程 → 移文件 → 摘注册 → 清状态**
//! （顺序不能乱，见 [`remove`] 的注释）。
//!
//! **握手绝不持锁** —— 那份 `McpManager` 是全平台共享的，卡住的代价是
//! `list` / HUD / 别的 agent 的 attach 全部排队 30 秒（issue #464）。

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use crate::domain::mcp::{
    AuthChallenge, Icon, McpError, McpServerConfig, McpServerStatus, McpTransport, ServerCapability,
};
use crate::domain::scope::Scope;
use crate::paths::Roots;

use super::loader::{expand_secrets_scoped, write_config_atomic};
use super::manager::{connect_one, McpManager};

/// 装一个 server 要什么。
///
/// ⚠️ **`short` 是短名，不是完整 id** —— 前缀由 [`qualify`] 按 `owner` 加。
///
/// 为什么不让调用方直接传 `id`：那样它得自己拼前缀，而拼错（`t1.t1.gitea`）
/// 的症状是「装好了但 attach 找不到」，报错里只有「没有叫 t1.gitea 的 server」，
/// **看不出是双前缀造成的**。让调用方碰不到完整 id，这一类错就不存在。
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallRequest {
    /// 短名（`gitea` / `apogee`）。不能含 `.` `/` `\`，不能为空。
    pub short: String,
    /// 显示名。`None` ⇒ 用短名。
    pub name: Option<String>,
    /// 归属：`Some(agent)` = 那个 agent 的私人；`None` = 公共。
    ///
    /// ⚠️ **这是「机制」，不是「策略」** —— core 只管「装到按 owner 算出来的地方」，
    /// 不管「谁能指定谁」。策略在两个调用方各自的边界上：
    ///
    /// | 调用方 | owner 从哪来 | 为什么 |
    /// |---|---|---|
    /// | ides tool | `LegionScope`（agent 自己） | `to=` 参数是假原语（#444） |
    /// | IPC（人） | 界面选的 | 人本来就有全权 |
    pub owner: Option<String>,
    pub transport: McpTransport,
    /// ⭐ 装的是不是 dgc 自营 MCP（#1657）—— 带标记的 registry 条目安装时为 true。
    /// 默认 false；落进 toml（`dgc_credential`），重启后读回来。
    ///
    /// ⚠️ IPC（`install_mcp_server`）把前端 JS 对象直接反序列化成这个结构。
    /// 本结构 `rename_all = "camelCase"` ⇒ JSON 侧是 **`dgcCredential`**（`alias`
    /// 兜住旧的 snake 写法）。没有它的话 serde 静默忽略未知键 → default →
    /// false → 装完不注 `X-DGC-Credential`（#1657 ten 审出的断链）。
    #[serde(default, alias = "dgc_credential")]
    pub dgc_credential: bool,
    /// ⭐ **图标 URL**（安装时从 registry 条目原样传）—— 校验后写进 toml `icon`，
    /// 界面在 server 没自报 icons 时兜底显示。非法地址不拦安装、只丢图标 + warning。
    ///
    /// ⚠️ 写出来的 toml 带 `icon` 键，旧版 legion（`deny_unknown_fields`）会整份加载
    /// 失败 ⇒ 跨版本契约，发版顺序由 release owner 排（见 `to_toml` 注释）。
    #[serde(default)]
    pub icon: Option<String>,
}

/// 装成了。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    /// 完整 id（含 `<owner>.` 前缀）—— **必须回显给调用方**。
    ///
    /// 调用方传的是短名 `gitea`，实际注册名是 `t1.gitea`。不回显的话，
    /// 它下一步 `attach gitea` 会失败，而**不知道为什么会失败**。
    pub id: String,
    /// 实际写到的文件。
    pub toml: PathBuf,
    /// 这个 id 在注册表里**原本就有**（被替换了）。
    ///
    /// ⚠️ 判据是「注册表里有没有」，不是「磁盘上文件在不在」——
    /// 后者在覆盖安装时恒为 true（文件本来就在，马上就重写），
    /// 永远反映不了「替换了旧注册」这件事。
    pub replaced: bool,
    /// 握手拿到的工具数 / 工具名。
    ///
    /// ⚠️ **只在 `capability.fetched == true` 时有意义** —— 取不到工具面时
    /// 这里也是 `0`，但那是「不知道」而不是「没有」。判就判 [`Self::capability`]，
    /// 别用 `tool_count == 0` 反推（#1058 阶段 0.5）。
    pub tool_count: usize,
    pub tools: Vec<String>,
    /// ⭐ **能力面到底怎么了**（#1058 阶段 0.5）。
    ///
    /// `None` = **没尝试连**（server 是 `enabled = false`）—— 那是「不知道」，
    /// 不是「没工具」。
    ///
    /// ⚠️ 有了它，「装好并握手成功（0 个工具）」那句话才能被换成真话：
    /// 2026-11-28 实测，`initialize` 通 / `tools/list` 401 的 server 走完全文文案，
    /// 人看不出要登录。
    pub capability: Option<CapabilityOutcome>,
    /// 明文密钥警告（**只警告不拦**，临时调试有正当用法）。
    pub warnings: Vec<String>,
}

/// 握手之后，能力面那一步的结果（`Installed::capability` 的值）。
///
/// ⚠️ 四个字段一起看，不要只读一个：
///
/// | `fetched` | `needs_auth` | 含义 |
/// |---|---|---|
/// | `true` | `false` | 拿到了（`tool_count` 可以是 0，那是真没工具） |
/// | `false` | `true` | **要登录** —— `login_entry` 是它给的入口 |
/// | `false` | `false` | 没拿到，且不是登录问题（超时 / 协议错 / 5xx） |
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityOutcome {
    /// 工具面取到了没有
    pub fetched: bool,
    /// 没取到，而且 server 说了要先登录
    pub needs_auth: bool,
    /// server **自己在 `initialize` 里说**它支持 `tools`（`capabilities.tools`）。
    ///
    /// ⚠️ 只在 `fetched == true && tool_count == 0` 时有用：那时它区分
    ///     「它说自己有工具却一个都没给」（可疑）和「它本来就没这个能力」（正常）。
    pub declares_tools: bool,
    /// 登录入口（RFC 9728 受保护资源元数据地址）—— `needs_auth` 时一定有
    pub login_entry: Option<String>,
    /// 没取到的原始原因（取到了就是 `None`）
    pub error: Option<String>,
}

impl CapabilityOutcome {
    /// 从注册表里那份 capability 投影出来。
    ///
    /// ⭐ `pub` 而不是私有：**UI 也要看这个**（#1058 阶段 0.6）。
    /// 列表页的 `McpServerView` 和 install 的回执是**同一个问题的两个出口**
    /// ——「这个 server 的工具面到底怎么了」。两边各写一份投影，就会出现
    /// 「install 说要登录、列表页说 0 个工具」那种自相矛盾（同一个字符串两个答案）。
    pub fn from_cap(cap: &ServerCapability) -> Self {
        let reason = cap.probe.reason();
        Self {
            fetched: cap.probe.fetched(),
            needs_auth: cap.probe.is_needs_auth(),
            declares_tools: cap.declared.tools,
            login_entry: reason.and_then(McpError::login_entry).map(str::to_string),
            error: reason.map(ToString::to_string),
        }
    }

    /// 从注册表 `Failed { auth: Some(_) }` 投影 —— **`initialize` 就 401 那条路**。
    ///
    /// # 为什么需要第二个构造入口
    ///
    /// [`Self::from_cap`] 拿的是 `ServerCapability`，而那个东西只在
    /// **握手成功**之后才存在。「`initialize` 就回 401」的 server（Sentry
    /// 2026-11-29 实测）永远到不了那里 —— 它停在 `Failed`。
    ///
    /// 不给第二个入口的话，同一个事实（"要你先登录"）在界面上有两种形状：
    ///
    /// | 401 出现在 | 投影出来的 |
    /// |---|---|
    /// | `tools/list` | `{needsAuth: true, loginEntry: "…"}` |
    /// | `initialize` | `null`（看着像「能力面未知」）|
    ///
    /// ⇒ 两个出口必须是**同一个类型**，否则界面必须写两套判断，然后它们早晚不一致。
    ///
    /// ⚠️ `declares_tools = false` 的语义：「握手都没完，没问到它声明了什么」——
    /// 不是「它说它没有」。这个字段只在 `fetched == true` 时有意义，
    /// 而这里 `fetched = false`。
    pub fn from_auth_challenge(challenge: &AuthChallenge, why: &str) -> Self {
        Self {
            fetched: false,
            needs_auth: true,
            declares_tools: false,
            login_entry: Some(challenge.resource_metadata.clone()),
            error: Some(why.to_string()),
        }
    }
}

/// 从一个 server 的注册表状态里取「登录入口」（RFC 9728 受保护资源元数据地址）。
///
/// # 两个观测点，不是一条路（`#1058` / `#1615`）
///
/// 「对方要登录」有两个地方能观测到，取决于 401 落在哪一步：
///
/// | 401 出现在 | 状态 | 入口在 |
/// |---|---|---|
/// | `tools/list` | `Ready(cap)` | `cap.probe` 里的 `NeedsAuth` |
/// | `initialize` | `Failed { auth: Some(_) }` | 那个 `AuthChallenge` |
///
/// ⚠️ **两个都没有 ⇒ `None`**，调用方要报错 —— 不拿 `mcp.url` / origin 去拼
///（猜出来的会被 audience restrict 拒）。
///
/// # 为什么下沉到 core
///
/// 这条投影原来只在壳里（`main.rs` 的 `login_entry_of`，`mcp_begin_auth` 用）。
/// `legion_mcp action=auth`（#1615）也要同一份判断 —— 两个出口各写一遍早晚漂。
/// 同一个事实的唯一出口。
pub fn login_entry_of(st: &McpServerStatus) -> Option<String> {
    match st {
        McpServerStatus::Ready(cap) => CapabilityOutcome::from_cap(cap).login_entry,
        McpServerStatus::Failed { auth: Some(c), .. } => Some(c.resource_metadata.clone()),
        McpServerStatus::Failed { auth: None, .. } | McpServerStatus::Stopped => None,
    }
}

/// install 失败的四种时机 —— **每一种的「盘上留下了什么」都不同**。
///
/// ⚠️ 分这个不是为了好看，是因为调用方要能回答用户「现在该去修哪里」：
///
/// | 变体 | 磁盘 | 注册表 | 用户该做什么 |
/// |---|---|---|---|
/// | `BadRequest` | 没动 | 没动 | 改输入 |
/// | `Expand` | **没动** | 没动 | 建 secret 文件 / 改名字 |
/// | `Write` | 可能半残（原子写保证不半残，但目录权限等） | 没动 | 查路径权限 |
/// | `Register` | **已写** | 没进 | 删掉那个文件 or 重试 |
/// | `Handshake` | **已写** | **已进（状态 Failed）** | 改配置后重装 |
#[derive(Debug)]
pub enum InstallError {
    /// 短名不合法（空 / 含 `.` `/` `\`）。
    BadRequest(String),
    /// `${secret:}` 展开失败 —— **一个字节都没写盘**。
    Expand(String),
    /// 建目录 / 写文件失败。
    Write { path: PathBuf, reason: String },
    /// 注册失败 —— **配置已写盘**。
    Register {
        id: String,
        path: PathBuf,
        reason: String,
    },
    /// 握手失败 —— **配置已写盘、已注册**（状态记成 Failed，HUD 看得见）。
    Handshake {
        id: String,
        path: PathBuf,
        reason: String,
        /// ⭐ 失败的**结构化那一半**：是不是「要登录」、入口在哪。
        ///
        /// # 为什么这也要有
        ///
        /// 这是同一个事实的**第四个出口**（前三个：`McpError` / 注册表 / List JSON）。
        /// 没有它，`Display` 会把「要登录」解释成「握手失败」，然后列出它的
        /// 三条常见原因 —— **PATH / token / 网络**。
        ///
        /// 2026-11-29 真机：Sentry `install` 后 agent 看到的就是那三条。
        /// 对一个明明是 401 的 server，那是在把人往三个错方向推。
        auth: Option<crate::domain::mcp::AuthChallenge>,
    },
    /// 共享锁中毒（别的线程 panic 过）。
    Poisoned,
    /// **配置已经删了**（文件在回收站、注册也摘了），但开关记录没清掉。
    ///
    /// ⚠️ 这个变体存在的理由：那一步失败的后果**跟别的不一样** ——
    /// 不是「删失败」，是「删成功了，但下次装同名会一装上就是关着的」。
    /// 混进 `Write` 的话，用户会以为配置还在。
    StateNotCleared { id: String, reason: String },
    /// 这份配置**没有磁盘文件可改**（运行时注册的 / 找不到）。
    ///
    /// ⚠️ 单独一个变体而不是塞进 `BadRequest`：调用方要能把
    /// 「你改的东西不对」和「这条压根没有文件」分开说 ——
    /// 后者不是用户的错，他可能是在一个没落盘配置的 server 上点了「设置」。
    NotEditable(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadRequest(m) => write!(f, "{m}"),
            Self::Expand(m) => write!(
                f,
                "env / headers 里的引用展开失败，**没有写盘**：{m}\n\n\
                 ⚠️ `${{secret:名字}}` 读的是 `<数据根>/secrets/名字`（agent 私人装则读它自己的）。\n\
                 先确认那个文件在、内容非空，再重试。"
            ),
            Self::Write { path, reason } => {
                write!(f, "写不了 {}：{reason}（**没有注册**）", path.display())
            }
            Self::Register { id, path, reason } => write!(
                f,
                "注册失败：{reason}\n\n\
                 配置已写到：{}\n\
                 不想要了就 remove id={id}。",
                path.display()
            ),
            // ⭐ **两种「握手没过」，两种说法**（#1058，2026-11-29）
            //
            // 以前不管为什么没过，都说「握手失败」+ 列三条常见原因。
            // 但对「对方 401 / 要你先登录」的 server，那三条**全是错的**：
            // 命令在 PATH 里、token 我们没在用（走 OAuth）、网络好好的。
            // 它们会把 agent 往三个错方向推，而真正的动作是「点连接」。
            Self::Handshake {
                id,
                path,
                reason,
                auth: Some(c),
            } => write!(
                f,
                "装上了配置，但**这个 server 要你先登录**：{reason}\n\n\
                 配置文件留着：{}\n\
                 注册名：{id}（状态是 Failed，HUD 看得见）\n\
                 登录入口（RFC 9728 受保护资源元数据）：{}\n\n\
                 → 到 legion 的 MCP 面板「已安装」里点「连接」，用系统浏览器走一次 OAuth。\n\
                 ⚠️ **不要**手拼 token 塞进 headers —— 会过期，而且我们没办法帮你刷新。",
                path.display(),
                c.resource_metadata
            ),
            Self::Handshake {
                id,
                path,
                reason,
                auth: None,
            } => write!(f,
                "装上了配置但**握手失败**：{reason}\n\n\
                 配置文件留着：{}\n\
                 注册名：{id}（状态是 Failed，HUD 看得见）\n\n\
                 常见原因：\n\
                 · 命令不在 PATH 或起不来（`which <command>` 看看；⚠️ Windows 上 `which npx` **有输出也不一定能跑** —— 有输出那个可能是无扩展名的 sh 脚本，CreateProcess 能跑的是 `npx.cmd`；现在会按 `.exe`→`.cmd`→`.bat` 自动解析，还失败就看 command 拼写）\n\
                 · token 没设（`echo $YOUR_TOKEN` 看空不空）\n\
                 · 网络不通 / 端口被占\n\n\
                 修好之后**再装一次会覆盖**这份配置；不想要了就 remove。",
                path.display()
            ),
            Self::Poisoned => write!(f, "MCP manager 锁中毒（别的线程 panic 过）"),
            Self::NotEditable(m) => write!(f, "改不了：{m}"),
            Self::StateNotCleared { id, reason } => write!(
                f,
                "**配置已经删了**，但开关记录没清掉：{reason}\n\n\
                 ⚠️ `mcp-state.json` 里还留着 {id} 的记录 —— 下次装一个**同名**的，\
                 它会一装上就是**关着的**，而界面上不会解释为什么。\n\
                 手动删掉那个文件里对应的那一行就行。"
            ),
        }
    }
}

impl std::error::Error for InstallError {}

/// ⭐⭐ **短名 + 归属 → 完整 id，唯一一处拼前缀的地方。**
///
/// ```text
/// qualify("gitea", None)          → "gitea"
/// qualify("gitea", Some("t1"))    → "t1.gitea"
/// ```
///
/// ⚠️ 它必须和 [`crate::mcp::loader::config_path`] **互逆** ——
/// 后者从 `owner` + `id` 反推路径时会剥掉 `<owner>.` 前缀。
/// 不互逆的症状：写进去的文件名和注册名对不上，重启后「它自己消失了」。
/// （`qualify_和_config_path_互逆` 那条测试锁的就是这个。）
pub fn qualify(short: &str, owner: Option<&str>) -> String {
    match owner {
        Some(a) => format!("{a}.{short}"),
        None => short.to_string(),
    }
}

/// 校验短名。
///
/// ⚠️ **拦 `.` 是这个函数的重点。**
///
/// 短名里带点（`t1.gitea` 当短名传进来）会造出一个 `t1.t1.gitea`，
/// 然后：
/// - `config_path` 剥前缀得 `t1.gitea`，文件名变成 `t1.gitea.toml`；
/// - `not_found` 报错时用 `rsplit_once('.')` 算短名，得到 `gitea`；
/// - 三处对同一个 id 得出三种理解 —— 这就是「同一个字符串两个答案」。
///
/// 拦在入口，这一整类错就不存在。
pub fn validate_short(short: &str) -> Result<(), InstallError> {
    let s = short.trim();
    if s.is_empty() {
        return Err(InstallError::BadRequest("短名不能为空".into()));
    }
    if s != short {
        return Err(InstallError::BadRequest(format!(
            "短名首尾不能有空白：{short:?}"
        )));
    }
    // ⚠️ `.` 是归属分隔符，`/` `\` 是路径分隔符 —— 三个都能把「名字」变成「路径/归属」
    if let Some(c) = short.chars().find(|c| matches!(c, '.' | '/' | '\\')) {
        let hint = if c == '.' {
            "\n\n⚠️ `.` 是「归属」分隔符 —— **不用写 `t1.` 前缀**，装给谁由 `owner` 决定。"
        } else {
            ""
        };
        return Err(InstallError::BadRequest(format!(
            "短名里不能有 {c:?}：{short:?}{hint}"
        )));
    }
    Ok(())
}

/// 明文密钥检测 —— **只警告不拦**。
///
/// 为什么只警告：临时调试时把 token 直接填进去有正当用法，
/// 一刀切拦住会让人去改代码绕。
///
/// `${{VAR}}` / `${{secret:name}}` 这种引用**不算**明文。
pub fn plaintext_secret_warnings(config: &McpServerConfig) -> Vec<String> {
    let mut out = Vec::new();
    let looks_secret = |k: &str, v: &str| -> bool {
        let ku = k.to_uppercase();
        let key_is_secret = ku.contains("TOKEN")
            || ku.contains("KEY")
            || ku.contains("SECRET")
            || ku.contains("PASSWORD");
        key_is_secret && !v.contains("${") && !v.is_empty()
    };

    match &config.transport {
        McpTransport::Stdio { env, .. } => {
            for (k, v) in env {
                if looks_secret(k, v) {
                    out.push(format!(
                        "环境变量 {k} 看起来是明文密钥 —— \
                         改成 \"${{secret:名字}}\" 可以让它只存在一个文件里"
                    ));
                }
            }
        }
        McpTransport::Http { headers, .. } => {
            for (k, v) in headers {
                let vl = v.to_lowercase();
                if looks_secret(k, v) || vl.contains("bearer ") {
                    out.push(format!(
                        "请求头 {k} 看起来是明文密钥 —— \
                         改成 \"${{secret:名字}}\" 可以把它移出配置文件"
                    ));
                }
            }
        }
    }
    out
}

/// ⭐⭐⭐ **装一个 MCP server**：写盘 → 注册 → 握手。
///
/// 返回 `Err` 时**磁盘/注册表可能已经变了** —— 看 [`InstallError`] 每个变体的说明。
pub fn install(
    manager: &Arc<Mutex<McpManager>>,
    roots: &Roots,
    req: InstallRequest,
) -> Result<Installed, InstallError> {
    validate_short(&req.short)?;

    let full_id = qualify(&req.short, req.owner.as_deref());

    // ⭐ 图标过安全闸：坏值只丢图标 + warning，不拦安装（一个坏图标不该让 server 装不上）。
    let (icon, icon_warning) = match req.icon.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(src) => match Icon::parse_src(src) {
            Some(icon) => (Some(icon), None),
            None => (
                None,
                Some(
                    "图标地址不安全（只接受 https: / data:image/，且不能带凭证）—— 已忽略"
                        .to_string(),
                ),
            ),
        },
        None => (None, None),
    };

    // ── ① 内存里先成形，别急着落盘 ──
    let config = McpServerConfig {
        enabled: true,
        id: full_id.clone(),
        name: req.name.unwrap_or_else(|| req.short.clone()),
        // ⚠️ 平台域过滤只有人能定 —— agent 能给自己设就等于没有边界。
        //    以后要支持「人装的时候顺手划掉几个工具」，在这里加一个字段即可。
        tools_filter: Default::default(),
        owner: req.owner.clone(),
        // ⭐ dgc 标记跟着安装请求走（registry 带标记的条目带 true）
        dgc_credential: req.dgc_credential,
        icon,
        transport: req.transport,
    };

    let mut out = commit(manager, roots, config)?;
    if let Some(w) = icon_warning {
        out.warnings.push(w);
    }
    Ok(out)
}

/// ⭐⭐⭐ **写盘 → 注册 → 握手** —— 装和改**共用这一份**（2026-11-21 从 `install` 里抽的）。
///
/// # 传进来的 `config` 必须是**引用形式**（`${secret:x}` 没展开）
///
/// 因为里面有两份配置在跑（见模块头那张表）：
///
/// | 位置 | 用哪份 |
/// |---|---|
/// | `write_config_atomic`（盘） | **传进来的这份**（引用）|
/// | `mgr.register`（内存） | `expand_secrets_scoped` 之后那份（真值）|
///
/// # 为何要抽出来
///
/// 「设置」编辑一份已有配置，和装一份新的，**后半段一模一样**
/// （覆盖语义、短锁握手、收编），只有「config 从哪来」不同。
/// 抄一份的话两边迟早分叉，而分叉的症状是「装的对、改的不对」——
/// 比如编辑顺手把 `enabled` 重置成 true、把 `tools_filter` 抹掉。
fn commit(
    manager: &Arc<Mutex<McpManager>>,
    roots: &Roots,
    config: McpServerConfig,
) -> Result<Installed, InstallError> {
    let full_id = config.id.clone();
    let warnings = plaintext_secret_warnings(&config);

    // ── ② 展开 secret（**失败 ⇒ 一个字节都不写盘**）──
    //
    // ⭐ 按**这份配置自己的归属**解析：`${secret:gitea}` 装给 t1 就读
    // `profiles/t1/secrets/gitea`，装到公共就读 `<数据根>/secrets/gitea`。
    // 这是「每个 agent 能用自己的凭据」的最后一块。
    //
    // ⚠️ 没有 owner（人 / 测试 / 探针）⇒ 根域。
    // ⚠️ 取 `config.owner` 而不是调用方另传：归属是**配置自己的属性**，
    //    两个调用方各传一份就多了一个能对不上的地方。
    let scope = Scope::from_agent(config.owner.clone());
    let runtime_config =
        expand_secrets_scoped(&config, roots, &scope).map_err(InstallError::Expand)?;

    // ── ③ 落盘：**用未展开的 `config`（引用形式）** ──
    //
    // ⚠️ 路径从 `config_path` 算（`owner` 决定），不从参数传 ——
    // 「这份配置住哪」只有一条规则，让调用方自己算就等于允许它算错。
    let path = write_config_atomic(&config, roots).map_err(|reason| InstallError::Write {
        // ⚠️ 写失败时 `config_path` 还没算过 —— 重算一次只为报错里能指路。
        //    它是纯函数，重算没有副作用。
        path: super::loader::config_path(&config, roots),
        reason,
    })?;

    // ⚠️ **关着的 server 不握手**（2026-11-21，编入编辑态时补的）。
    //
    // 编辑一个已经被关掉的配置，不该把它拉起来 —— 那破坏的是
    // 「`enabled` 是人的否决权」这条边界。写盘、注册照做（配置真的变了），
    // 但不 spawn、不连，状态停在 `Stopped`。
    let should_connect = runtime_config.enabled;

    // ── ④ 短锁：替换 + 注册 + 取一份配置 ──
    let (replaced, connect_config) = {
        let mut mgr = manager.lock().map_err(|_| InstallError::Poisoned)?;

        // ⚠️ 判据是**注册表里有没有**，不是 `path.exists()` ——
        //    覆盖安装时文件本来就在（马上就重写），后者恒为 true。
        let replaced = mgr.list().iter().any(|(id, _, _)| *id == full_id);

        // ⚠️⚠️ 覆盖语义：这里的意思是「这份配置长成这个样子」。
        //    `shutdown`（停进程）+ `unregister`（忘掉）**两件都要做** ——
        //    只做前者 Entry 还在，下一行 register 仍然撞「id 重了」，**永远装不回去**。
        if replaced {
            mgr.shutdown(&full_id).ok();
            mgr.unregister(&full_id);
        }

        let cfg = runtime_config.clone();
        mgr.register(runtime_config)
            .map_err(|e| InstallError::Register {
                id: full_id.clone(),
                path: path.clone(),
                reason: e.to_string(),
            })?;
        (replaced, cfg)
    }; // ← ⭐ 锁在这里放掉。下面握手最长 30 秒，全平台不再被它堵住。

    if !should_connect {
        return Ok(Installed {
            id: full_id,
            toml: path,
            replaced,
            // ⚠️ 没连就是「不知道它有几个工具」，不能填 0 冒充（同 `cost: None` 的理由）
            tool_count: 0,
            tools: Vec::new(),
            // ⚠️ `None` = **没尝试连**（`enabled = false`），不是「取到了 0 个」
            capability: None,
            warnings,
        });
    }

    // ── ⑤ 锁外：握手（慢的那一步，也是可能卡的那一步）──
    //
    // ⚠️ 这里**绝不能**出现 `.lock()` —— 这就是「不持锁」那条纪律的判据。
    let connected = connect_one(&connect_config);

    // ── ⑥ 短锁：收编 ──
    let mut mgr = manager.lock().map_err(|_| InstallError::Poisoned)?;
    match mgr.adopt(&full_id, connected) {
        Ok(()) => {
            let cap = mgr.capability(&full_id);
            Ok(Installed {
                id: full_id,
                toml: path,
                replaced,
                tool_count: cap.map(|c| c.tools.len()).unwrap_or(0),
                tools: cap
                    .map(|c| c.tools.iter().map(|t| t.name.clone()).collect())
                    .unwrap_or_default(),
                // ⭐ 这就是「装好并握手成功（0 个工具）」那句话的替代品：
                //    取不到工具面时它说得出「为什么」，而且「要登录」是个**类型**。
                capability: cap.map(CapabilityOutcome::from_cap),
                warnings,
            })
        }
        Err(e) => Err(InstallError::Handshake {
            id: full_id,
            path,
            reason: e.to_string(),
            // ⚠️ 先抽再 move（`to_string()` 借它）—— 与 `adopt` 里同一个顺序
            auth: crate::domain::mcp::AuthChallenge::from_error(&e),
        }),
    }
}

/// 改一份**已有**配置要什么。
///
/// ## 为什么是**完整 id**，而不是 `short` + `owner`
///
/// 装的时候 id 由前端给不了（得 Rust 拼前缀，见 [`InstallRequest`]）；
/// 而改的时候 id **已经存在**了 —— 让前端把 `t1.gitea` 拆成 `gitea` + `t1`
/// 再拼回来，就又多了一条能对不上的路。
///
/// ⇒ 给完整 id，归属从 **文件所在目录** 求出来（`find_config` 那一路）。
#[derive(Debug, Clone, serde::Deserialize)]
pub struct UpdateRequest {
    /// 完整 id（`t1.gitea` / `magpie`）
    pub id: String,
    /// 显示名。`None` ⇒ 用短名（跟装的时候同一套规则）
    pub name: Option<String>,
    pub transport: McpTransport,
}

/// ⭐⭐⭐ **改一份已有配置** —— 「设置」按钮的整条后端链路。
///
/// # 它跟 `install` 的唯一区别是「config 从哪来」
///
/// ```text
/// install:  空 → 按参数造一份（owner 由你自己声明）
/// update:  读盘上那份原样 → 只换 name / transport → commit
/// ```
///
/// # ⚠️⚠️ 必须读**不展开**的那份
///
/// `scan_all` 拿到的是展开后的配置（`load_one_in` 干的）。拿它去 `commit`
/// = 把真 token 整份写回盘。⇒ 这里用 [`super::loader::read_raw`]。
///
/// # 为什么不让你改归属 / id
///
/// 改归属不是「编辑」，是「装到别处」（新文件、旧文件还在）—— 那是 install。
/// 混在一起的话，界面上的「保存」会在背后多出一个文件，而人以为只是改了一行字。
pub fn update(
    manager: &Arc<Mutex<McpManager>>,
    roots: &Roots,
    req: UpdateRequest,
) -> Result<Installed, InstallError> {
    // ── ① 盘上那份在哪（扫，不拼路径）──
    let (path, owner) = super::loader::find_config(roots, &req.id).ok_or_else(|| {
        InstallError::NotEditable(format!("找不到 {} 的配置文件 —— 没有磁盘文件可改", req.id))
    })?;

    // ── ② 读原样（引用形式，**没展开**）──
    let (mut config, warnings) =
        super::loader::read_raw(&path, owner.as_deref()).map_err(InstallError::NotEditable)?;

    // ⚠️ 读回来的 id 应该跟 req.id 一致。不一致就是「同一个字符串两个答案」——
    //    find_config 按文件名推，parse_raw 也按文件名推，两边不一致只可能是
    //    文件系统里有同名项冲突（不可能）。真到了这里，**别静默改错东西**。
    if config.id != req.id {
        return Err(InstallError::NotEditable(format!(
            "内部不一致：按 id 找到的文件 {} 解析出来是 {}",
            path.display(),
            config.id
        )));
    }

    // ── ③ 只换该换的；其余（owner / id / tools_filter）原样 ──
    config.name = req.name.unwrap_or_else(|| {
        // ⚠️ 跟 install 同一套规则：省略 ⇒ 短名。
        //    这里用 **id** 而不是文件名 —— 保持一致，别造第四种理解。
        req.id.clone()
    });
    config.transport = req.transport;

    // ── ④ `enabled` 从状态文件取，不信任 toml（toml 里那个已废弃）──
    //
    // ⚠️ 不取的话：读回来是 `enabled: true`（`parse_raw` 写死的），
    // 于是「编辑一个已停用的 server」会把它拉起来 —— 静默改变一个别人的决定。
    let state = super::state::McpState::load(&roots.mcp_state()).unwrap_or_default();
    config.enabled = state.is_enabled(&req.id);

    // ── ⑤ 剩下的跟装一模一样 ──
    let mut out = commit(manager, roots, config)?;
    // 文件里那些「已知但不生效」的字段（`enabled` / `guidance`）也要说一声
    out.warnings.extend(warnings);
    Ok(out)
}

/// 删掉一份配置 —— **放回收站，不是 `rm`**。
///
/// ## ⭐ 为什么进回收站
///
/// 那份 toml 里有**用户自己写的东西**（注释、`exclude`、他盘算过的参数、
/// 可能全宇宙只剩这一处的 `${secret:x}` 引用）。删错一次就没了。
///
/// legion 里已有先例：删 profile 是移到 `<数据根>/trash/profiles/`（`fs_profile_store`）。
/// 这里照同一套形态：
///
/// ```text
/// ~/.legion/mcp/gitea.toml  →  ~/.legion/trash/mcp/gitea-1795300800123.toml
/// ```
///
/// ⚠️ 回收站放在 `mcp/` **外面**：`scan_all` 只扫 `mcp/` 和 `profiles/*/mcp/`，
/// 放外面**结构上就扫不到**。靠「记得过滤」不可靠（跟 profiles 那条同一个理由）。
///
/// ## ⚠️⚠️ 四步的顺序不能乱
///
/// ```text
/// ① 收进程      —— 别在它还在跑的时候把文件搬走
/// ② 移文件      —— **不可逆的那步先做**：失败就整体放弃，什么都没变
/// ③ 摘注册      —— 内存里那条也去掉
/// ④ 清开关记录  —— 不清的话，重装同名会「一装上就是关着的」
/// ```
///
/// **② 必须在 ③ 之前**，因为 `sync_from_disk` 对「内存有、盘没有」的
/// **只报告不摘**（`loader.rs` 那段 `out.removed.push`）。反过来的话：
/// 内存摘了、文件还在 ⇒ 下次 `list` 又把它 added 回来 ——
/// 用户点完删除，刷新一下它又回来了。
///
/// ## 每一步失败留下什么
///
/// | 停在 | 磁盘 | 内存 | 用户看到 |
/// |---|---|---|---|
/// | ① | 没动 | 没动 | 报错，什么都没变 |
/// | ② | **已移走** | **还在** | 报错说清「本次运行里还在，重启后消失」|
/// | ③ | 已移走 | 已摘 | 报错说清「开关记录没清掉，重装同名会继承关着」|
pub fn remove(
    manager: &Arc<Mutex<McpManager>>,
    roots: &Roots,
    id: &str,
) -> Result<Removed, InstallError> {
    let found = super::loader::find_config(roots, id);

    // ① 收进程。
    //
    // ⚠️ 「本来就不在注册表里」不算错：可能是一个刚被 sync 摘掉的 /
    //    从没被加载过的文件。删文件这件事本身对它仍然有意义。
    {
        let mut mgr = manager.lock().map_err(|_| InstallError::Poisoned)?;
        mgr.shutdown(id).ok(); // 没起来过 / 不存在 —— 都不是错
    }

    // ② 移文件（不可逆的那步先做）。
    let trash = match found {
        Some((path, _owner)) => Some(move_to_trash(roots, &path)?),
        None => None,
    };

    // ③ 摘注册。
    let was_registered = {
        let mut mgr = manager.lock().map_err(|_| InstallError::Poisoned)?;
        mgr.unregister(id).is_some()
    };

    // ④ 清开关记录 —— 失败的**后果**跟别的不一样，所以单独报。
    let state_path = roots.mcp_state();
    let cleared_state = if state_path.exists() {
        match super::state::McpState::load(&state_path) {
            Ok(mut st) => {
                if st.forget(id) {
                    st.save(&state_path)
                        .map_err(|e| InstallError::StateNotCleared {
                            id: id.to_string(),
                            reason: e.to_string(),
                        })?;
                    true
                } else {
                    false
                }
            }
            // ⚠️ 状态文件坏了不拦着删配置（删是用户明确要求的），但要说清。
            Err(e) => {
                return Err(InstallError::StateNotCleared {
                    id: id.to_string(),
                    reason: format!("状态文件读不了：{e}"),
                })
            }
        }
    } else {
        false
    };

    Ok(Removed {
        id: id.to_string(),
        trash,
        was_registered,
        cleared_state,
    })
}

/// 把一份配置移进回收站（`<数据根>/trash/mcp/`）。返回它去了哪。
///
/// ## ⚠️ 时间戳用**毫秒**，撞了就加序号
///
/// 秒级不够（同一条在同一秒内删两次会撞），而 rename 撞路径会把前一份
/// **挤出回收站**或直接失败。时间源精度不保证 ⇒ 不能赌，撞了就加 `-1`。
/// 这条规则跟 `fs_profile_store::delete` 一字不差，别各写一套。
fn move_to_trash(roots: &Roots, path: &Path) -> Result<PathBuf, InstallError> {
    let trash_dir = roots.trash().join("mcp");
    std::fs::create_dir_all(&trash_dir).map_err(|e| InstallError::Write {
        path: trash_dir.clone(),
        reason: format!("建不了回收站目录：{e}"),
    })?;

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("unnamed");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let mut dest = trash_dir.join(format!("{stem}-{stamp}.toml"));
    let mut seq = 1;
    while dest.exists() {
        dest = trash_dir.join(format!("{stem}-{stamp}-{seq}.toml"));
        seq += 1;
        if seq > 1000 {
            return Err(InstallError::Write {
                path: dest,
                reason: "回收站里同名落点太多，放弃".into(),
            });
        }
    }

    // ⚠️ `rename` 在同一文件系统内是原子的。跨设备会失败（EXDEV），
    //    那时**不自动退化成「拷贝 + 删」**：拷贝成功后删失败会留下两份，
    //    而人以为删掉了一份。让它报错，比默默做一半强。
    std::fs::rename(path, &dest).map_err(|e| InstallError::Write {
        // ⚠️ 报「原文件」而不是 dest：用户要知道**哪份没动**
        path: path.to_path_buf(),
        reason: format!("移不到回收站（{}）：{e}", dest.display()),
    })?;
    Ok(dest)
}

/// 删成了。
#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Removed {
    pub id: String,
    /// 移到哪去了（`None` = 它本来就没有配置文件 —— 运行时注册的那种）
    pub trash: Option<PathBuf>,
    /// 它原来在注册表里吗
    pub was_registered: bool,
    /// 开关记录也清掉了（不清的话重装同名会继承「关着」）
    pub cleared_state: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐⭐ **`install` 遇到「要登录」时，不许把它解释成「握手失败 + 查 PATH」**
    ///
    /// # 这条守的是第四个出口
    ///
    /// 「要登录」这个事实有四个出口，2026-11-29 之前四个全丢：
    ///
    /// | # | 出口 | 丢了之后 |
    /// |---|---|---|
    /// | 1 | `McpError::NeedsAuth` | ——（源头，本来就是类型）|
    /// | 2 | 注册表 `McpServerStatus` | 界面无「连接」按钮 |
    /// | 3 | `legion-mcp list` 的 JSON | agent 以为「0 个工具」 |
    /// | 4 | **`InstallError::Handshake`** | **叫 agent 去查 PATH / token / 网络** |
    ///
    /// 第 4 个最贵：它不只漏报，还**主动指三个错方向**。而真机上
    /// install 是第一步 —— agent 看到的就是这三句。
    ///
    /// ⇒ 判据分两半：该说的要说（要登录 + 入口 + 动作），
    ///    不该说的**一条都不许出现**（负控）。
    #[test]
    fn install_遇到要登录_不许叫人去查_path() {
        let (roots, home) = tmp_roots("needs-auth-msg");

        // 一个只回 401 + 挑战头的假 MCP server
        // ⚠️ 别改回「read 一次」（#1242）：夹具现在读满请求再回。
        //    这两条测试自身没字节判据（请求 ~100 B，一个 TCP 段就装完）——
        //    修真的好坏的判据在 `test_support.rs` 的 `分段请求_旧实现必红`。
        let prm = "http://127.0.0.1:9/.well-known/oauth-protected-resource/mcp";
        let challenge = format!("Bearer resource_metadata=\"{prm}\"");
        let addr = crate::test_support::spawn_http(
            "401 Unauthorized",
            &[
                ("Content-Type", "application/json"),
                ("WWW-Authenticate", challenge.as_str()),
            ],
            r#"{"error":"unauthorized"}"#,
        )
        .base;

        let mut req = stdio_req("sentryish", None);
        req.transport = McpTransport::Http {
            url: format!("{addr}/mcp"),
            headers: vec![],
        };
        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let msg = match install(&mgr, &roots, req) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("401 不该算装成功"),
        };

        // ── 该说的 ──
        assert!(msg.contains("要你先登录"), "得说是登录问题：{msg}");
        assert!(
            msg.contains("well-known/oauth-protected-resource"),
            "得带出登录入口：{msg}"
        );
        assert!(msg.contains("点「连接」"), "得给出该做的动作：{msg}");

        // ── 不该说的（负控）──
        // 这三条对「要登录」全是错的：命令在、我们不拼 token、网络好好的。
        assert!(
            !msg.contains("命令不在 PATH"),
            "不许叫 agent 去查 PATH —— 它会把一个 401 当成环境问题：{msg}"
        );
        assert!(
            !msg.contains("token 没设"),
            "不许叫 agent 去查环境变量 —— 我们走的是 OAuth：{msg}"
        );
        assert!(!msg.contains("网络不通"), "不许说是网络问题：{msg}");

        let _ = std::fs::remove_dir_all(&home);
    }

    fn tmp_roots(tag: &str) -> (Roots, PathBuf) {
        let home = std::env::temp_dir().join(format!(
            "legion-install-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        (Roots::from_home(&home), home)
    }

    fn stdio_req(short: &str, owner: Option<&str>) -> InstallRequest {
        InstallRequest {
            icon: None,
            dgc_credential: false,

            short: short.into(),
            name: None,
            owner: owner.map(String::from),
            // `/bin/true` 不会说 MCP 协议 ⇒ 握手必失败。
            // 但**配置已经写盘、已经注册** —— 那时正是要看的东西。
            transport: McpTransport::Stdio {
                command: "/bin/true".into(),
                args: vec![],
                env: vec![],
            },
        }
    }

    /// ⭐⭐ IPC（`install_mcp_server`）把前端 JS 对象直接反序列化成 `InstallRequest`（#1657）。
    /// 键是 **camelCase 的 `dgcCredential`**：此前结构没 `rename_all`，serde 静默忽略它
    /// → `default` → false → 装了也不注 `X-DGC-Credential`（ten 审出的断链）。
    #[test]
    fn install_request_反序列化认_dgc_credential_并兼容_snake() {
        let transport =
            serde_json::json!({"kind": "stdio", "command": "npx", "args": [], "env": []});

        let camel = serde_json::json!({
            "short": "sentry", "name": null, "owner": null,
            "transport": transport, "dgcCredential": true,
        });
        let r: InstallRequest = serde_json::from_value(camel).unwrap();
        assert!(
            r.dgc_credential,
            "camelCase 的 dgcCredential 没被认 → 会静默落回 false"
        );

        let snake = serde_json::json!({
            "short": "sentry", "name": null, "owner": null,
            "transport": transport, "dgc_credential": true,
        });
        let r: InstallRequest = serde_json::from_value(snake).unwrap();
        assert!(r.dgc_credential, "旧 snake 写法要能读（alias）");

        let missing = serde_json::json!({
            "short": "sentry", "name": null, "owner": null,
            "transport": transport,
        });
        let r: InstallRequest = serde_json::from_value(missing).unwrap();
        assert!(!r.dgc_credential, "没传 ⇒ false");
    }

    /// ⭐⭐ `qualify` 和 `config_path` **必须互逆** ——
    /// 不互逆的症状：写进去的文件名和注册名对不上，重启后「它自己消失了」。
    #[test]
    fn qualify_和_config_path_互逆() {
        let (roots, home) = tmp_roots("inverse");
        for (short, owner) in [("gitea", Some("t1")), ("gitea", None)] {
            // ⚠️ **直接断言 `qualify` 的输出**，不只靠下面的反推。
            //    变异验证时拓过：只测 `config_path` 的话，把 `qualify` 改成
            //    「不拼前缀」这条测试**照样绿**（因为它根本不看 `qualify`）。
            let expect_id = match owner {
                Some("t1") => "t1.gitea",
                _ => "gitea",
            };
            assert_eq!(qualify(short, owner), expect_id);

            let id = qualify(short, owner);
            let cfg = McpServerConfig {
                icon: None,
                dgc_credential: false,

                enabled: true,
                id: id.clone(),
                name: short.into(),
                tools_filter: Default::default(),
                owner: owner.map(String::from),
                transport: McpTransport::Stdio {
                    command: "x".into(),
                    args: vec![],
                    env: vec![],
                },
            };
            let path = crate::mcp::loader::config_path(&cfg, &roots);
            let file_stem = path.file_stem().unwrap().to_str().unwrap();
            assert_eq!(
                file_stem,
                short,
                "id={id:?} 该落在 {short}.toml，实际 {}",
                path.display()
            );
            if let Some(a) = owner {
                assert_eq!(path.parent().unwrap(), roots.profile_mcp(a));
            } else {
                assert_eq!(path.parent().unwrap(), roots.mcp());
            }
        }
        let _ = std::fs::remove_dir_all(&home);
    }

    /// 短名里带 `.` **必须被拦** —— 否则 `t1.t1.gitea` 这一整类错就有了入口。
    #[test]
    fn 短名带点被拦下() {
        let err = validate_short("t1.gitea").unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("不能有 '.'") || msg.contains("不能有"),
            "{msg}"
        );
        assert!(validate_short("").is_err());
        assert!(validate_short(" gitea").is_err(), "首尾空白该被拦");
        assert!(validate_short("a/b").is_err());
        assert!(validate_short("gitea").is_ok());
        assert!(validate_short("my-mcp_2").is_ok());
    }

    /// ⭐ 私有装：注册名带前缀、文件落在 `profiles/<agent>/mcp/`、owner 写进 toml。
    #[test]
    fn 私有装的注册名和路径都带归属() {
        let (roots, home) = tmp_roots("private");
        let mgr = Arc::new(Mutex::new(McpManager::new()));

        let out = install(&mgr, &roots, stdio_req("probe-owner", Some("t1")));
        // `/bin/true` 握手必失败 —— 但那时配置已经写盘、已经注册。
        assert!(
            matches!(out, Err(InstallError::Handshake { .. })),
            "该是握手失败"
        );

        let ids: Vec<String> = mgr
            .lock()
            .unwrap()
            .list()
            .iter()
            .map(|(i, _, _)| i.to_string())
            .collect();
        assert!(
            ids.contains(&"t1.probe-owner".to_string()),
            "注册名必须带前缀，实际：{ids:?}"
        );
        assert!(
            !ids.contains(&"probe-owner".to_string()),
            "不能注册成无前缀的短名，否则会和别人的撞车：{ids:?}"
        );

        let private = roots.profile_mcp("t1").join("probe-owner.toml");
        let written = std::fs::read_to_string(&private).unwrap_or_else(|e| {
            panic!(
                "私有配置该落在 {}，实际读不到：{e}\n公共目录里有没有？{}",
                private.display(),
                roots.mcp().join("probe-owner.toml").exists()
            )
        });
        assert!(
            written.contains("owner = \"t1\""),
            "owner 该写进 toml：{written}"
        );
        assert!(
            !roots.mcp().join("probe-owner.toml").exists(),
            "不能同时落一份到公共目录"
        );

        let _ = std::fs::remove_dir_all(&home);
    }

    /// 公共装：没有 owner 字段、文件在公共目录、注册名不带前缀。
    #[test]
    fn 公共装不带归属() {
        let (roots, home) = tmp_roots("public");
        let mgr = Arc::new(Mutex::new(McpManager::new()));

        let _ = install(&mgr, &roots, stdio_req("probe-public", None));

        let written = std::fs::read_to_string(roots.mcp().join("probe-public.toml"))
            .expect("配置应该已经写盘");
        assert!(
            !written.contains("owner"),
            "没 owner 就不该有归属字段（省略=公共）：{written}"
        );
        let ids: Vec<String> = mgr
            .lock()
            .unwrap()
            .list()
            .iter()
            .map(|(i, _, _)| i.to_string())
            .collect();
        assert!(ids.contains(&"probe-public".to_string()), "{ids:?}");

        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⭐ **展开失败 ⇒ 一个字节都不写盘**（2026-11-13 真事故的失败侧）。
    ///
    /// 失败时如果已经写下去，盘上就留一份**永远起不来的配置**，
    /// 而调用方只看到「注册失败」，不知道该去修哪里 —— 下次启动还会再加载它。
    #[test]
    fn 展开失败时一个字节都不写盘() {
        let (roots, home) = tmp_roots("no-write");
        let mgr = Arc::new(Mutex::new(McpManager::new()));

        let req = InstallRequest {
            icon: None,
            dgc_credential: false,

            short: "probe-nosecret".into(),
            name: None,
            owner: None,
            transport: McpTransport::Stdio {
                command: "/bin/true".into(),
                args: vec![],
                // 这个名字的 secret 文件不存在 ⇒ 展开必失败
                env: vec![("TOKEN".into(), "${secret:definitely-not-there}".into())],
            },
        };
        let err = install(&mgr, &roots, req).unwrap_err();
        assert!(
            matches!(err, InstallError::Expand(_)),
            "该是展开失败：{err}"
        );

        let path = roots.mcp().join("probe-nosecret.toml");
        assert!(
            !path.exists(),
            "展开失败连空文件都不该留：{}",
            path.display()
        );
        assert!(
            mgr.lock().unwrap().list().is_empty(),
            "也不该往注册表里塞东西"
        );

        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⭐ **落盘是引用形式、注册是展开后的** —— 两份不能是同一份。
    ///
    /// 2026-11-13 混用过一次：磁盘对、内存错，进程 env 里是字面量，
    /// 报 `invalid token`，**必须重启才好**。
    #[test]
    fn 落盘留引用注册用真值() {
        let (roots, home) = tmp_roots("expand");
        let mgr = Arc::new(Mutex::new(McpManager::new()));

        // 造一个真的 secret 文件（`${secret:名字}` 读 `<root>/secrets/名字`）
        let secrets = roots.secrets();
        std::fs::create_dir_all(&secrets).unwrap();
        std::fs::write(secrets.join("probe-token"), "REAL-VALUE-123").unwrap();

        let req = InstallRequest {
            icon: None,
            dgc_credential: false,

            short: "probe-expand".into(),
            name: None,
            owner: None,
            transport: McpTransport::Stdio {
                command: "/bin/true".into(),
                args: vec![],
                env: vec![("API_TOKEN".into(), "${secret:probe-token}".into())],
            },
        };
        let _ = install(&mgr, &roots, req);

        // 磁盘：引用形式
        let written = std::fs::read_to_string(roots.mcp().join("probe-expand.toml")).unwrap();
        assert!(
            written.contains("${secret:probe-token}"),
            "磁盘上必须是引用形式，真值不能落盘：{written}"
        );
        assert!(
            !written.contains("REAL-VALUE-123"),
            "真值绝不能出现在配置文件里：{written}"
        );

        // 内存：展开后的真值（起进程要用它）
        let mgr = mgr.lock().unwrap();
        let cfg = mgr
            .list()
            .iter()
            .find(|(i, _, _)| *i == "probe-expand")
            .map(|(_, c, _)| (*c).clone())
            .expect("该注册了");
        let env = match &cfg.transport {
            McpTransport::Stdio { env, .. } => env.clone(),
            _ => panic!("该是 stdio"),
        };
        assert_eq!(
            env,
            vec![("API_TOKEN".to_string(), "REAL-VALUE-123".to_string())],
            "内存那份必须已展开 —— 否则进程 env 里是字面量（11-13 事故）"
        );

        drop(mgr);
        let _ = std::fs::remove_dir_all(&home);
    }

    /// 同名重装：`replaced = true`，而且**真的能覆盖**（shutdown + unregister 两件都做）。
    ///
    /// 🐛 只做 `shutdown` 时 Entry 还在，下一行 register 仍然撞「id 重了」，
    /// **永远装不回去**。
    #[test]
    fn 同名重装能覆盖() {
        let (roots, home) = tmp_roots("replace");
        let mgr = Arc::new(Mutex::new(McpManager::new()));

        let _ = install(&mgr, &roots, stdio_req("probe-again", None));
        let second = install(&mgr, &roots, stdio_req("probe-again", None));

        // 第二次仍是握手失败（/bin/true 不会说协议），但**不能是 Register 失败**
        match second {
            Err(InstallError::Register { reason, .. }) => {
                panic!("重装不该撞「id 重了」—— shutdown + unregister 两件都要做：{reason}")
            }
            Err(InstallError::Handshake { .. }) => {}
            other => panic!("该是握手失败，实际：{other:?}"),
        }

        let _ = std::fs::remove_dir_all(&home);
    }

    /// 短名不合法时**连目录都不建**。
    #[test]
    fn 坏短名不产生任何副作用() {
        let (roots, home) = tmp_roots("badshort");
        let mgr = Arc::new(Mutex::new(McpManager::new()));

        let err = install(&mgr, &roots, stdio_req("t1.gitea", Some("t1"))).unwrap_err();
        assert!(matches!(err, InstallError::BadRequest(_)), "{err}");
        assert!(!roots.mcp().join("t1.gitea.toml").exists());
        assert!(mgr.lock().unwrap().list().is_empty());

        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⭐ 安装请求里的 `icon`（JSON camelCase，跟字段同名）要能读到 —— 读不到就静默丢图标。
    #[test]
    fn install_request_反序列化认_icon() {
        let transport =
            serde_json::json!({"kind": "stdio", "command": "npx", "args": [], "env": []});
        let with = serde_json::json!({
            "short": "x", "name": null, "owner": null,
            "transport": transport, "icon": "https://example.test/icon.png",
        });
        let r: InstallRequest = serde_json::from_value(with).unwrap();
        assert_eq!(r.icon.as_deref(), Some("https://example.test/icon.png"));
        let without = serde_json::json!({
            "short": "x", "name": null, "owner": null, "transport": transport,
        });
        let r: InstallRequest = serde_json::from_value(without).unwrap();
        assert!(r.icon.is_none(), "不传 ⇒ None");
    }

    /// ⭐⭐ 安装时把 registry 图标写进 toml `icon`（顶层，带跨版本契约注释），
    /// 并且读回来还是同一个 `Icon`。
    #[test]
    fn install_把图标写进_toml_且能读回() {
        let (roots, home) = tmp_roots("icon-write");
        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let mut req = stdio_req("iconprobe", None);
        req.icon = Some("https://example.test/icon.png".into());
        // /bin/true 不会说 MCP 协议 ⇒ 握手失败，但配置已经写盘（正是这里要验的）
        let _ = install(&mgr, &roots, req);

        let path = roots.mcp().join("iconprobe.toml");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("没写盘：{e}"));
        assert!(
            text.contains("icon = \"https://example.test/icon.png\""),
            "toml 里没写 icon：\n{text}"
        );
        assert!(
            text.find("icon = ").unwrap() < text.find("transport = ").unwrap(),
            "icon 必须在顶层：\n{text}"
        );
        assert!(
            text.contains("# 需要 legion ≥ 1.2.0"),
            "跨版本契约注释丢了：\n{text}"
        );
        let (cfg, _) = crate::mcp::loader::read_raw(&path, None).unwrap();
        assert_eq!(
            cfg.icon.as_ref().map(|i| i.src()),
            Some("https://example.test/icon.png")
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    /// 不安全的 icon 不能落盘（只丢图标，不拦安装）。
    #[test]
    fn install_不安全图标不落盘() {
        let (roots, home) = tmp_roots("icon-bad");
        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let mut req = stdio_req("badicon", None);
        req.icon = Some("javascript:alert(1)".into());
        let _ = install(&mgr, &roots, req);

        let path = roots.mcp().join("badicon.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("javascript:"), "坏图标不能落盘：\n{text}");
        assert!(!text.contains("icon = "), "坏图标不该写 icon 行：\n{text}");
        let (cfg, warnings) = crate::mcp::loader::read_raw(&path, None).unwrap();
        assert!(cfg.icon.is_none());
        assert!(
            warnings.is_empty(),
            "落盘文件里没有坏 icon ⇒ 读回也不该有 warning：{warnings:?}"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⭐ update 读盘原样保留 icon —— 「设置」改个名字不能把安装时的图标抹掉。
    #[test]
    fn update_保留已有图标() {
        let (roots, home) = tmp_roots("icon-update");
        let icon = Icon::parse_src("https://example.test/icon.png").unwrap();
        let cfg = McpServerConfig {
            icon: Some(icon.clone()),
            dgc_credential: false,
            owner: None,
            enabled: true,
            id: "keepicon".into(),
            name: "旧名字".into(),
            tools_filter: Default::default(),
            transport: McpTransport::Stdio {
                command: "/bin/true".into(),
                args: vec![],
                env: vec![],
            },
        };
        super::super::loader::write_config_atomic(&cfg, &roots).unwrap();
        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let req = UpdateRequest {
            id: "keepicon".into(),
            name: Some("新名字".into()),
            transport: cfg.transport.clone(),
        };
        let _ = update(&mgr, &roots, req); // 握手失败无妨，盘上已经写成新名字
        let path = roots.mcp().join("keepicon.toml");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("新名字"), "名字没改到盘上：\n{text}");
        let (back, _) = crate::mcp::loader::read_raw(&path, None).unwrap();
        assert_eq!(back.icon, Some(icon), "update 把 icon 抹掉了：\n{text}");
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// 「设置」编辑态（2026-11-21，#798 剩的最后一件事之一）。
///
/// 这些测试钉的是**「改一份已有的」和「装一份新的」不同的那几处** ——
/// 共同的那半段（写盘/注册/握手）由 `commit` 保证只有一份实现，
/// 这里验的是 `update` 有没有在喂给它之前把东西改坏。
#[cfg(test)]
mod update_tests {
    use super::*;
    use crate::domain::mcp::McpServerStatus;

    fn tmp_roots(tag: &str) -> (Roots, PathBuf) {
        let home = std::env::temp_dir().join(format!(
            "legion-update-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        (Roots::from_home(&home), home)
    }

    /// 手写一份配置到它该在的地方（**模拟人写的 toml**，不是 install 写的）。
    fn write_cfg(roots: &Roots, owner: Option<&str>, short: &str, body: &str) -> PathBuf {
        let dir = match owner {
            Some(a) => roots.profile_mcp(a),
            None => roots.mcp(),
        };
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{short}.toml"));
        std::fs::write(&p, body).unwrap();
        p
    }

    fn update_req(id: &str, name: Option<&str>) -> UpdateRequest {
        UpdateRequest {
            id: id.into(),
            name: name.map(String::from),
            // `/bin/true` 不会说 MCP 协议 ⇒ 握手必失败。但**文件已经写好了**。
            transport: McpTransport::Stdio {
                command: "/bin/true".into(),
                args: vec![],
                env: vec![],
            },
        }
    }

    /// ⭐⭐⭐ **编辑保存不能把 `${secret:}` 换成真 token 写回盘**。
    ///
    /// 这是整个编辑态最危险的一条：`scan_all` 给的配置是**展开后**的，
    /// 顺手拿它重写 = 2026-11-15 那次明文 token 落盘事故重演。
    /// 所以 `update` 走的是 `loader::read_raw`（不展开）。
    ///
    /// 变异验证：把 `read_raw` 换成 `load_one`（展开版），这条会红。
    #[test]
    fn 编辑保存不把secret展开写回盘() {
        let (roots, home) = tmp_roots("nosecret");
        // 真有这个 secret —— 否则“没展开”可能只是「展不开失败」的假象
        std::fs::create_dir_all(roots.secrets()).unwrap();
        std::fs::write(roots.secrets().join("gitea"), "REALTOKENVALUE").unwrap();

        let p = write_cfg(
            &roots,
            Some("t1"),
            "gitea",
            "name = \"旧名\"\nowner = \"t1\"\ntransport = \"stdio\"\ncommand = \"/bin/true\"\n\n[env]\nGITEA_ACCESS_TOKEN = \"${secret:gitea}\"\n",
        );

        // ⭐ 照**界面真实链路**走：读盘原样 → 填进表单 → 原样提交。
        //    （表单拿到的 `env` 就是这里读出来的，所以它手里不能是真 token）
        let (raw, _) = crate::mcp::loader::read_raw(&p, Some("t1")).unwrap();
        match &raw.transport {
            McpTransport::Stdio { env, .. } => assert_eq!(
                env.iter()
                    .find(|(k, _)| k == "GITEA_ACCESS_TOKEN")
                    .map(|(_, v)| v.as_str()),
                Some("${secret:gitea}"),
                "回填给表单的必须是引用，不是真 token"
            ),
            other => panic!("该是 stdio：{other:?}"),
        }

        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let out = update(
            &mgr,
            &roots,
            UpdateRequest {
                id: "t1.gitea".into(),
                name: Some("新名".into()),
                // 表单提交的就是它读到的那份（一个字没改）
                transport: raw.transport,
            },
        );
        assert!(
            matches!(out, Err(InstallError::Handshake { .. })),
            "该是握手失败（/bin/true 不是 MCP）"
        );

        let written = std::fs::read_to_string(&p).unwrap();
        assert!(
            written.contains("${secret:gitea}"),
            "引用必须原样留在盘上：{written}"
        );
        assert!(
            !written.contains("REALTOKENVALUE"),
            "真 token 绝不能落盘（11-15 事故）：{written}"
        );
        assert!(written.contains("新名"), "名字该改了：{written}");
        assert!(written.contains("owner = \"t1\""), "归属不能丢：{written}");
        assert_eq!(
            p,
            roots.profile_mcp("t1").join("gitea.toml"),
            "文件不能跑到别处去"
        );

        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⭐ **`tools_filter`（`exclude`）不能在编辑时被抹掉**。
    ///
    /// 这条钉两件事，缺一不可：
    /// - `parse_raw` 要把它读进来（否则 update 拿到的是空过滤器）
    /// - `to_toml` 要把它写出去（**以前不写** —— 整份重写就等于删掉用户的配置）
    #[test]
    fn 编辑保留工具过滤器且能写回() {
        let (roots, home) = tmp_roots("filter");
        let p = write_cfg(
            &roots,
            None,
            "gh",
            "name = \"gh\"\ntransport = \"stdio\"\ncommand = \"/bin/true\"\nexclude = [\"*_delete\", \"merge_*\"]\n",
        );

        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let _ = update(&mgr, &roots, update_req("gh", None));

        let written = std::fs::read_to_string(&p).unwrap();
        assert!(
            written.contains("exclude = [\"*_delete\", \"merge_*\"]"),
            "过滤器该原样写回：{written}"
        );

        // 而且**读得回来** —— 写一个读不回来的字段等于制造「文件里有、内存里没有」
        let (cfg, _) = crate::mcp::loader::read_raw(&p, None).unwrap();
        assert_eq!(cfg.tools_filter.exclude, vec!["*_delete", "merge_*"]);
        assert!(!cfg.tools_filter.allows("repo_delete"), "读回来要真的生效");
        assert!(cfg.tools_filter.allows("list_issues"));

        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⭐ **编辑一个已停用的 server，不能把它拉起来**。
    ///
    /// `parse_raw` 把 `enabled` 写死成 `true`（toml 里那个字段已废弃），
    /// 所以 update 必须**自己**从 `mcp-state.json` 取 —— 否则「我关掉的
    /// 东西，改个名字它自己活了」，而界面上什么提示都没有。
    #[test]
    fn 编辑停用的server不会被拉起来() {
        let (roots, home) = tmp_roots("disabled");
        let p = write_cfg(
            &roots,
            Some("t1"),
            "gitea",
            "name = \"g\"\nowner = \"t1\"\ntransport = \"stdio\"\ncommand = \"/bin/true\"\n",
        );

        // 人点过「关掉」
        let mut st = crate::mcp::state::McpState::default();
        st.set_enabled("t1.gitea", false);
        st.save(&roots.mcp_state()).unwrap();

        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let out = update(&mgr, &roots, update_req("t1.gitea", Some("g2")));
        let out = out.expect("停用的 server 编辑该成功（不握手就不会失败）");
        assert_eq!(out.tool_count, 0, "没连就是不知道工具数，不能填 0 冒充");

        let g = mgr.lock().unwrap();
        assert_eq!(g.is_enabled("t1.gitea"), Some(false), "还是关着的");
        assert!(
            matches!(g.status("t1.gitea"), Some(McpServerStatus::Stopped)),
            "状态该是 Stopped，实际 {:?}",
            g.status("t1.gitea")
        );
        drop(g);

        // 文件确实改了（写盘/注册照做，只是不 spawn）
        assert!(std::fs::read_to_string(&p).unwrap().contains("g2"));

        let _ = std::fs::remove_dir_all(&home);
    }

    /// **没有磁盘文件的东西改不了** —— 而且要能跟「你填错了」分开。
    ///
    /// 没落盘配置的 server（只在内存注册表里）点「设置」
    /// 不该崩、也不该报一个「名字不合法」那种误导的错。
    #[test]
    fn 没有配置文件时报不可编辑() {
        let (roots, home) = tmp_roots("nofile");
        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let err = update(&mgr, &roots, update_req("ghost", None)).unwrap_err();
        assert!(
            matches!(err, InstallError::NotEditable(_)),
            "该是 NotEditable，实际 {err:?}"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    /// `find_config` **不能把备份文件当配置**。
    ///
    /// 这台机器上真有一个 `volcengine-search.toml.bak-202611210855` ——
    /// 如果「找某个 id 的文件」和「加载所有配置」用了两套过滤规则，
    /// 编辑就可能改到备份上（而备份永远不会被加载 ⇒ 改了像是没生效）。
    #[test]
    fn 找配置时不认备份文件() {
        let (roots, home) = tmp_roots("bak");
        let p = write_cfg(
            &roots,
            None,
            "real",
            "name = \"r\"\ntransport = \"http\"\nurl = \"http://x/mcp\"\n",
        );
        let bak = roots.mcp().join("real.toml.bak-202611210855");
        std::fs::write(&bak, "这不是配置").unwrap();

        let found = crate::mcp::loader::find_config(&roots, "real").expect("该能找到");
        assert_eq!(found.0, p, "必须命中真的那个，不是 .bak");
        assert_eq!(found.1, None);

        let _ = std::fs::remove_dir_all(&home);
    }

    /// 私有那份的 id 是 `<agent>.<文件名>` —— 两个方向都要能对上。
    #[test]
    fn 按完整id找到私有文件() {
        let (roots, home) = tmp_roots("private-find");
        let p = write_cfg(
            &roots,
            Some("t1"),
            "gitea",
            "name = \"g\"\ntransport = \"http\"\nurl = \"http://x/mcp\"\n",
        );
        let found = crate::mcp::loader::find_config(&roots, "t1.gitea").expect("该能找到");
        assert_eq!(found.0, p);
        assert_eq!(found.1.as_deref(), Some("t1"));
        // ⚠️ 不带前缀的 id 不该命中私有文件（它是注册名，不是文件名）
        assert!(crate::mcp::loader::find_config(&roots, "gitea").is_none());
        let _ = std::fs::remove_dir_all(&home);
    }
}

/// 「删除」（2026-11-21）。
///
/// 这些测试钉的是**删完之后世界长什么样** —— 因为删除是四条轴一起动
/// （磁盘 / 注册表 / 开关状态 / 进程），漏一条的症状都不一样，而且都不报错。
#[cfg(test)]
mod remove_tests {
    use super::*;

    fn tmp_roots(tag: &str) -> (Roots, PathBuf) {
        let home = std::env::temp_dir().join(format!(
            "legion-remove-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        (Roots::from_home(&home), home)
    }

    fn write_cfg(roots: &Roots, owner: Option<&str>, short: &str, body: &str) -> PathBuf {
        let dir = match owner {
            Some(a) => roots.profile_mcp(a),
            None => roots.mcp(),
        };
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join(format!("{short}.toml"));
        std::fs::write(&p, body).unwrap();
        p
    }

    /// 装一条真的（走 install，让它进注册表），返回 manager。
    fn install_one(roots: &Roots, short: &str, owner: Option<&str>) -> Arc<Mutex<McpManager>> {
        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let req = InstallRequest {
            icon: None,
            dgc_credential: false,

            short: short.into(),
            name: None,
            owner: owner.map(String::from),
            // `/bin/true` 不会说 MCP ⇒ 握手失败，但**配置已写盘、已注册**
            transport: McpTransport::Stdio {
                command: "/bin/true".into(),
                args: vec![],
                env: vec![],
            },
        };
        let _ = install(&mgr, roots, req);
        mgr
    }

    /// ⭐⭐⭐ **删完之后：文件去回收站、注册表没有它、开关记录也没有它**。
    ///
    /// 三条一起断言，是因为它们清理的是**不同的轴**，各自漏掉都不报错：
    /// - 文件没移 → 下次 `sync_from_disk` 把它 added 回来（「删了又回来」）
    /// - 注册没摘 → 本次运行里它一直挂在列表中
    /// - 开关没清 → 重装同名「一装上就是关着的」
    #[test]
    fn 删除把四条轴都清干净() {
        let (roots, home) = tmp_roots("all");
        let p = write_cfg(
            &roots,
            Some("t1"),
            "gitea",
            "name = \"g\"\nowner = \"t1\"\ntransport = \"stdio\"\ncommand = \"/bin/true\"\n",
        );
        let mgr = install_one(&roots, "gitea", Some("t1"));
        assert!(
            mgr.lock()
                .unwrap()
                .list()
                .iter()
                .any(|(i, _, _)| *i == "t1.gitea"),
            "前提：它该在注册表里"
        );

        // 人点过「关掉」—— 这条记录删完必须一起没
        let mut st = crate::mcp::state::McpState::default();
        st.set_enabled("t1.gitea", false);
        st.save(&roots.mcp_state()).unwrap();

        let out = remove(&mgr, &roots, "t1.gitea").expect("该删成功");

        // ① 文件：不在原地了，在回收站
        assert!(!p.exists(), "原位置该没了：{}", p.display());
        let trash = out.trash.expect("该有回收站落点");
        assert!(trash.exists(), "回收站里该有：{}", trash.display());
        assert_eq!(trash.parent().unwrap(), roots.trash().join("mcp"));
        assert!(
            trash.starts_with(roots.trash()),
            "回收站必须在 <数据根>/trash/ 下，实际 {}",
            trash.display()
        );
        // 内容原样（没被重写成展开版之类）
        let kept = std::fs::read_to_string(&trash).unwrap();
        assert!(kept.contains("owner = \"t1\""), "{kept}");

        // ② 注册表
        assert!(out.was_registered, "它原来在注册表里");
        assert!(
            !mgr.lock()
                .unwrap()
                .list()
                .iter()
                .any(|(i, _, _)| *i == "t1.gitea"),
            "注册表里该没有了"
        );

        // ③ 开关记录
        assert!(out.cleared_state, "该清掉那条「关着」的记录");
        let st2 = crate::mcp::state::McpState::load(&roots.mcp_state()).unwrap();
        assert!(st2.is_enabled("t1.gitea"), "记录清掉后就是「开」的默认值");

        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⚠️ **回收站不能被当成配置扫到** —— 这是「放外面」的全部意义。
    ///
    /// 如果哪天有人把 `trash` 挪进 `mcp/`（或加进 `scan_all` 的目录表），
    /// 这条会红。那时症状是：删掉的 server **还在列表里**，而且点它
    /// 开关会写到一份「回收站里的文件」上。
    #[test]
    fn 回收站里的东西扫不到() {
        let (roots, home) = tmp_roots("scan");
        write_cfg(
            &roots,
            None,
            "gh",
            "name = \"gh\"\ntransport = \"http\"\nurl = \"http://x/mcp\"\n",
        );
        let mgr = Arc::new(Mutex::new(McpManager::new()));
        let out = remove(&mgr, &roots, "gh").expect("该删成功");
        let trash = out.trash.unwrap();

        let (found, _report) = crate::mcp::loader::scan_all(&roots);
        assert!(
            found.iter().all(|f| f.path != trash),
            "回收站里的 {} 被当成配置扫到了",
            trash.display()
        );
        assert!(found.is_empty(), "删完之后该一个配置都不剩");

        let _ = std::fs::remove_dir_all(&home);
    }

    /// 同一条**连续删两次**不许互相覆盖（毫秒级撞车要加序号）。
    ///
    /// 装 → 删 → 再装回来 → 再删，两份回收站文件都得在。
    /// 不然第一次删的那份就被第二次挤掉了 —— 而那正是「删错了想找回」
    /// 时唯一的那份。
    #[test]
    fn 同一条删两次两份都留在回收站() {
        let (roots, home) = tmp_roots("twice");
        let body = "name = \"x\"\ntransport = \"http\"\nurl = \"http://x/mcp\"\n";

        let mgr = Arc::new(Mutex::new(McpManager::new()));
        write_cfg(&roots, None, "x", body);
        let a = remove(&mgr, &roots, "x").expect("第一次删").trash.unwrap();

        write_cfg(&roots, None, "x", body);
        let b = remove(&mgr, &roots, "x").expect("第二次删").trash.unwrap();

        assert_ne!(a, b, "两次落点不能是同一份");
        assert!(a.exists() && b.exists(), "两份都得在回收站里");

        let _ = std::fs::remove_dir_all(&home);
    }

    /// **没有文件可删的东西也能删** —— 而且回执如实说「本来就没文件」。
    ///
    /// 只在内存注册表里、没有落盘 toml 的 server。删它必须成功（否则界面那个按钮
    /// 又是个死的），但**不能**编一个回收站路径出来。
    #[test]
    fn 没有配置文件的也能删且如实回报() {
        let (roots, home) = tmp_roots("nofile");
        let mgr = Arc::new(Mutex::new(McpManager::new()));
        mgr.lock()
            .unwrap()
            .register(McpServerConfig {
                icon: None,
                dgc_credential: false,

                enabled: true,
                id: "ghost".into(),
                name: "幽灵".into(),
                tools_filter: Default::default(),
                owner: None,
                transport: McpTransport::Stdio {
                    command: "__legion_test_should_not_spawn__".into(),
                    args: vec![],
                    env: vec![],
                },
            })
            .unwrap();

        let out = remove(&mgr, &roots, "ghost").expect("该删成功");
        assert_eq!(out.trash, None, "没有文件就**不能编一个回收站路径**");
        assert!(out.was_registered);
        assert!(!out.cleared_state, "本来就没记录");
        assert!(mgr.lock().unwrap().list().is_empty());

        let _ = std::fs::remove_dir_all(&home);
    }

    /// ⭐ **删掉的如果是「关着」的，重装同名必须回到「开着」**。
    ///
    /// 这条是「清开关记录」那一步的**用户可见后果**，单独钉一次：
    /// 不清理的话，用户删了再装，会得到一个**一装上就打不开**的 server，
    /// 而界面上没有任何地方解释为什么。
    #[test]
    fn 删了再装同名不会继承关着() {
        let (roots, home) = tmp_roots("reinstall");
        write_cfg(
            &roots,
            None,
            "re",
            "name = \"re\"\ntransport = \"http\"\nurl = \"http://x/mcp\"\n",
        );
        let mgr = Arc::new(Mutex::new(McpManager::new()));

        let mut st = crate::mcp::state::McpState::default();
        st.set_enabled("re", false);
        st.save(&roots.mcp_state()).unwrap();

        remove(&mgr, &roots, "re").expect("该删成功");

        // 再装一次同名
        let req = InstallRequest {
            icon: None,
            dgc_credential: false,

            short: "re".into(),
            name: None,
            owner: None,
            transport: McpTransport::Http {
                url: "http://x/mcp".into(),
                headers: vec![],
            },
        };
        // HTTP 握手会失败（x 不存在），但那不影响「装进去 + 默认开着」
        let _ = install(&mgr, &roots, req);

        let g = mgr.lock().unwrap();
        assert_eq!(g.is_enabled("re"), Some(true), "刚装完内存里该是开着的");
        drop(g);

        // ⚠️⚠️ **判据必须在盘上那份状态文件上**，不能只看内存。
        //
        // 内存这一层**永远**是开着的：`install` 填 `enabled: true` 就完了，
        // 它根本不去读 `mcp-state.json`。所以只看 `is_enabled` 的话，
        // 这条测试在「没清记录」的变异下**照样绿**（实测过）。
        //
        // 真正的故障发生在**重启之后**：`load_all` 会 `apply_state`，
        // 拿名单去关 —— 那时才「一装上就是关着的」。
        // 这正是「成功和失败隔了一次重启」那种最阴的形态 ⇒ 判据得盯着盘。
        let st2 = crate::mcp::state::McpState::load(&roots.mcp_state()).unwrap();
        assert!(
            st2.is_enabled("re"),
            "重启后会按这份文件把它关掉 —— 记录必须已经清了：{:?}",
            st2.disabled
        );
        assert!(!st2.disabled.contains_key("re"), "名单里不该还有这个 id");

        let _ = std::fs::remove_dir_all(&home);
    }
}
