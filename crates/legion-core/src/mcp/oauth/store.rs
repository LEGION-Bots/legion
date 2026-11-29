//! **token 落盘** —— 跟 `config.owner` 走同一个域。
//!
//! # 为什么不能简单塞进 `transport.headers`
//!
//! 现在 HTTPS MCP server 的凭据通道是「配置里写 `Authorization: Bearer ...`」。
//! OAuth 的 token 与它的差别不在于长什么样，而在于**它会自己变**：
//!
//! | | 手填 token | OAuth token |
//! |---|---|---|
//! | 谁改 | 人 | 进程（刷新） |
//! | 何时失效 | 人知道（他填的时候就带着过期时间） | 进程去撞 401 才知道 |
//! | 能不能只存在配置里 | ✅ | ❌ 轮转时要把新的写回去 |
//!
//! ⇒ 存配置里 = 每次刷新都要重写用户手写的 toml（那是「改用户的输入」），
//! 而且写失败时配置就坏了。**单独一份文件**，配置一个字不动。
//!
//! # 归属：跟 `config.owner` 走，不跟「谁在调用」走
//!
//! 判据是**共享的那份授权是谁的**：
//!
//! | server 的 `owner` | token 住在 | 谁能用 |
//! |---|---|---|
//! | `None`（公共） | `~/.legion/secrets/mcp-oauth/` | 所有 agent |
//! | `Some("t1")` | `~/.legion/profiles/t1/secrets/mcp-oauth/` | 只有 t1 |
//!
//! ⚠️ 这跟 `secrets::resolve` 的「私有优先、公共兜底」**方向相反**，别照抄：
//! 那里是「查找」，这里是「归属」。一个公共 server 的 token 被某个 agent 的
//! 私有域覆盖，等于**共享一把别人不知道的钥匙**，比没有更糟。
//!
//! # 文件内容说清楚「这 token 是给谁的」
//!
//! 光存 `access_token` 不够 —— `token_endpoint` / `client_id` / `resource`
//! 是刷新时必须的，少了它们，「重新授权」和「刷新」会被迫走同一条路
//! （因为不知道去哪刷新、也不知道替哪个资源换）。

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::domain::scope::Scope;
use crate::paths::Roots;

use super::error::OAuthError;
use super::exchange::TokenSet;

/// 落盘的一条完整记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenRecord {
    pub tokens: TokenSet,
    /// 刷新时要打的那个端点。
    pub token_endpoint: String,
    /// DCR 注册下来的 client（`token_endpoint_auth_method: none`，公共客户端）。
    ///
    /// ⚠️ 它跟票分两个文件存（[`ClientRecord`]），这里留着是**刷新要用**的副本。
    /// 断开时整个文件删掉，但 client 记录还在 ⇒ 下次连接不必重新注册。
    pub client_id: String,
    /// RFC 8707 的 `resource` —— 刷新时**也要带**，否则拿到的 token 可能不认这个 server。
    pub resource: String,
    /// 撤销端点（RFC 7009）。**只从授权服务器元数据里读，不猜**。
    ///
    /// ## 为什么 `None` 不能当场当"对方不支持"
    ///
    /// 两种 `None` 得分清：
    ///
    /// | 情况 | 含义 | 界面该说 |
    /// |---|---|---|
    /// | 元数据里没这个字段 | 对方真的没实现 | 「对方没有提供撤销端点」|
    /// | 这份记录是**旧版写的**（没这个字段） | 我们没存过 | 「这张票是旧版记的，不知道去哪撤销」|
    ///
    /// ⇒ 所以撤销结果是个多态的枚举，不是一个布。
    #[serde(default)]
    pub revocation_endpoint: Option<String>,
}

/// DCR 注册下来的那个 client —— **跟票分两个文件**，断开时不删它。
///
/// # 为什么值得单独存
///
/// 票被删掉之后，client 注册在授权服务器那边**仍然存在**。把它也丢掉的话，
/// 下次点「连接」会再 DCR 一个，用户在 AS 的授权列表里就会看到一串
/// 同名的 `legion`——这是真实发生过的（2026-11-29 真机：断开重连一次就多一条）。
///
/// # ⚠️ 复用它是**有条件**的
///
/// | 条件 | 不满足时 |
/// |---|---|
/// | `issuer` 一样 | 换了个授权服务器 ⇒ 这个 client_id 是给别人的证件，不能用 |
/// | 能把 `port` 绑回来 | 授权服务器逐字比对 `redirect_uri`（RFC 6749 §3.1.2）；端口变了地址就变了 |
///
/// 两条任一不满足 ⇒ 降级成「随机端口 + 重新注册」。那条路一直是对的，只是成本高。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientRecord {
    pub client_id: String,
    /// 注册时的授权服务器。复用前必须跟当前发现到的那个比。
    pub issuer: String,
    /// 注册时提交的 `redirect_uri` 里的端口。
    ///
    /// ⚠️ 存端口而不是整串地址：`redirect_uri` 由
    /// [`super::loopback::LoopbackListener`] 根据端口算出来，只留一个源。
    /// 两处各存一份的话，`CALLBACK_PATH` 一改就会不一致。
    pub port: u16,
}

