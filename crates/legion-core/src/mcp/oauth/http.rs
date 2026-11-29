//! 发现链用的**小 HTTP 客户端** —— 跟工具调用那条路**故意分开**。
//!
//! # 为什么不复用 [`super::super::transport::HttpTransport`]
//!
//! 两个理由，都不是洁癖：
//!
//! 1. **超时语义不同**。那个 `HttpTransport` 的预算是「一次工具调用」（120s，
//!    实测最慢的真样本 46.5s）。发现链上取的是几百字节的元数据文档 ——
//!    拿 120s 去等它，会把「对方没这个端点」拖成两分钟的黑屏。
//! 2. **响应形态不同**。那个要处理 SSE（`text/event-stream` + `data: {...}`），
//!    因为 MCP server 可以那样回。而 OAuth 的元数据端点（RFC 8414 / RFC 9728）
//!    规定就是 JSON —— 这里按 JSON 读，读不出来就报「对方文档不对」，
//!    而不是去猜它是不是 SSE。
//!
//! # 超时的取值
//!
//! | 量 | 值 | 理由 |
//! |---|---|---|
//! | 端到端 | 10s | 元数据文档是几百字节；10s 拿不到就是拿不到了 |
//! | 建连 | 5s | 连接失败该快 —— 它和「慢」的下一步动作不同 |
//! | 解析 | 5s | 同 `transport` 的说法：卡住的解析不能跟「server 慢」混为一谈 |
//!
//! ⚠️ 三个值的**关系**照抄 `transport::with_resolver` 里那段：
//! `resolve` 必须**严格**小于 `global`（`ureq` 在多个 deadline 下取最早到期的，
//! 相等时取候选序列里的第一个 —— 那是上游实现细节，不该赌）。

use std::time::Duration;

use serde_json::Value;

use super::error::OAuthError;

/// 端到端上限（见模块注释的表）。
pub const OAUTH_HTTP_TIMEOUT: Duration = Duration::from_secs(10);
/// 建连上限。
pub const OAUTH_HTTP_CONNECT: Duration = Duration::from_secs(5);
/// DNS 解析上限。
pub const OAUTH_HTTP_RESOLVE: Duration = Duration::from_secs(2);

/// 非 2xx 时把对方 body 截多长进错误里（够诊断，不会把错误刷屏）。
const DETAIL_LIMIT: usize = 200;

/// 发现链用的 HTTP 客户端。
///
/// ⚠️ 持有一个 `ureq::Agent`，**不用 `ureq::get()` 自由函数** ——
/// 那个走 ureq 的全局默认 agent，配不了 timeout（同 `transport` 里 #812 的说明）。
pub struct OauthHttp {
    agent: ureq::Agent,
}

impl Default for OauthHttp {
    fn default() -> Self {
        Self::new()
    }
}

impl OauthHttp {
    pub fn new() -> Self {
        Self::with_timeout(OAUTH_HTTP_TIMEOUT)
    }

    /// 自定义端到端超时 —— **只给测试用**（要让「对方不答」在毫秒级复现）。
    ///
    /// 生产路径一律走 [`Self::new`]。
    pub fn with_timeout(timeout: Duration) -> Self {
        let connect = OAUTH_HTTP_CONNECT.min(timeout);
        let resolve = OAUTH_HTTP_RESOLVE.min(timeout / 2);
        let agent: ureq::Agent = ureq::Agent::with_parts(
            ureq::Agent::config_builder()
                .timeout_global(Some(timeout))
                .timeout_connect(Some(connect))
                .timeout_resolve(Some(resolve))
                // ⚠️ 跟 `transport` 同一个理由：默认 `true` 时非 2xx 变成
                //    `Error::StatusCode`，那个错误**不带 body 也不带头** ——
                //    而这里要靠 body 说「对方到底回了个啥」。
                .http_status_as_error(false)
                .build(),
            ureq::unversioned::transport::DefaultConnector::default(),
            ureq::unversioned::resolver::DefaultResolver::default(),
        );
        Self { agent }
    }

