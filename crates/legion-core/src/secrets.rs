//! **秘密存储** —— `${secret:名字}` 的真值从这来（issue #355 / P0-2）。
//!
//! # 它解决什么问题
//!
//! `~/.legion/mcp/*.toml` 里原来写的是**明文 token**。后果很具体：
//! 这个文件会被贴进 issue、发给同事、提交进 git —— 顺手就漏了。
//!
//! ⇒ 配置里**只留引用**，真值住在 `~/.legion/secrets/<名字>`（权限 600）：
//!
//! ```toml
//! [env]
//! GITEA_ACCESS_TOKEN = "${secret:gitea}"
//! ```
//!
//! ```text
//! $ ls -l ~/.legion/secrets/
//! -rw-------  gitea
//! ```
//!
//! **判据：配置可以到处飞，真值只留在原地。**
//!
//! # ⚠️ 名字校验是安全边界，不是洁癖
//!
//! 名字会**变成文件名**，所以 `../` 这类输入必须挡在解析层
//! （`${secret:../../profiles/adai/memory.redb}` 能读到任意文件）。
//! 规则：只允许 `[A-Za-z0-9_-]`。
//! `-` 不许开头（`-rf` 那种以 `-` 开头的名字在 shell 里很烦人）。
//!
//! # ⚠️ v1 不加密（2026-11-10 煊拍板）
//!
//! 加密（workbuddy 那种 AES + master key）防的是「密文被单独复制走」。
//! 但这个威胁现在不存在 —— 我们的场景是单机。
//! 有真观测到再上，别为还没到来的问题买单。
//! 现在做的是**分层**：配置里没有秘密 + 真值单独一个目录且 600。
//!
//! # ⚠️ 为什么不放钥匙串（2026-11-19 重核）
//!
//! ⛔ **根本理由：坐标系对不上，不是实现难。**
//!
//! | | 钥匙串 | 本模块 / legion |
//! |---|---|---|
//! | 秘密绑在什么上 | **调用它的那个程序的身份**（uid + 签名） | **路径**（`LEGION_HOME` + scope） |
//! | 有没有「根」 | ❌ 全局单例 | ✅ `Roots`，测试靠换根隔离 |
//! | 有没有「域」 | ❌ 一个命名空间 | ✅ 根域 / `profiles/<agent>/secrets/` |
//!
//! legion 的隔离单位是**作用域**（见 [`SecretError::WrongScope`]），钥匙串的隔离单位是
//! **进程**。两个词不是深浅之分，是维度不同 ⇒ 接上去以后「agent 各自的密钥」这件事
//! 在钥匙串里表达不出来，只能靠名字前缀硬凑，而那正是 [`SecretError::WrongScope`] 想拦的东西。
//!
//! 附带代价（都不是「能不能跑」，是「语义对不对等」）：
//!
//! - **Linux 没有对等物**：`keyutils` 是内核态、**重启即失**（官方自述「当 secure cache 用」）；
//!   Secret Service 要桌面环境，headless / CI runner 没有。
//!   （旧版注释说「要 `libdbus-1-dev`、编译期失败」—— 用 `linux-keyutils-keyring-store`
//!   已经绕开了，但那只是把「编译不过」换成「持久性不对等」。）
//! - **Windows 默认 `Enterprise` 持久化**会跨 AD 漫游；可改 `Local`，所以这条是能谈的。
//! - **Windows 单条 blob 上限 2560 字节**（`CRED_MAX_CREDENTIAL_BLOB_SIZE = 5*512`）——
//!   存 token 够，存一整份 JSON 不够，且超了要自己处理。
//! - **CI 验不了**：runner 上没有凭据库 ⇒ 平台实现那层只能靠人真机点一遍。
//!
//! ## ⚠️ 一条被推翻的旧理由（别再拿它当依据）
//!
//! 旧注释写「macOS 开发期二进制未签名 ⇒ 每次重编译都弹窗」。**2026-11-19 实测没能复现**：
//! 裸二进制（`code object is not signed at all`）SET / GET 都通过，改代码重编拿新 cdhash
//! 再读**仍然通过**。
//!
//! ⚠️ 但这个实测的边界要说清：终端里跑时 macOS 把访问归因给 **responsible process**
//! = 已签名的终端；从 Finder 双击 `.app` 那条路**没验过**（既没证实也没推翻）。
//! ⇒ 结论是「不能拿它当挡路的理由」，不是「弹窗不存在」。
//!
//! ## ⚠️⚠️ 更要紧的是：**换钥匙串不会让威胁模型变好**
//!
//! 钥匙串防的是「**文件被单独拿走**」（备份、同步盘、换机、硬盘被带走）。
//! 它**不防同 uid 跑着的代码** —— 而那些代码照样能读钥匙串。
//! 同一个陷阱往上再套一层（加密 + 存在别处）也一样：**加密的密钥自己又要存哪？**
//! 静态常量防不了本机、用户口令会让 agent 框架每次启动都要人输、
//! 系统钥匙串绕回原点、服务端下发则离线不可用。
//!
//! ⇒ 真要防本机代码只有一条路：**秘密不在这个 uid 能读到的地方**
//! （服务端持有，或 Secure Enclave + 每次生物识别）。那是产品形态问题，不是存储选型问题。
//!
//! ## 那「隔离」靠什么
//!
//! 不靠把箱子锁上，靠**每个 agent 只有自己那一格 + 那把钥匙本身是限权的**
//! （例：每个 agent 一个自己的 gitea 账号，token 只进 `profiles/<agent>/secrets/`）。
//! 泄露的半径由**权限**决定，不由**密文**决定。

