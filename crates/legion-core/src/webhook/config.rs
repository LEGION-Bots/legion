//! webhook 的**设置**（`~/.legion/webhook.json`）。
//!
//! ## 形状（落盘 camelCase）
//!
//! ```json
//! {
//!   "enabled": true,
//!   "bind": "192.168.0.8",
//!   "port": 18990,
//!   "token": "<32 hex>",
//!   "muted": ["zg"]
//! }
//! ```
//!
//! | 字段 | 是什么 | 缺省 |
//! |---|---|---|
//! | `enabled` | 起不起 listener | `false`（**装了不等于开** —— 端口要用户自己开） |
//! | `bind` | 绑哪张网卡的 IP | `127.0.0.1`（**默认不露 LAN**） |
//! | `port` | 端口 | `18990` |
//! | `token` | 共享 token（32 hex = 128 bit） | 首次 `load_or_init` 生成 |
//! | `muted` | **静音名单**（agent id 或 `x@legion.local`） | `[]` |
//!
//! ## ⚠️ `bind` 只收 IP 字面量，不收 `0.0.0.0`
//!
//! `0.0.0.0` 是「所有网卡」—— 它会把端口摊到 docker bridge / 虚拟网卡 /
//! 各种 VPN 上，而这里只需要**一张**网卡收 Gitea 的 POST。所以：
//!
//! - 只认 IP 字面量（`std::net::IpAddr::from_str`）—— 主机名 / 带端口的串直接报错
//! - **`0.0.0.0` / `::` 被 [`WebhookConfig::validate`] 明确拒绝**
//! - 要 LAN 就在设置里填那张网卡的地址（比如 `192.168.0.8`）
//!
//! ## ⚠️ 这个文件**会**存 token（明文）
//!
//! 跟 `hotkeys.json` / `preferences.json` 同一个根（`~/.legion/`）——
//! 用户自己的机器、用户自己的目录，跟 `secrets/` 同级待遇。
//! 不写进 `preferences.json` 是刻意的：那是「行为偏好」，这是**长期凭据 + 服务配置**，
//! 混在一起会被 `write_preferences` 的整份回写覆盖掉（同一份理由见 `pref_cmds.rs`）。

use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::Path;

/// 文件名（住在 `~/.legion/` 下）。
pub const FILE_NAME: &str = "webhook.json";

/// 默认绑 loopback —— **默认不露 LAN**。要 LAN 得用户自己填那张网卡的 IP。
pub const DEFAULT_BIND: &str = "127.0.0.1";

/// 默认端口。挑它是因为不在常见服务端口里（18990 没人用）。
pub const DEFAULT_PORT: u16 = 18990;

/// token 的 hex 字符数 —— **32 个 = 128 bit**。
///
/// ⚠️ 跟 local_server 的 16 hex（64 bit，per-launch）**不是同一个规格**：
/// 那个只挡浏览器盲扫、每次启动就换；这个要长期写在 Gitea 配置里，
/// 而且它背后的能力是「往 inbox 塞任意文本」。
pub const TOKEN_HEX_LEN: usize = 32;

/// 生成一个 token（32 hex = 128 bit）。
pub fn new_token() -> String {
    format!("{:032x}", rand::random::<u128>())
}

/// webhook 设置（整份读写）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WebhookConfig {
    pub enabled: bool,
    pub bind: String,
    pub port: u16,
    pub token: String,
    /// 静音名单：命中的收件人被跳过（不投），并在响应里回报 `reason: "muted"`。
    ///
    /// 元素可以是 agent id（`zg`）也可以是完整地址（`zg@legion.local`）——
    /// 比较前都走 [`normalize_target`] 归一。留空 = 谁都不静音。
    pub muted: Vec<String>,
}

impl Default for WebhookConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            bind: DEFAULT_BIND.to_string(),
            port: DEFAULT_PORT,
            token: String::new(),
            muted: Vec::new(),
        }
    }
}

