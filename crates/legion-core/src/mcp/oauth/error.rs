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

    /// ⭐ 换 token / 刷新时，授权服务器**明确拒绝**了（RFC 6749 §5.2）。
    ///
    /// ## ⚠️ 为什么不能压回 [`Self::Http`]
    ///
    /// 对方给的 `error` 码本身就是下一步动作：
    ///
    /// | `error` | 真实含义 | 该做什么 |
    /// |---|---|---|
    /// | `invalid_grant` | 这把 credential 已经失效（code 用过 / refresh 被轮转 / 过期） | **重新授权** |
    /// | `invalid_request` | 我们的参数跟它的要求不一致 | 查参数，别急着重登 |
    /// | `invalid_client` | client 不被认（注册那步的问题） | 重新注册 |
    ///
    /// 压成「HTTP 400」之后，上表三行在界面上是同一句 —— 这正是阶段 0
    /// 花一整单修掉的毛病（四种 401 压成一句）换了层皮。
    TokenRejected {
        endpoint: String,
        /// 对方 `error` 字段的原文（**不改写** —— 它是判据要断的那个字符串）。
        error: String,
        description: Option<String>,
    },

    /// ⭐ 等回调等到超时。
    ///
    /// ⚠️ 跟 [`Self::Timeout`] 不是一回事：那个是「请求发出去对方不答」，
    /// 这个是「**人**那边没走完」（关了标签页 / 没点同意 / 中途去干别的了）。
    /// 两者的下一步完全不同，所以必须分开。
    CallbackTimeout { waited_secs: u64 },

    /// 本机回环端口绑不上。
    LoopbackBind { detail: String },

    /// ⭐ 用户**自己**点了不同意 / 关掉了授权页（不是故障）。
    ///
    /// ⚠️ 必须跟其它错误分开：它既不是「等太久了」，也不是「对方出错」。
    /// 文案要让人知道**这不怪他**，以及「想用就再点一次」。
    Denied {
        /// AS 给的原因（`access_denied` 之类），原样带出，不改写。
        error: String,
        description: Option<String>,
    },

    /// ⭐ 用户**自己**点了「取消」（不是故障，也不是超时）。
    ///
    /// ## 为什么必须跟 [`Self::CallbackTimeout`] 分开
    ///
    /// | | 超时 | 取消 |
    /// |---|---|---|
    /// | 谁决定的 | 机器（等了 5 分钟） | **人**（点了那个按钮） |
    /// | 界面该回到 | `Failed{Waiting}`「再点一次」 | **`Idle`「要登录」** |
    /// | 下一步 | 再点一次，这次别关标签页 | 想用再点，不想用就这样 |
    ///
    /// 压成一个的话，「我主动停的」会变成一条待处理的失败弹给别人看。
    Cancelled,

    /// token 落盘 / 读取失败（含「文件在但内容坏了」）。
    ///
    /// ⚠️ **读不出来不能退化成「没登录」** —— 那样用户会去重新授权，
    /// 而真相（文件被截断 / 权限不对 / 磁盘坏了）永远不会被说出来。
    TokenStore { path: String, detail: String },
}

impl OAuthError {
    /// 一句话说清处境 —— 同一句直接进 `NeedsAuth` 的详情、进界面。
    pub fn summary(&self) -> String {
        match self {
            Self::Network { url, .. } => format!("连不上授权服务器（{url}）"),
            Self::Timeout { url, .. } => format!("授权服务器没回话（{url}）"),
            Self::Http { url, status, .. } => format!("授权服务器返回 HTTP {status}（{url}）"),
            // ⚠️ `detail` **必须进最终文案**（2026-11-29 修）。
            //
            //
            // 它里面写的是「缺的是哪个字段」—— 那是这个错误唯一的可行动信息
            // （报给对方作者时得指名道姓）。“对方的文档不对（url）”单独一句
            // 只会让人来问我们，而我们手上也只有同一句。
            Self::BadDocument { url, detail } if !detail.is_empty() => {
                format!("对方的文档不对（{url}）：{detail}")
            }
            Self::BadDocument { url, .. } => format!("对方的文档不对（{url}）"),
            Self::NoRegistration { issuer } => {
                format!("这个授权服务器不支持动态注册（{issuer}），需要预先注册 client_id")
            }
            Self::UnsupportedPkce { issuer, .. } => {
                format!("这个授权服务器不支持 PKCE S256（{issuer}），我们不能安全地发起授权")
            }
            Self::DisallowedUrl { url, .. } => format!("拒绝在这个地址上授权（{url}）"),
            Self::TokenRejected {
                endpoint, error, ..
            } => {
                format!("授权服务器拒绝了换 token（{endpoint}）：{error}")
            }
            Self::CallbackTimeout { waited_secs } => {
                format!("等了 {waited_secs} 秒，浏览器那一步没走完")
            }
            Self::LoopbackBind { detail } => format!("本机回环端口监听不上（{detail}）"),
            Self::TokenStore { path, .. } => format!("token 存不下来 / 读不出来（{path}）"),
            Self::Denied { error, description } => match description {
                Some(d) => format!("授权没有完成（{error}：{d}）"),
                None => format!("授权没有完成（{error}）"),
            },
            Self::Cancelled => "授权已取消（你点了「取消」）".to_string(),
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
            Self::TokenRejected { error, .. } if error == "invalid_grant" => {
                "这把授权已经失效了 —— 重新连接一次（点「连接」走完整授权）。"
            }
            Self::TokenRejected { .. } => {
                "授权服务器说我们发的参数不对 —— 看它的 error_description，别急着重登。"
            }
            Self::CallbackTimeout { .. } => {
                "浏览器那一步没走完 —— 重新点「连接」，这次别中途关掉那个标签页。"
            }
            Self::LoopbackBind { .. } => {
                "本机没能监听回环端口 —— 看有没有程序占满端口、或安全软件拦了本地监听。"
            }
            Self::TokenStore { .. } => {
                "token 文件读不出来 —— 删掉它重新授权一次；反复出现就是磁盘或权限的问题。"
            }
            Self::Denied { .. } => {
                "这一步需要你本人在浏览器里同意 —— 想用这个 server 就再点一次「连接」。"
            }
            Self::Cancelled => {
                "你主动停的，没有出错 —— 想连的时候再点一次「连接」就行。"
            }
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
            OAuthError::TokenRejected {
                endpoint: "https://as/token".into(),
                error: "invalid_grant".into(),
                description: None,
            },
            OAuthError::TokenRejected {
                endpoint: "https://as/token".into(),
                error: "invalid_request".into(),
                description: None,
            },
            OAuthError::CallbackTimeout { waited_secs: 300 },
            OAuthError::LoopbackBind {
                detail: String::new(),
            },
            OAuthError::TokenStore {
                path: "/x".into(),
                detail: String::new(),
            },
            OAuthError::Denied {
                error: "access_denied".into(),
                description: None,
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