use std::fmt;
use std::path::{Path, PathBuf};

use crate::paths::Roots;

/// 一次 secret 读取 / 写入出的错。
///
/// ⚠️ 每条都要能**直接给用户看** —— 它最终会出现在 MCP 加载失败的 `reason` 里。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    /// 名字不合法（会变成文件名 ⇒ 安全边界）。
    InvalidName { name: String, reason: String },
    /// 文件不存在 —— 最常见的一种「你忘了填」。
    NotFound { name: String, path: PathBuf },
    /// 文件在，但是空的 ⇒ 等同于没填。
    Empty { name: String, path: PathBuf },
    /// ⭐⭐ **作用域用错了** —— 这个 secret 在**本作用域**里没有，
    /// 但在**别的作用域**里有。
    ///
    /// ## ⚠️ 为什么要单独一个变体，不能归到 `NotFound`
    ///
    /// 两者给用户的**行动建议完全相反**：
    ///
    /// | 错误 | 正确的下一步 |
    /// |---|---|
    /// | `NotFound` | 「去写一个」 |
    /// | `WrongScope` | 「**别写** —— 写了就变成公共的了」 |
    ///
    /// 🐛 2026-11-13 实测（t1 亲自跑的）：根域 toml 引用 `${secret:t1only}`
    /// （它只在 `profiles/t1/secrets/` 里），旧报错是：
    ///
    /// ```text
    /// secret「t1only」读不到：~/.legion/secrets/t1only 不存在
    /// 请在 ~/.legion/secrets/t1only 里写入真值后重试
    /// ```
    ///
    /// 照做的事就是：**把 t1 的私有 token 复制到公共根域** ——
    /// 它从「t1 的」变成「所有人的」，而且没人看得出来。
    /// 这正是同一类取巧的入口。
    WrongScope {
        name: String,
        /// 本作用域找过的路径
        looked: PathBuf,
        /// 找到它的地方：`(作用域标签, 路径)`
        found_in: Vec<(String, PathBuf)>,
    },
    /// 其他 IO 错误（权限 / 磁盘）。
    Io { path: PathBuf, message: String },
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName { name, reason } => {
                write!(f, "secret 名字 {name:?} 不合法：{reason}")
            }
            Self::NotFound { name, path } => write!(
                f,
                "secret「{name}」读不到：{} 不存在\n请在 {} 里写入真值后重试",
                path.display(),
                path.display()
            ),
            Self::Empty { name, path } => write!(
                f,
                "secret「{name}」是空的：{} 里没有内容\n请把真值写进 {}",
                path.display(),
                path.display()
            ),
            Self::WrongScope {
                name,
                looked,
                found_in,
            } => {
                writeln!(
                    f,
                    "secret「{name}」在**本作用域**里没有：{} 不存在",
                    looked.display()
                )?;
                writeln!(f)?;
                writeln!(f, "⭐ 但它在这里有：")?;
                for (who, path) in found_in {
                    writeln!(f, "   · {who}：{}", path.display())?;
                }
                writeln!(f)?;
                writeln!(
                    f,
                    "⚠️ **别把它复制到当前作用域** —— 那会让它从私人变成公共，"
                )?;
                writeln!(f, "而且没人看得出来。")?;
                writeln!(f)?;
                writeln!(
                    f,
                    "· 根域看不见子域（单向可见）：要用就**在那个作用域里用它**"
                )?;
                writeln!(
                    f,
                    "· agent 想要自己的凭据：让它在自己房间里建 secret，并 install **自己的** server（归属是自己）"
                )?;
                write!(f, "· 真想让它公共：确认这是你的意图，再显式写一份")
            }
            Self::Io { path, message } => write!(f, "{}：{message}", path.display()),
        }
    }
}

