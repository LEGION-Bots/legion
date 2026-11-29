//! **拿授权码换 token**（RFC 6749 §4.1.3）和**刷新**（§6）。
//!
//! # ⚠️ 这是整条链上唯一一个 `application/x-www-form-urlencoded` 的请求
//!
//! 发现链（RFC 8414 / 9728）和动态注册（RFC 7591）都是 **JSON**，
//! 所以 [`OauthHttp`] 一开始只有 `get_json` / `post_json`。
//!
//! 但 token 端点按 §4.1.3 规定 body 是 **form**。拿 JSON 去发最典型的结局是
//! **400 `invalid_request`** —— 而那个文案看起来像「我们的 code 有问题」，
//! 于是人往错的方向查。⇒ 必须真的发 form。
//!
//! # `TokenSet` 里为什么要 `expires_at` 而不是文档原样的 `expires_in`
//!
//! `expires_in` 是「从现在起多少秒」，拿到手那一刻起就在过期。
//! 存这个数，下次读出来还得知道「什么时候读的」—— 那就得多存一个时间戳，
//! 且两个数之间会漂。直接存绝对时刻，判据只有一句话：`now >= expires_at`。
//!
//! # ⚠️ 失败要保住对方给的 `error` 码
//!
//! RFC 6749 §5.2 的 `error` 字段本身就是**下一步动作**（见 [`OAuthError::TokenRejected`]）。
//! 所以这里不调 `post_json`（它会把非 2xx 压成 `Http { status }`），
//! 而是走 [`OauthHttp::post_form_raw`] 拿回原文再自己判。

use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::error::OAuthError;
use super::http::OauthHttp;

/// 一次授权/刷新的产物。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TokenSet {
    pub access_token: String,
    /// ⚠️ `None` **不等于**「这个 AS 不支持刷新」—— 有些 AS 只在首次授权时给。
    /// 真正判「能不能刷新」看它有没有值，不要看 `expires_at`。
    #[serde(default)]
    pub refresh_token: Option<String>,
    /// ⚠️ 这里是从 `expires_in` **换算**出来的绝对时刻（unix 秒）。
    /// `None` = 对方没给 `expires_in`（token 可能永不过期）。
    ///
    /// 反序列化时如果对方给的是 `expires_in` 而不是 `expires_at`，
    /// 会落到 `None` —— 那是**有意的**：落盘的记录里存的是绝对时刻，
    /// 没有「相对秒数」这个字段。
    #[serde(default)]
    pub expires_at: Option<i64>,
    #[serde(default)]
    pub token_type: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
}

/// 用授权码换 token。
///
/// `resource` 是 RFC 8707 的 `resource` —— **MCP 的授权规范要求带上**
/// （否则 AS 签出的 token 在它下面所有资源上都通用，正是 RFC 8707 要治的病）。
/// 刷新时也要带，所以它不属于「一次性参数」（见 [`refresh`]）。
pub fn exchange_code(
    http: &OauthHttp,
    token_endpoint: &str,
    client_id: &str,
    code: &str,
    redirect_uri: &str,
    verifier: &str,
    resource: Option<&str>,
) -> Result<TokenSet, OAuthError> {
    let mut fields: Vec<(&str, &str)> = vec![
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect_uri),
        ("client_id", client_id),
        ("code_verifier", verifier),
    ];
    if let Some(r) = resource {
        fields.push(("resource", r));
    }
    token_request(http, token_endpoint, &fields)
}

/// 用 refresh token 换一把新的。
///
/// ⚠️ 轮转（rotation）是常态：很多 AS 每刷新一次就把旧的作废并给一个新的
/// `refresh_token`。所以调用方**必须**把返回值里的 `refresh_token` 存回去，
/// 否则第二次刷新会 `invalid_grant`。
pub fn refresh(
    http: &OauthHttp,
    token_endpoint: &str,
    client_id: &str,
    refresh_token: &str,
    resource: Option<&str>,
) -> Result<TokenSet, OAuthError> {
    let mut fields: Vec<(&str, &str)> = vec![
        ("grant_type", "refresh_token"),
        ("refresh_token", refresh_token),
        ("client_id", client_id),
    ];
    if let Some(r) = resource {
        fields.push(("resource", r));
    }
    token_request(http, token_endpoint, &fields)
}

/// 发一次 token 请求并解释结果。
fn token_request(
    http: &OauthHttp,
    endpoint: &str,
    fields: &[(&str, &str)],
) -> Result<TokenSet, OAuthError> {
    let (status, text) = http.post_form_raw(endpoint, fields)?;

    // 先试着按 JSON 解 —— 失败 body（§5.2）和成功 body 都是 JSON。
    let parsed: Option<Value> = serde_json::from_str(&text).ok();

    if !(200..300).contains(&status) {
        // ⚠️ 三个分支的顺序是有意的：先看对方有没有给 `error` 码（那是最有用的东西），
        //    没有才退到「HTTP <status>」，连 JSON 都不是才退到正文片段。
        if let Some(error) = parsed
            .as_ref()
            .and_then(|d| d.get("error"))
            .and_then(Value::as_str)
            .filter(|e| !e.is_empty())
        {
            return Err(OAuthError::TokenRejected {
                endpoint: endpoint.to_string(),
                error: error.to_string(),
                description: parsed
                    .as_ref()
                    .and_then(|d| d.get("error_description"))
                    .and_then(Value::as_str)
                    .map(str::to_string),
            });
        }
        return Err(OAuthError::Http {
            url: endpoint.to_string(),
            status,
            detail: text.chars().take(200).collect(),
        });
    }

    let doc = parsed.ok_or_else(|| OAuthError::BadDocument {
        url: endpoint.to_string(),
        detail: format!(
            "换 token 返回了 {}，但不是 JSON：{}",
            status,
            text.chars().take(200).collect::<String>()
        ),
    })?;
    tokens_from(&doc, endpoint)
}

fn tokens_from(doc: &Value, endpoint: &str) -> Result<TokenSet, OAuthError> {
    let access_token = doc
        .get("access_token")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| OAuthError::BadDocument {
            url: endpoint.to_string(),
            detail: "换到了 token 但响应里没有 `access_token`".to_string(),
        })?
        .to_string();

    // ⚠️ `expires_in` 是**相对秒数**，这里当场换成绝对时刻。
    //    换不成（不是数字）就当「对方没说」—— 不猜一个过期时间。
    let expires_at = doc
        .get("expires_in")
        .and_then(Value::as_i64)
        .map(|secs| now_unix().saturating_add(secs));

    Ok(TokenSet {
        access_token,
        refresh_token: doc
            .get("refresh_token")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
        expires_at,
        token_type: doc
            .get("token_type")
            .and_then(Value::as_str)
            .map(str::to_string),
        scope: doc
            .get("scope")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string),
    })
}

fn now_unix() -> i64 {
    // ⚠️ 系统时钟早于 1970 时退回 0 —— 那会让 `now >= expires_at` 恒真，
    //    方向是**多刷新一次**，不是「以为没过期」。安全的那一侧。
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}
