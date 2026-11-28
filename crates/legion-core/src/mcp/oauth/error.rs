//! OAuth 链上的错误 —— **每一种都带「下一步该谁做什么」**。
//!
//! # 为什么不是一个 `String`
//!
//! 这条链会失败在**四个完全不同的主体**上，而它们的下一步动作互不通用：
//!
//! | 谁的问题 | 用户/agent 该做什么 |
//! |---|---|
//! | 网络 | 查地址、查网络 |
//! | 对方的文档不对（缺字段） | 这个 server 的实现有问题，报给它的作者；**别去改我们的配置** |
//! | 对方不支持我们要的（PKCE S256 / 动态注册） | 走另一条注册路（预注册），或换 server |
//! | 地址不合规（明文 http 到公网） | 不要在这个地址上授权 |
//!
//! 一句 `format!("OAuth 失败：{e}")` 会把上表压成一句 —— 那正是 #1058 阶段 0
//! 花一整单修掉的毛病（四种 401 压成一句）。
//!
//! # 一条刻意的取舍：这里没有「可恢复」语义
//!
//! 阶段 3（token 刷新）会有 `invalid_grant` 这种「凭证没了、要重新登录」的状态，
//! 那个属于**授权状态机**，不在这里。这里的每一种错误都意味着「这次授权发起失败」。

use std::fmt;

/// 发起一次授权时可能出的事。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthError {
    /// 请求发不出去（DNS / 连接 / TLS）。
    ///
    /// 跟 [`Self::Timeout`] 分开的理由同 `McpError`：一个要**查地址**，一个要**等**。
    Network { url: String, detail: String },

    /// 发得出去，对方不答。
    Timeout { url: String, detail: String },

    /// 对方答了，但不是 2xx。
    Http {
        url: String,
        status: u16,
        /// 对方 body 的**截断**片段（诊断用）。
        ///
        /// ⚠️ 只在**已经拿到完整 body** 时填。元数据文档都很小（几百字节到几 KB），
        /// 跟 `transport` 里那条「401 不读 body」不一样 —— 那里不读是因为
        /// 401 的 body 可能永不结束，而这里的失败是**读完之后**才判的。
        detail: String,
    },

    /// 拿到了 2xx，但内容不是我们要的文档。
    ///
    /// ⚠️ `detail` 必须**说清是哪个字段**（"缺 `authorization_endpoint`"），
    /// 不能只说「解析失败」—— 那是对方实现的问题，说清了才能报给它。
    BadDocument { url: String, detail: String },

    /// 授权服务器没提供 `registration_endpoint`，我们也没预注册过 client。
    ///
    /// 这条**不是缺陷**（有些 AS 就只认预注册），所以文案要给出出路：
    /// 要么手填 client_id，要么换 server。参考实现把这段文案写成
    /// "This server only signs in apps registered with it in advance"。
    NoRegistration { issuer: String },

    /// 对方明确声明了 `code_challenge_methods_supported`，但里面没有 `S256`。
    ///
    /// ⚠️ **字段缺失不算这一条**（RFC 8414 说它是 OPTIONAL）。缺失时我们照发 S256，
    /// 让对方在授权时自己报错 —— 见 [`super::pkce`] 的说明。
    UnsupportedPkce {
        issuer: String,
        offered: Vec<String>,
    },

    /// 地址不合规（[`super::is_allowed_auth_endpoint`] 拒绝）。
    DisallowedUrl { url: String, why: String },
}

impl OAuthError {
    /// 一句话说清处境 —— 同一句直接进 `NeedsAuth` 的详情、进界面。
    pub fn summary(&self) -> String {
        match self {
            Self::Network { url, .. } => format!("连不上授权服务器（{url}）"),
            Self::Timeout { url, .. } => format!("授权服务器没回话（{url}）"),
            Self::Http { url, status, .. } => format!("授权服务器返回 HTTP {status}（{url}）"),
            Self::BadDocument { url, .. } => format!("对方的文档不对（{url}）"),
            Self::NoRegistration { issuer } => {
                format!("这个授权服务器不支持动态注册（{issuer}），需要预先注册 client_id")
            }
            Self::UnsupportedPkce { issuer, .. } => {
                format!("这个授权服务器不支持 PKCE S256（{issuer}），我们不能安全地发起授权")
            }
            Self::DisallowedUrl { url, .. } => format!("拒绝在这个地址上授权（{url}）"),
        }
    }

    /// 下一步该做什么 —— 给人和给 agent 看的是同一句。
    pub fn advice(&self) -> &'static str {
        match self {
            Self::Network { .. } => "查一下这个地址通不通、这台机器能不能出网。",
            Self::Timeout { .. } => "等它恢复，或者换一个 server —— 不是配置问题。",
            Self::Http { status, .. } if *status == 404 => {
                "对方没有发布我们找的那份元数据文档 —— 它可能不是标准的 OAuth MCP server。"
            }
            Self::Http { .. } => "是对方服务端的问题，不是配置问题。稍后重试。",
            Self::BadDocument { .. } => {
                "这个 server 的 OAuth 实现不完整 —— 报给它那边，改我们这边没用。"
            }
            Self::NoRegistration { .. } => {
                "找这个 server 的文档，预先申请一个 client_id 填进来；或换一个支持动态注册的 server。"
            }
            Self::UnsupportedPkce { .. } => {
                "换一个支持 S256 的授权服务器（OAuth 2.1 要求必须支持）。"
            }
            Self::DisallowedUrl { .. } => "这个地址会把授权码发到不安全的地方，不要在它上面登录。",
        }
    }
}

impl fmt::Display for OAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.summary())
    }
}

impl std::error::Error for OAuthError {}

#[cfg(test)]
mod tests {
    use super::OAuthError;

    /// ⚠️ 这条守的是**表本身**：`advice()` 的 match 如果哪天被人改成
    /// 兜底一句「请稍后重试」，所有分支都会变成同一句话 —— 那这个类型就白分了。
    #[test]
    fn 每种错误的建议都不一样() {
        let all = [
            OAuthError::Network {
                url: "https://a".into(),
                detail: String::new(),
            },
            OAuthError::Timeout {
                url: "https://a".into(),
                detail: String::new(),
            },
            OAuthError::Http {
                url: "https://a".into(),
                status: 500,
                detail: String::new(),
            },
            OAuthError::BadDocument {
                url: "https://a".into(),
                detail: String::new(),
            },
            OAuthError::NoRegistration {
                issuer: "https://as".into(),
            },
            OAuthError::UnsupportedPkce {
                issuer: "https://as".into(),
                offered: vec!["plain".into()],
            },
            OAuthError::DisallowedUrl {
                url: "http://evil".into(),
                why: String::new(),
            },
        ];
        let mut seen = std::collections::HashSet::new();
        for e in &all {
            assert!(
                seen.insert(e.advice()),
                "两种错误给了同一条建议，类型就白分了：{e:?}"
            );
        }
    }

    /// 404 要跟其它状态码分开说 —— 它是唯一一条「对方根本不是这种 server」的。
    #[test]
    fn http_404_说对方没发布元数据() {
        let e = OAuthError::Http {
            url: "https://a/prm".into(),
            status: 404,
            detail: String::new(),
        };
        assert!(e.advice().contains("没有发布"), "{}", e.advice());
        let other = OAuthError::Http {
            url: "https://a/prm".into(),
            status: 500,
            detail: String::new(),
        };
        assert!(!other.advice().contains("没有发布"));
    }
}