impl std::error::Error for SecretError {}

/// ⭐ **秘密目录**（`~/.legion/secrets/`）。
///
/// ⚠️ 只算路径，**不建目录**（跟 `paths.rs` 的纪律一致：算路径和造目录是两件事）。
/// 写入时才 `create_dir_all`。
pub fn dir() -> PathBuf {
    Roots::detect().secrets()
}

/// ⭐⭐ 一次解析的结果 —— **`from` 不是装饰**。
///
/// ## 「这个 token 到底是谁的」
///
/// 2026-11-13 之前，这个问题的答案是**靠 hash 比对反推**出来的：
/// 我把 `~/.legion/secrets/gitea` 和 `profiles/*/secrets/gitea` 都 shasum 一遍，
/// 再看进程 env 里那个 hash 对得上谁。这不该由人肉做。
///
/// ⇒ `from` 直接回答它。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// 真值
    pub value: String,
    /// ⭐ 从**哪一层**读到的
    pub from: crate::domain::scope::Scope,
}

impl Resolved {
    /// 这个值是不是公共的（来自根域）。
    ///
    /// ⚠️ 用途要克制：**别拿它做权限判断** —— 那是 `owner` 的事。
    /// 它只回答「这个值哪来的」。
    pub fn is_public(&self) -> bool {
        self.from.is_root()
    }
}

/// ⭐⭐ **按作用域解析一个 secret** —— 私有优先、公共兜底。
///
/// # 查找顺序
///
/// ```text
/// Scope::Agent(t1) 找 "gitea"：
///   ① profiles/<agent>/secrets/  ← 私有，赢
///   ② ~/.legion/secrets/gitea     ← 公共，兜底
///
/// Scope::Root 找 "gitea"：
///   ① ~/.legion/secrets/gitea     ← 只有这一层
///   （⚠️ **绝不往下看子域** —— 看了就等于把私人 token 广播给所有 agent）
/// ```
///
/// # ⚠️ 为什么 agent 域也要公共兜底
///
/// 「公共的」意思是**谁都能用**，不是「只有根域自己能读」。
/// 一个 agent 的 server 引用 `${secret:gitea}` 而它自己没写一份 ——
/// 用公共那份是对的（这正是 `/etc` 的语义）。
///
/// # ⚠️ 根域**不**兜底到子域
///
/// 单向可见。根域 toml 引用一个只在 t1 房间里的名字 ⇒ [`SecretError::WrongScope`]，
/// 并且报错里会**列出它在谁那儿** —— 否则用户会照旧报错去根域写一份，
/// 那就把私人凭据变成公共的了。
pub fn resolve(name: &str, scope: &crate::domain::scope::Scope) -> Result<Resolved, SecretError> {
    resolve_with_roots(&Roots::detect(), name, scope)
}

/// [`resolve`] 的**纯函数版本**（数据根由外面给，测试能造一个假 home）。
///
/// ⚠️ 跟 `expand_map_in` 同一个纪律：**测试不该读用户真实的 `~/.legion`**，
/// 否则「你机器上有没有 gitea」会决定单测红不红。
pub fn resolve_with_roots(
    roots: &Roots,
    name: &str,
    scope: &crate::domain::scope::Scope,
) -> Result<Resolved, SecretError> {
    use crate::domain::scope::Scope;

    validate_name(name)?;

    // ① 私有优先（只有 agent 域有这一层）
    if let Scope::Agent(agent) = scope {
        let private = roots.profile(agent).join("secrets");
        match read_from(&private, name) {
            Ok(value) => {
                return Ok(Resolved {
                    value,
                    from: scope.clone(),
                })
            }
            // 「没有」才继续往下走 —— 其余错误（空的 / IO）要如实报，
            // 不能静默退到公共那份（那样「我明明写了却不生效」会变成谜）
            Err(SecretError::NotFound { .. }) => {}
            Err(e) => return Err(e),
        }
    }

    // ② 公共兜底
    match read_from(&roots.secrets(), name) {
        Ok(value) => Ok(Resolved {
            value,
            from: Scope::Root,
        }),
        Err(SecretError::NotFound { path, .. }) => {
            // ③ ⭐ 根域没有，但**别人房间里有** ⇒ 作用域用错了，不是「忘了填」
            let found_in = find_in_other_scopes(roots, name, scope);
            if found_in.is_empty() {
                Err(SecretError::NotFound {
                    name: name.to_string(),
                    path,
                })
            } else {
                Err(SecretError::WrongScope {
                    name: name.to_string(),
                    looked: path,
                    found_in,
                })
            }
        }
        Err(e) => Err(e),
    }
}

