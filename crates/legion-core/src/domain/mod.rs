//! 领域类型 —— **纯数据，无 IO，无框架**。
//!
//! 判据：这里的东西 `cargo test` 能测，`serde` 能序列化跨 IPC，**不认识 Tauri / 文件系统**。
//!
//! | 模块 | 是什么 |
//! |---|---|
//! | 本文件 | 住户（`AgentProfile`） |
//! | [`account`] | 账户（用户的账号：余额 / 用量 / 设备） |
//! | [`agent`] | agent 契约（`AgentSpec` / `ToolDescriptor` / 事件 / 回复） |
//! | [`capability`] | 权限（`ToolPolicy` / `ToolRef` / `Decision`） |
//! | [`toolset`] | 平台工具集（legion 自己给 agent 的能力，非 MCP） |
//! | [`mcp`] | MCP / 工作台（**真连接、要 spawn 进程**那一路） |

pub mod account;
pub mod agent;
pub mod capability;
pub mod mcp;
pub mod todo;
pub mod todo_tools;
pub mod toolset;

use std::path::PathBuf;

/// 一个 **agent 的 profile**（= 一个「房间」，D8）。
///
/// ## 一个 profile = 一个 agent（1:1，煊定）
///
/// 因为 **agent 层没有"会话"概念** —— 一个 profile = 一个 agent = 永远同一个会话。
/// ⇒ **`agent id` 就是 `profile id`**，不需要两套 id。
///
/// ## ⚠️ 刻意**没有**的字段（煊：「能发现就算胜利」）
///
/// - ❌ **不解析 `config.toml`** —— 那个解析"没啥意义"。
///   房间名就是 agent 标识，**不需要另外的配置**。
/// - ❌ 暂时没有权限 / 门牌（那是"分配档"，骨架期不碰）
///
/// 将来做「配置修改 / 管理」时再加字段 —— 但那时也不难，**能找到它就信手拈来**。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentProfile {
    /// agent 标识 —— **= profile 名 = 房间名**（D8）。
    /// （1:1 所以这三样是同一个东西，不做多套 id。）
    pub id: String,
    /// 显示名 —— 骨架期先等于 `id`。
    /// ⚠️ 将来若要"昵称"（显示名 ≠ 标识），**在这里加字段**，不要去改 `id` 的语义。
    pub name: String,
    /// 它这个「房间」在磁盘上的位置（隔离落点）。
    /// 用 `String` 过 IPC 更方便，这里保留 `PathBuf`：领域层不该为传输层变形。
    pub home: PathBuf,
}

/// 领域错误 —— **不依赖任何框架的错误类型**（壳负责把它转成它能懂的）。
#[derive(Debug)]
pub enum ProfileError {
    /// 根目录不存在 / 读不了
    Root(std::io::Error),
    /// 某个条目读不出元信息
    Entry {
        path: PathBuf,
        source: std::io::Error,
    },
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Root(e) => write!(f, "读不了 profiles 根目录：{e}"),
            Self::Entry { path, source } => {
                write!(f, "读不了条目 {}：{source}", path.display())
            }
        }
    }
}

impl std::error::Error for ProfileError {}