/// 某个作用域的 token 目录（`<那个域的 secrets>/mcp-oauth`）。
///
/// ⚠️ 只算路径，**不建目录**（跟 `paths.rs` 的纪律一致：算路径和造目录是两件事）。
pub fn dir_for(roots: &Roots, scope: &Scope) -> PathBuf {
    match scope {
        Scope::Root => roots.secrets().join("mcp-oauth"),
        // ⚠️ 用 `profile(agent)` 而不是 `profiles()/agent` —— 那是路径的唯一真相源。
        Scope::Agent(agent) => roots.profile(agent).join("secrets").join("mcp-oauth"),
    }
}

/// 写进去（原子替换 + 600）。
///
/// 返回落盘路径 —— 判据要拿它跟 `dir_for` 算出来的比。
pub fn save(dir: &Path, server_id: &str, rec: &TokenRecord) -> Result<PathBuf, OAuthError> {
    let path = path_for(dir, server_id)?;

    std::fs::create_dir_all(dir).map_err(|e| OAuthError::TokenStore {
        path: dir.display().to_string(),
        detail: format!("建目录失败：{e}"),
    })?;

    let json = serde_json::to_string_pretty(rec).map_err(|e| OAuthError::TokenStore {
        path: path.display().to_string(),
        detail: format!("序列化失败：{e}"),
    })?;

    // ⚠️ 先写临时文件再 rename：写一半崩掉（磁盘满 / 被 kill）时，
    //    旧记录还在。直接覆写的话那一刻就两条都没了 —— 用户被踢出登录，
    //    而原因是一行读不出来的 JSON。
    // ⚠️ 临时文件的名字**不能用 `with_extension`**：那是**替换**扩展名。
    //
    //    `t1.sentry` 会变成 `t1.tmp` —— 于是同一作用域里 `t1.a` 和 `t1.b`
    //    的临时文件是**同一个路径**，两个 server 同时授权就会互相踩
    //    （A 写了一半、B rename 走，结果 A 的票消失或 B 的票是坏的）。
    //    而 server id 带点是常态（`t1.fakeoauth401`）。
    let tmp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    write_600(&tmp, &json)?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        OAuthError::TokenStore {
            path: path.display().to_string(),
            detail: format!("替换失败：{e}"),
        }
    })?;
    Ok(path)
}

/// 读出来。
///
/// ⚠️ 三态，**别压成两态**：
///
/// | 返回 | 含义 |
/// |---|---|
/// | `Ok(None)` | 没有这份授权（从没登过，或被动过 `clear`） |
/// | `Ok(Some(_))` | 有 |
/// | `Err(_)` | **有文件但读不出来**（被截断 / 被手改坏）—— 要报，不能当成「没登录」 |
///
/// 把第三种压成 `None` 的后果：界面上显示「未连接」，用户点连接、重新授权，
/// 而真正的原因（磁盘坏了 / 文件被改）永远不会被说出来。
pub fn load(dir: &Path, server_id: &str) -> Result<Option<TokenRecord>, OAuthError> {
    let path = path_for(dir, server_id)?;
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(OAuthError::TokenStore {
                path: path.display().to_string(),
                detail: format!("读失败：{e}"),
            })
        }
    };
    serde_json::from_str(&raw)
        .map(Some)
        .map_err(|e| OAuthError::TokenStore {
            path: path.display().to_string(),
            detail: format!("文件在，但内容读不出来：{e}"),
        })
}

/// 删掉（「断开连接」）。
///
/// 返回 `true` = 真删了；`false` = 本来就没有（**不是错误** —— 幂等）。
pub fn clear(dir: &Path, server_id: &str) -> Result<bool, OAuthError> {
    let path = path_for(dir, server_id)?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(OAuthError::TokenStore {
            path: path.display().to_string(),
            detail: format!("删失败：{e}"),
        }),
    }
}