/// 在**当前作用域之外**找这个名字 —— ⚠️ **只用来做报错提示，绝不读取值**。
///
/// 只 stat 文件在不在，`read_from` 一次都不调（读了就等于把值取出来了，
/// 而这时候我们只是想把错误说清楚）。
fn find_in_other_scopes(
    roots: &Roots,
    name: &str,
    current: &crate::domain::scope::Scope,
) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(roots.profiles()) else {
        return out;
    };
    for e in entries.flatten() {
        let Some(agent) = e.file_name().to_str().map(str::to_string) else {
            continue;
        };
        // 跳过自己（agent 域自己那一层已经在 resolve 里查过了）
        if current.agent_id() == Some(agent.as_str()) {
            continue;
        }
        let dir = e.path().join("secrets");
        let path = dir.join(name);
        if path.is_file() {
            // 精确到**文件**而不是目录 —— 报错是给人照着去找的
            out.push((format!("{agent} 的私人"), path));
        }
    }
    out.sort();
    out
}

/// 校验名字 —— 它会变成文件名，所以这层就是**路径穿越防线**。
///
/// 允许：ASCII 字母数字、`-`、`_`。其他一律拒（`.` 也拒 —— 顺手挡掉 `..`）。
/// 不允许以 `-` 开头（`-rf` 那类名字在 shell 里很烦人）。
pub fn validate_name(name: &str) -> Result<(), SecretError> {
    if name.is_empty() {
        return Err(SecretError::InvalidName {
            name: name.to_string(),
            reason: "名字是空的".to_string(),
        });
    }
    let bad = name
        .chars()
        .find(|c| !(c.is_ascii_alphanumeric() || matches!(c, '-' | '_')));
    if let Some(c) = bad {
        return Err(SecretError::InvalidName {
            name: name.to_string(),
            reason: format!(
                "只能包含字母、数字、`-`、`_`，不能有 {c:?}\
                 （`/`、`.`、`\\` 都不行 —— 它会变成文件名，挡的是路径穿越）"
            ),
        });
    }
    if name.starts_with('-') {
        return Err(SecretError::InvalidName {
            name: name.to_string(),
            reason: "不能以 `-` 开头".to_string(),
        });
    }
    Ok(())
}

/// 读一个 secret 的真值。
///
/// ⚠️ **只 trim 尾部换行**（`\n` / `\r\n`）—— 用编辑器 / `echo` 写进来的文件
/// 几乎总是带一个换行，不 trim 会把换行当 token 的一部分喂给子进程，
/// 症状是「认证失败」而不是「值错了」，极难查。
/// **不 trim 空格**：那是改用户的输入，不是修格式。
///
/// ⚠️ 这是**根域专用**的旧入口（等价于 `resolve(name, &Scope::Root)`，
/// 但不会给跨作用域提示）。新代码请用 [`resolve`]。
pub fn read(name: &str) -> Result<String, SecretError> {
    read_from(&dir(), name)
}

/// 同上，但**目录由外面给** —— 纯函数版本，测试就靠它（不碰用户数据）。
pub fn read_from(dir: &Path, name: &str) -> Result<String, SecretError> {
    validate_name(name)?;
    let path = dir.join(name);
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(SecretError::NotFound {
                name: name.to_string(),
                path,
            })
        }
        Err(e) => {
            return Err(SecretError::Io {
                path,
                message: e.to_string(),
            })
        }
    };
    let val = raw.trim_end_matches(['\n', '\r']);
    if val.is_empty() {
        return Err(SecretError::Empty {
            name: name.to_string(),
            path,
        });
    }
    Ok(val.to_string())
}