impl WebhookConfig {
    /// 落盘前 / 启用前的校验。返回第一条问题，不一次报十条。
    pub fn validate(&self) -> Result<(), String> {
        let ip: IpAddr = self.bind.trim().parse().map_err(|_| {
            format!(
                "监听地址 `{}` 不是合法 IP（填 `192.168.0.8` 这种，不要带端口、不要写主机名）",
                self.bind
            )
        })?;
        // ⚠️ 这一条是**故意**的：0.0.0.0 会把端口摊到所有网卡上（docker bridge / VPN 也算）。
        //    这里只需要一张网卡收，就要说清是哪张。
        if ip.is_unspecified() {
            return Err(
                "监听地址不能是 `0.0.0.0` / `::` —— 那是所有网卡。填你这台机局域网那张网卡的 IP（比如 `192.168.0.8`）。"
                    .to_string(),
            );
        }
        if self.port == 0 {
            return Err("端口不能是 0".to_string());
        }
        if self.token.len() < 16 {
            return Err(format!(
                "token 太短（现在 {} 个字符，至少要 16）—— 在设置里点「轮换」生成一个",
                self.token.len()
            ));
        }
        Ok(())
    }

    /// 这个地址是不是 loopback（给界面提示「现在只有本机能调」用）。
    pub fn is_loopback_bind(&self) -> bool {
        self.bind
            .trim()
            .parse::<IpAddr>()
            .map(|ip| ip.is_loopback())
            .unwrap_or(false)
    }

    /// 静音名单 → 归一后的集合（比较口径）。
    ///
    /// ⚠️ 名单里认不出来的条目**忽略**（不拦人）：那是「写错了一格」，
    /// 不是「静音所有人」。但要留痕 —— 见 `unparsed_muted`。
    pub fn muted_keys(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .muted
            .iter()
            .filter_map(|m| normalize_target(m).ok())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// 名单里**认不出来**的条目（界面/日志用：告诉用户哪一格写错没生效）。
    pub fn unparsed_muted(&self) -> Vec<String> {
        self.muted
            .iter()
            .filter(|m| normalize_target(m).is_err())
            .cloned()
            .collect()
    }
}

/// 归一一个收件地址 → `local@legion.local`（小写）。
///
/// 规则：
/// - 只写 agent id（`zg`）⇒ 补 `@legion.local`
/// - 大小写归一（跟 `Address::key()` 同一口径）
/// - 域只收 `legion.local`（别的域由邮件 adapter 管，webhook 这条路送不了）
pub fn normalize_target(raw: &str) -> Result<String, String> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return Err("空地址".to_string());
    }
    let addr = if s.contains('@') {
        s
    } else {
        format!("{s}@{LEGION_DOMAIN}")
    };
    let Some((local, domain)) = addr.split_once('@') else {
        return Err(format!("`{raw}` 不是一个地址"));
    };
    if local.is_empty() || domain.contains('@') {
        return Err(format!(
            "`{raw}` 不是一个地址（要 `名字@legion.local` 或只写名字）"
        ));
    }
    if domain != LEGION_DOMAIN {
        return Err(format!(
            "`{raw}` 的域是 `{domain}` —— webhook 只往 `{LEGION_DOMAIN}` 投信"
        ));
    }
    if addr.chars().any(|c| c.is_whitespace()) {
        return Err(format!("`{raw}` 里有空白字符"));
    }
    Ok(addr)
}

/// `legion.local` 的字面量。
///
/// ⚠️ 跟 `legion_mail::address::Channel::LEGION_DOMAIN` 是同一个值 —— 但这里的
/// 依赖方向是 **core ← mail**（core 不许认识 mail），所以只能各写一份。
/// `webhook::config::tests::legion_domain_matches_mail` 在 legion-mail 那边
/// （或者壳里的测试）钉住两边一致。
pub const LEGION_DOMAIN: &str = "legion.local";

/// 读配置。文件不在 ⇒ `Ok(None)`；坏了 ⇒ `Err`（**不当成默认值** —— 那会把
/// 用户手写的 token/静音名单整份盖掉）。
pub fn load(root: &Path) -> Result<Option<WebhookConfig>, String> {
    let p = root.join(FILE_NAME);
    let raw = match std::fs::read_to_string(&p) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读 {} 失败：{e}", p.display())),
    };
    if raw.trim().is_empty() {
        return Ok(None);
    }
    let cfg: WebhookConfig = serde_json::from_str(&raw)
        .map_err(|e| format!("{} 不是合法的 webhook 设置：{e}", p.display()))?;
    Ok(Some(cfg))
}

/// 写配置（整份覆盖）。目录不存在 ⇒ 建。
pub fn save(root: &Path, cfg: &WebhookConfig) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|e| format!("建目录 {} 失败：{e}", root.display()))?;
    let p = root.join(FILE_NAME);
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    std::fs::write(&p, format!("{json}\n")).map_err(|e| format!("写 {} 失败：{e}", p.display()))
}