/// server id → 文件名。
///
/// ⚠️ 这里是**路径穿越防线**：id 会被拼进路径，所以不许有分隔符。
/// 跟 `secrets::validate_name` 不同，这里**允许 `.`** —— server id 里带点很常见
/// （`t1.fakeoauth401`），而它不会造成穿越（只有 `..` 会，单独挡掉）。
fn path_for(dir: &Path, server_id: &str) -> Result<PathBuf, OAuthError> {
    let bad = server_id.is_empty()
        || server_id == "."
        || server_id == ".."
        || server_id.contains('/')
        || server_id.contains('\\')
        || server_id.contains('\0');
    if bad {
        return Err(OAuthError::TokenStore {
            path: dir.display().to_string(),
            detail: format!("server id 不能当文件名：{server_id:?}"),
        });
    }
    Ok(dir.join(server_id))
}

/// client 记录的文件名 —— **票的旁边**加一个后缀，不同目录。
///
/// ⚠️ 为什么要加后缀而不是放另一个目录：两者生命周期不同却总是一起被读，
/// 放同一个目录里「删票不删 client」才看得清楚（而且 `ls` 一眼能对上号）。
/// ⚠️ 同样过 [`path_for`] 那道防线 —— 不要在别的地方拼路径。
pub const CLIENT_SUFFIX: &str = ".client";

fn client_path_for(dir: &Path, server_id: &str) -> Result<PathBuf, OAuthError> {
    let p = path_for(dir, server_id)?;
    Ok(p.with_file_name(format!(
        "{}{CLIENT_SUFFIX}",
        p.file_name().unwrap_or_default().to_string_lossy()
    )))
}

/// 存 client 注册（注册成功后**立刻**存，不等拿到票）。
///
/// ⚠️ 不等拿到票才存：用户在那次授权里点了「取消」，注册在 AS 那边**已经发生了**。
/// 现在存下来，下次点「连接」才能复用它，而不是再注册一个。
pub fn save_client(dir: &Path, server_id: &str, rec: &ClientRecord) -> Result<PathBuf, OAuthError> {
    let path = client_path_for(dir, server_id)?;
    std::fs::create_dir_all(dir).map_err(|e| OAuthError::TokenStore {
        path: dir.display().to_string(),
        detail: format!("建目录失败：{e}"),
    })?;
    let json = serde_json::to_string_pretty(rec).map_err(|e| OAuthError::TokenStore {
        path: path.display().to_string(),
        detail: format!("序列化失败：{e}"),
    })?;
    let tmp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name().unwrap_or_default().to_string_lossy()
    ));
    write_600(&tmp, &json)?;
    std::fs::rename(&tmp, &path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        OAuthError::TokenStore {
            path: path.display().to_string(),
            detail: format!("替换失败：{e}"),
        }
    })?;
    Ok(path)
}

/// 读 client 记录。三态同 [`load`]。
pub fn load_client(dir: &Path, server_id: &str) -> Result<Option<ClientRecord>, OAuthError> {
    let path = client_path_for(dir, server_id)?;
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(OAuthError::TokenStore {
                path: path.display().to_string(),
                detail: format!("读失败：{e}"),
            })
        }
    };
    serde_json::from_str(&raw)
        .map(Some)
        .map_err(|e| OAuthError::TokenStore {
            path: path.display().to_string(),
            detail: format!("文件在，但内容读不出来：{e}"),
        })
}

/// 抹掉 client 记录（对方说 `invalid_client` 时用 —— 下次重新注册）。
pub fn clear_client(dir: &Path, server_id: &str) -> Result<bool, OAuthError> {
    let path = client_path_for(dir, server_id)?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(OAuthError::TokenStore {
            path: path.display().to_string(),
            detail: format!("删失败：{e}"),
        }),
    }
}

/// 以 600 写文件。
///
/// ⚠️ 权限必须在**创建时**就给（`OpenOptions::mode`），不能先写完再 `chmod`
/// —— 那中间有一个窗口，文件是照着 umask 的权限躺在盘上的。
fn write_600(path: &Path, content: &str) -> Result<(), OAuthError> {
    use std::io::Write as _;

    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|e| OAuthError::TokenStore {
        path: path.display().to_string(),
        detail: format!("建文件失败：{e}"),
    })?;
    f.write_all(content.as_bytes())
        .map_err(|e| OAuthError::TokenStore {
            path: path.display().to_string(),
            detail: format!("写失败：{e}"),
        })?;
    f.flush().map_err(|e| OAuthError::TokenStore {
        path: path.display().to_string(),
        detail: format!("flush 失败：{e}"),
    })?;
    Ok(())
}