/// 写一个 secret 的真值（权限 600），返回文件路径。
///
/// ## ⚠️ 建文件时就带 600，不是写完再 chmod
///
/// 写完再 `set_permissions` 会有一个窗口期：文件已存在、权限还是默认的 644。
/// ⇒ 用 `OpenOptions::mode(0o600)` 建，再补一次 `set_permissions`
/// （补那次是为了**已存在的旧文件** —— `mode` 只在创建时生效）。
pub fn write(name: &str, value: &str) -> Result<PathBuf, SecretError> {
    write_to(&dir(), name, value)
}

/// 同上，目录由外面给（测试用）。
pub fn write_to(dir: &Path, name: &str, value: &str) -> Result<PathBuf, SecretError> {
    validate_name(name)?;
    std::fs::create_dir_all(dir).map_err(|e| SecretError::Io {
        path: dir.to_path_buf(),
        message: e.to_string(),
    })?;
    let path = dir.join(name);

    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| SecretError::Io {
                path: path.clone(),
                message: e.to_string(),
            })?;
        f.write_all(value.as_bytes()).map_err(|e| SecretError::Io {
            path: path.clone(),
            message: e.to_string(),
        })?;
        // 旧文件可能是 644 —— `mode()` 只在创建时生效，这里补一刀
        set_mode_600(&path)?;
    }

    #[cfg(not(unix))]
    {
        std::fs::write(&path, value).map_err(|e| SecretError::Io {
            path: path.clone(),
            message: e.to_string(),
        })?;
        // ⚠️ Windows 上 600 这个概念不存在（ACL 是另一套）。
        //    v1 不假装做 ACL —— 只是不加，并在这里说明。
    }

    Ok(path)
}