    /// `GET url` 并按 JSON 解析。
    pub fn get_json(&self, url: &str) -> Result<Value, OAuthError> {
        let mut res = self
            .agent
            .get(url)
            .header("Accept", "application/json")
            .call()
            .map_err(|e| self.classify(url, e))?;

        let status = res.status().as_u16();
        let text = res
            .body_mut()
            .read_to_string()
            .map_err(|e| self.classify(url, e))?;

        if !(200..300).contains(&status) {
            return Err(OAuthError::Http {
                url: url.to_string(),
                status,
                detail: truncate(&text),
            });
        }
        self.parse(url, &text)
    }

    /// `POST url`（JSON body）并按 JSON 解析。
    pub fn post_json(&self, url: &str, body: &Value) -> Result<Value, OAuthError> {
        let mut res = self
            .agent
            .post(url)
            .header("Content-Type", "application/json")
            .header("Accept", "application/json")
            .send(body.to_string().as_str())
            .map_err(|e| self.classify(url, e))?;

        let status = res.status().as_u16();
        let text = res
            .body_mut()
            .read_to_string()
            .map_err(|e| self.classify(url, e))?;

        if !(200..300).contains(&status) {
            return Err(OAuthError::Http {
                url: url.to_string(),
                status,
                detail: truncate(&text),
            });
        }
        self.parse(url, &text)
    }

    /// `POST url`（**form** body），把状态码和正文**原样**交回。
    ///
    /// ## ⚠️ 为什么不在这里判 2xx / 解 JSON
    ///
    /// token 端点的失败 body 里有 RFC 6749 §5.2 的 `error` 码，而**那个码就是下一步动作**：
    ///
    /// - `invalid_grant` ⇒ 这 credential 没了，**重新授权**；
    /// - `invalid_request` ⇒ 我们的参数跟它的要求不一致，查参数；
    /// - `invalid_client` ⇒ client 不被认，重新注册。
    ///
    /// 在这一层判 2xx 会把它压成一句「HTTP 400」—— 那正是阶段 0 花一整单
    /// 修掉的毛病（四种 401 压成一句）换了层皮。
    ///
    /// ## ⚠️ 这是全仓唯一一个 form 请求
    ///
    /// 发现链（RFC 8414 / 9728）和动态注册（RFC 7591）都是 JSON。
    /// token 端点按 §4.1.3 规定是 `application/x-www-form-urlencoded` ——
    /// 拿 JSON 去发最典型的结局是 400 `invalid_request`，而那个文案看起来
    /// 像「我们的 code 有问题」，于是人往完全错的方向查。
    pub fn post_form_raw(
        &self,
        url: &str,
        fields: &[(&str, &str)],
    ) -> Result<(u16, String), OAuthError> {
        let body = form_body(fields);
        let mut res = self
            .agent
            .post(url)
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("Accept", "application/json")
            .send(body.as_str())
            .map_err(|e| self.classify(url, e))?;

        let status = res.status().as_u16();
        let text = res
            .body_mut()
            .read_to_string()
            .map_err(|e| self.classify(url, e))?;
        Ok((status, text))
    }

    fn parse(&self, url: &str, text: &str) -> Result<Value, OAuthError> {
        serde_json::from_str(text).map_err(|e| OAuthError::BadDocument {
            url: url.to_string(),
            // ⚠️ 报「不是 JSON」和「是 JSON 但缺字段」要分开 ——
            //    前者是这个端点根本不是文档，后者是文档写得不全。
            detail: format!("不是合法 JSON：{e}；原文开头：{}", truncate(text)),
        })
    }

