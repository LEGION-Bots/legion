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
//! # ⚠️ 为什么不放钥匙串
//!
//! 实测三条都挡路（2026-11-10）：Linux 上 `keyring` 走 Secret Service 要
//! `libdbus-1-dev`（**编译期**失败，CI 每个 job 都得装系统包）· macOS 上
//! 开发期二进制未签名（实测 `code object is not signed at all`）⇒ 每次重编译
//! 在系统眼里都是新程序，会被反复弹窗 · Windows Credential Manager 会跨 AD 漫游。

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