#[cfg(unix)]
fn set_mode_600(path: &Path) -> Result<(), SecretError> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
        SecretError::Io {
            path: path.to_path_buf(),
            message: format!("设不了权限 600：{e}"),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::scope::Scope;

    // ── ⭐⭐ 作用域解析（#444 阶段 3）──
    //
    // ⚠️ 全部用**假 home**（`Roots::from_home(tmpdir)`），
    //    绝不读用户真实的 `~/.legion` —— 否则「你机器上有没有 gitea」
    //    会决定单测红不红。

    /// 造一棵假的目录树：根域 secrets + 任意几个 agent 房间。
    fn fake_roots(tag: &str, agents: &[&str]) -> Roots {
        let home = tmpdir(tag);
        let roots = Roots::from_home(&home);
        for a in agents {
            std::fs::create_dir_all(roots.profile(a).join("secrets")).unwrap();
        }
        std::fs::create_dir_all(roots.secrets()).unwrap();
        roots
    }

    /// ⭐ **agent 域：私有优先** —— 自己房间有就用自己那份。
    #[test]
    fn resolve_agent域优先读自己房间() {
        let roots = fake_roots("rs-private-first", &["t1"]);
        write_to(&roots.secrets(), "gitea", "PUBLIC-TOKEN").unwrap();
        write_to(&roots.profile("t1").join("secrets"), "gitea", "T1-TOKEN").unwrap();

        let r = resolve_with_roots(&roots, "gitea", &Scope::Agent("t1".into())).unwrap();
        assert_eq!(r.value, "T1-TOKEN", "自己房间有一份，就该用自己的");
        assert_eq!(r.from, Scope::Agent("t1".into()), "`from` 必须说清是私有的");
        assert!(!r.is_public());
    }

    /// ⭐ **agent 域：公共兜底** —— 自己没写就退到公共那份。
    ///
    /// ⚠️ 这条守的是「公共 = 谁都能用」，不是「只有根域自己能读」。
    /// 理解错了，agent 的 server 引用公共 secret 会突然读不到。
    #[test]
    fn resolve_agent域没写就退到公共() {
        let roots = fake_roots("rs-public-fallback", &["t1"]);
        write_to(&roots.secrets(), "gitea", "PUBLIC-TOKEN").unwrap();

        let r = resolve_with_roots(&roots, "gitea", &Scope::Agent("t1".into())).unwrap();
        assert_eq!(r.value, "PUBLIC-TOKEN");
        assert_eq!(r.from, Scope::Root, "要说清用的是公共那份");
        assert!(r.is_public());
    }

    /// ⭐⭐ **根域绝不往下看** —— 子域有也不给。
    ///
    /// 这是单向可见的核心判据。给它看了，就等于**把私人 token 广播给所有 agent**。
    #[test]
    fn resolve_根域看不见子域() {
        let roots = fake_roots("rs-root-cannot-see", &["t1"]);
        write_to(&roots.profile("t1").join("secrets"), "t1only", "T1-SECRET").unwrap();

        let err = resolve_with_roots(&roots, "t1only", &Scope::Root).unwrap_err();
        assert!(
            matches!(err, SecretError::WrongScope { .. }),
            "根域读私有的必须是 WrongScope，不是读到了：{err:?}"
        );
    }

    /// ⭐⭐ **B3：根域引用子域 secret ⇒ 报错要说清「在哪有」且「别复制」**
    ///
    /// ## 为什么这条最有价值
    ///
    /// 旧报错（实测）：`请写入 ~/.legion/secrets/t1only 后重试`
    /// —— 照做就是**把 t1 的私有 token 复制到公共根域**，
    /// 它从此对所有 agent 可见，而且没人看得出来。
    ///
    /// ⇒ 新报错必须**主动拦住这个动作**。
    #[test]
    fn b3_根域引用子域secret时报错要说清在哪有且别复制() {
        let roots = fake_roots("rs-b3", &["t1", "t2"]);
        write_to(&roots.profile("t1").join("secrets"), "corp", "A").unwrap();
        write_to(&roots.profile("t2").join("secrets"), "corp", "B").unwrap();

        let err = resolve_with_roots(&roots, "corp", &Scope::Root).unwrap_err();
        let msg = err.to_string();

        // ① 要说清「本作用域没有」
        assert!(msg.contains("本作用域"), "要说清是本作用域没有：{msg}");
        // ② 要列出**在谁那儿有**（两个都要）
        assert!(msg.contains("t1"), "要说出 t1 有：{msg}");
        assert!(msg.contains("t2"), "要说出 t2 有：{msg}");
        // ③ ⭐ 最重要的一条：必须**拦住「复制到根域」这个错误动作**
        assert!(
            msg.contains("别把它复制"),
            "必须明确拦住「复制到根域」—— 照旧报错做就把私人的变成公共的了：{msg}"
        );
        // ④ 要给出正确出路
        assert!(
            msg.contains("自己") || msg.contains("install"),
            "要告诉它该怎么办：{msg}"
        );
    }

    /// ⚠️ 谁都没有 ⇒ 还是 `NotFound`（不是 `WrongScope`）。
    ///
    /// 两种错**行动建议相反**：一个叫人去写，一个叫人别写。
    /// 混了就会在「你压根没配」的时候说「别复制」，让人莫名其妙。
    #[test]
    fn resolve_谁都没有时是notfound不是wrongscope() {
        let roots = fake_roots("rs-really-missing", &["t1"]);
        let err = resolve_with_roots(&roots, "nope", &Scope::Root).unwrap_err();
        assert!(
            matches!(err, SecretError::NotFound { .. }),
            "谁都没有就是 NotFound：{err:?}"
        );
    }

    /// ⭐ **B6：`from` 能直接回答「这个 token 是谁的」** —— 不用 hash 反推。
    #[test]
    fn b6_from直接回答值是哪一层的() {
        let roots = fake_roots("rs-b6", &["t1", "t2"]);
        write_to(&roots.secrets(), "shared", "P").unwrap();
        write_to(&roots.profile("t1").join("secrets"), "only1", "A").unwrap();

        let a = resolve_with_roots(&roots, "shared", &Scope::Agent("t1".into())).unwrap();
        assert_eq!(a.from, Scope::Root);
        assert!(a.is_public());

        let b = resolve_with_roots(&roots, "only1", &Scope::Agent("t1".into())).unwrap();
        assert_eq!(b.from, Scope::Agent("t1".into()));
        // ⚠️ t2 拿不到 t1 的：它自己房间没有，公共也没有
        let c = resolve_with_roots(&roots, "only1", &Scope::Agent("t2".into())).unwrap_err();
        assert!(
            matches!(c, SecretError::WrongScope { .. }),
            "t2 找不到时该说「在 t1 那儿有」，而不是静默：{c:?}"
        );
    }

    /// ⚠️ 私有那份**是空的** ⇒ 如实报 Empty，不能静默退到公共。
    ///
    /// 退了的话症状是「我明明写了自己的 token，怎么还是用公共的」
    /// —— 而且完全没有报错。那是静默失效。
    #[test]
    fn resolve_私有那份是空的就报错不静默退公共() {
        let roots = fake_roots("rs-private-empty", &["t1"]);
        write_to(&roots.secrets(), "gitea", "PUBLIC").unwrap();
        // 造一个空文件（write_to 会拒空值，直接写盘）
        std::fs::write(roots.profile("t1").join("secrets").join("gitea"), "").unwrap();

        let err = resolve_with_roots(&roots, "gitea", &Scope::Agent("t1".into())).unwrap_err();
        assert!(
            matches!(err, SecretError::Empty { .. }),
            "自己那份是空的要如实说，不能静默退到公共：{err:?}"
        );
    }

    fn tmpdir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "legion-secrets-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn 写进读出是同一个值() {
        let d = tmpdir("roundtrip");
        let p = write_to(&d, "gitea", "abc123").unwrap();
        assert_eq!(p, d.join("gitea"));
        assert_eq!(read_from(&d, "gitea").unwrap(), "abc123");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// ⚠️ 尾部换行必须吃掉 —— 否则换行会被当 token 的一部分喂给子进程
    #[test]
    fn 尾部的换行被吃掉但不吃空格() {
        let d = tmpdir("trim");
        std::fs::write(d.join("lf"), "abc\n").unwrap();
        std::fs::write(d.join("crlf"), "abc\r\n").unwrap();
        std::fs::write(d.join("spaces"), "abc \n").unwrap();
        assert_eq!(read_from(&d, "lf").unwrap(), "abc");
        assert_eq!(read_from(&d, "crlf").unwrap(), "abc");
        assert_eq!(
            read_from(&d, "spaces").unwrap(),
            "abc ",
            "空格是用户输入的一部分，不许替人 trim"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// ⭐⭐ 权限真的是 600（不是「我调了 set_permissions」）
    #[cfg(unix)]
    #[test]
    fn 文件权限是_600() {
        use std::os::unix::fs::PermissionsExt as _;
        let d = tmpdir("mode");
        // 先放一个 644 的旧文件，验「写完会补刀」
        std::fs::write(d.join("old"), "x").unwrap();
        std::fs::set_permissions(d.join("old"), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            std::fs::metadata(d.join("old"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o644,
            "前置条件：旧文件本该是 644"
        );
        write_to(&d, "old", "y").unwrap();
        let mode = std::fs::metadata(d.join("old"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600, "旧文件覆盖后也必须是 600，实际 {mode:o}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// ⭐⭐ 路径穿越必须挡在名字校验这一层
    #[test]
    fn 名字非法被拒() {
        for bad in [
            "../evil",
            "..",
            "a/b",
            "a\\b",
            "",
            "带中文",
            "带 空格",
            "-rf",
            "a.b",
        ] {
            assert!(
                validate_name(bad).is_err(),
                "{bad:?} 应该被拒（它会变成文件名）"
            );
        }
        for ok in ["gitea", "corp_registry", "my-secret-2", "A1"] {
            assert!(validate_name(ok).is_ok(), "{ok:?} 应该被放行");
        }
    }

    /// ⚠️ 越界读要报「名字不合法」，**不是**「文件不存在」——
    /// 后者会让人以为只是没填
    #[test]
    fn 越界读报名字不合法() {
        let d = tmpdir("traversal");
        let err = read_from(&d, "../../etc/passwd").unwrap_err();
        assert!(
            matches!(err, SecretError::InvalidName { .. }),
            "实际：{err:?}"
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 文件不存在 ⇒ 报清楚「不存在 + 路径 + 怎么办」
    #[test]
    fn 文件不存在时报错清楚() {
        let d = tmpdir("missing");
        let err = read_from(&d, "nope").unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("不存在"), "{msg}");
        assert!(msg.contains("nope"), "{msg}");
        assert!(msg.contains(&d.display().to_string()), "{msg}");
        assert!(msg.contains("请在"), "要告诉人怎么办：{msg}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 空文件 = 没填，不能说成「读到了空字符串」（那会连上但认证失败）
    #[test]
    fn 空文件报空() {
        let d = tmpdir("empty");
        std::fs::write(d.join("blank"), "\n").unwrap();
        let err = read_from(&d, "blank").unwrap_err();
        assert!(matches!(err, SecretError::Empty { .. }), "实际：{err:?}");
        assert!(err.to_string().contains("空的"), "{err}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