/// 读一份**可用的**配置 —— 没有就造一份带新 token 的并落盘。
///
/// ⚠️ 为什么不「读不到就给默认值」而不落盘：那样每次读到的 token 都是新的
/// （或者空的 ⇒ validate 不过），设置面板永远拿不到一把稳定的钥匙。
pub fn load_or_init(root: &Path) -> Result<WebhookConfig, String> {
    match load(root)? {
        Some(mut cfg) => {
            if cfg.token.is_empty() {
                cfg.token = new_token();
                save(root, &cfg)?;
            }
            Ok(cfg)
        }
        None => {
            let cfg = WebhookConfig {
                token: new_token(),
                ..Default::default()
            };
            save(root, &cfg)?;
            Ok(cfg)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_32_hex_and_differs() {
        let a = new_token();
        let b = new_token();
        assert_eq!(a.len(), TOKEN_HEX_LEN);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn default_is_disabled_and_loopback_only() {
        let c = WebhookConfig::default();
        assert!(!c.enabled, "默认不启用 —— 装了不等于开");
        assert_eq!(c.bind, DEFAULT_BIND);
        assert!(c.is_loopback_bind());
        assert!(c.muted.is_empty());
    }

    #[test]
    fn validate_rejects_unspecified_bind() {
        for b in ["0.0.0.0", "::"] {
            let c = WebhookConfig {
                bind: b.into(),
                token: new_token(),
                ..Default::default()
            };
            let e = c.validate().unwrap_err();
            assert!(e.contains("0.0.0.0") || e.contains("所有网卡"), "{e}");
        }
    }

    #[test]
    fn validate_rejects_hostname_and_port_in_bind() {
        for b in ["localhost", "192.168.0.8:18990", ""] {
            let c = WebhookConfig {
                bind: b.into(),
                token: new_token(),
                ..Default::default()
            };
            assert!(c.validate().is_err(), "{b} 应该被拒");
        }
    }

    #[test]
    fn validate_accepts_lan_ip() {
        let c = WebhookConfig {
            bind: "192.168.0.8".into(),
            token: new_token(),
            ..Default::default()
        };
        assert!(c.validate().is_ok());
        assert!(!c.is_loopback_bind());
    }

    #[test]
    fn normalize_accepts_bare_id_and_full_address() {
        assert_eq!(normalize_target("zg").unwrap(), "zg@legion.local");
        assert_eq!(
            normalize_target("  ZG@Legion.LOCAL ").unwrap(),
            "zg@legion.local"
        );
    }

    #[test]
    fn normalize_rejects_other_domains_and_junk() {
        for bad in ["", "zg@qq.com", "a@b@legion.local", "@legion.local", "z g"] {
            assert!(normalize_target(bad).is_err(), "{bad:?} 应该被拒");
        }
    }

    #[test]
    fn muted_keys_normalize_and_skip_junk() {
        let c = WebhookConfig {
            muted: vec![
                "ZG".into(),
                "ade@legion.local".into(),
                "not an address".into(),
            ],
            ..Default::default()
        };
        assert_eq!(
            c.muted_keys(),
            vec![
                "ade@legion.local".to_string(),
                "zg@legion.local".to_string()
            ]
        );
        assert_eq!(c.unparsed_muted(), vec!["not an address".to_string()]);
    }

    #[test]
    fn load_or_init_generates_token_once_and_persists() {
        let dir = tempfile::tempdir().unwrap();
        let a = load_or_init(dir.path()).unwrap();
        assert_eq!(a.token.len(), TOKEN_HEX_LEN);
        let b = load_or_init(dir.path()).unwrap();
        assert_eq!(a.token, b.token, "第二次读到的必须是同一把钥匙");
        // 真的落盘了
        assert!(dir.path().join(FILE_NAME).exists());
    }

    #[test]
    fn load_broken_file_is_an_error_not_default() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE_NAME), "{not json").unwrap();
        assert!(load(dir.path()).is_err(), "坏文件不许当默认值");
    }

    #[test]
    fn save_then_load_roundtrips_camel_case() {
        let dir = tempfile::tempdir().unwrap();
        let c = WebhookConfig {
            enabled: true,
            bind: "192.168.0.8".into(),
            port: 19001,
            token: new_token(),
            muted: vec!["zg".into()],
        };
        save(dir.path(), &c).unwrap();
        let raw = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
        // 落盘是 camelCase（前端契约同形）
        assert!(raw.contains("\"enabled\""));
        assert!(raw.contains("\"muted\""));
        assert_eq!(load(dir.path()).unwrap().unwrap(), c);
    }
}