    /// 把 `ureq` 的错误分两类（照 `transport::classify` 的语义，不是照它的变体名）。
    ///
    /// ⚠️ 只认 `Timeout` 是「等太久」，**其余一切**（Io / HostNotFound /
    /// ConnectionFailed / BadUri / TLS）都是「发不出去」。这不是偷懒：
    /// `transport` 那边实测过两个真实平台都落在**我以为之外的变体**上
    /// （连没人听的端口走 `Io(ConnectionRefused)`，DNS 失败走
    /// `Io(failed to lookup …)`），而 `ureq::Error` 是 `#[non_exhaustive]`。
    fn classify(&self, url: &str, e: ureq::Error) -> OAuthError {
        match e {
            ureq::Error::Timeout(_) => OAuthError::Timeout {
                url: url.to_string(),
                detail: e.to_string(),
            },
            other => OAuthError::Network {
                url: url.to_string(),
                detail: other.to_string(),
            },
        }
    }
}

/// 把字段拼成 `application/x-www-form-urlencoded` 的 body。
///
/// ⚠️ 跟 `auth_url.rs` 里那个 `form_encode` **不是同一个东西**，别合并：
/// 那个拼的是**查询串**（空格编成 `%20`），这个拼的是 **body**
/// （空格编成 `+`）。两种编码各自都是对的，混用会在带空格的 scope 上出错。
fn form_body(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", pct_encode(k), pct_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// `application/x-www-form-urlencoded` 的百分号编码。
///
/// 保留字照该 type 的定义：字母数字 + `-_.~` 原样，空格编成 `+`，
/// 其余 `%XX`（大写十六进制）。
fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// 截断到 [`DETAIL_LIMIT`] **字节**，并保证切在字符边界上。
///
/// ⚠️ 不能直接 `&s[..200]` —— 对方 body 里有中文时会在字符中间切，
/// `&str` 的索引按字节算，切到多字节字符中间会 **panic**。
fn truncate(s: &str) -> String {
    if s.len() <= DETAIL_LIMIT {
        return s.to_string();
    }
    let mut end = DETAIL_LIMIT;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…（共 {} 字节）", &s[..end], s.len())
}

#[cfg(test)]
mod tests {
    use super::{form_body, pct_encode, truncate};

    #[test]
    fn 短的不动() {
        assert_eq!(truncate("abc"), "abc");
    }

    /// ⚠️ 这条守的是「body 的编码」而不是「查询串的编码」——
    ///    `&` / `=` / 空格不编码，body 就被拆错字段（值里的 `=` 会把后半截
    ///    变成一个不存在的字段名）。这类错在真机上表现为「AS 说参数不对」。
    #[test]
    fn form_body_把分隔符和空格都编掉() {
        assert_eq!(pct_encode("a b"), "a+b");
        assert_eq!(pct_encode("a&b=c"), "a%26b%3Dc");
        assert_eq!(pct_encode("https://x/y:1"), "https%3A%2F%2Fx%2Fy%3A1");
        assert_eq!(pct_encode("读"), "%E8%AF%BB");
        assert_eq!(
            form_body(&[("grant_type", "authorization_code")]),
            "grant_type=authorization_code"
        );
        // ⚠️ 这一条守的是**接线**，不是编码器本身。
        //    （第一版只断 `pct_encode`，于是「form_body 忘了调它」这个变异
        //      完全测不出来 —— 编码器没坏，是没人用它。）
        assert_eq!(
            form_body(&[("redirect_uri", "http://x/a?b=c&d=e f")]),
            "redirect_uri=http%3A%2F%2Fx%2Fa%3Fb%3Dc%26d%3De+f"
        );
    }

    /// ⚠️ 这条防的是 `&s[..200]` 那个写法：中文 body 会在字符中间切，直接 panic。
    #[test]
    fn 中文超长不panic_且切在字符边界() {
        let s = "汉".repeat(200); // 600 字节
        let out = truncate(&s);
        assert!(out.contains("共 600 字节"));
        // 200 字节 / 每字 3 字节 ⇒ 只能留 66 个字（198 字节），第 67 个会被切在中间。
        assert_eq!(out.matches('汉').count(), 66, "切点没落在字符边界上：{out}");
    }
}
