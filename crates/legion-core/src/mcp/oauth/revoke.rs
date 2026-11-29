//! **撤销授权**（RFC 7009）—— 「断开」的另一半。
//!
//! # 为什么「删掉本地那张票」不等于「断开」
//!
//! | 动作 | 我们这边 | 对方那边 |
//! |---|---|---|
//! | 删本地文件（[`super::store::clear`]） | 没有票了 | **授权还在**，应用仍挂在你账号上 |
//! | 调撤销端点（这里） | 没有票了 | 那个应用消失了 |
//!
//! 只做前一半的话，用户以为「断开了」，去 provider 的授权列表里一看，
//! `legion` 还挂在那儿 —— 而他没有任何地方能删掉它（我们连入口都没提）。
//! 这是「界面说的和实际发生的是两件事」的又一个形态。
//!
//! # 顺序：先删本地，再尽力撤销
//!
//! ```text
//! ① 删本地票（立刻生效，不依赖网络）
//! ② 去掉内存里的槽
//! ③ 试撤销（失败只影响报告，不影响「已断开」这个事实）
//! ```
//!
//! ⚠️ 反过来（先撤销、成功后删本地）的问题是：网络一慢，用户点了「断开」
//! 界面却一直停在「已连接」。断开是用户的意图，不该被别人的服务可用性绑架。
//!
//! # ⚠️ 撤销失败**不能说成成功**
//!
//! 结果是个多态的枚举（见 [`Revocation`]），三种情况分别有不同的人话：
//! 撤掉了 / 压根没法撤（对方没端点、或这张票是旧版记的）/ 试了但失败。
//! 压成一个 `bool` 的话，第三种会跟第一种长得一样。

use serde::Serialize;

use super::error::OAuthError;
use super::http::OauthHttp;

/// 撤销的结果 —— **多态**，不是一个布。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Revocation {
    /// 对方确认撤销了（RFC 7009：成功回 200，**对无效 token 也回 200**）。
    Revoked,
    /// 压根没试 —— `detail` 说清是哪种：
    ///
    /// - 对方元数据里没有 `revocation_endpoint`
    /// - 落盘记录是旧版写的（那时候我们还不存这个字段）
    /// - 本来就没有票
    ///
    /// ⚠️ 跟 [`Self::Failed`] 分开：那一种「重试可能有救」，这一种重试一万次也一样。
    NotAttempted { detail: String },
    /// 去撤了，但没成（网络 / 非 200）。`detail` 是对方说的或连接层的原话。
    Failed { detail: String },
}

/// 该拿哪个 token 去撤。
///
/// ⚠️ **优先 `refresh_token`**：它活得最久，撤它等于连带作废它派生出来的
/// access token（RFC 7009 §2.1）。只撤 access token 的话，refresh token
/// 还在，对方随时能签新的 —— 那等于没断开。
pub fn pick_token<'a>(access: &'a str, refresh: Option<&'a str>) -> (&'a str, &'static str) {
    match refresh {
        Some(r) if !r.is_empty() => (r, "refresh_token"),
        _ => (access, "access_token"),
    }
}

/// 发一次撤销请求。
///
/// `endpoint` 只能来自**授权服务器元数据**（[`super::discovery::AuthServer::revocation_endpoint`]），
/// 不在这里拼、不在这里推。
pub fn revoke(
    http: &OauthHttp,
    endpoint: &str,
    client_id: &str,
    token: &str,
    token_type_hint: &str,
) -> Revocation {
    // ⚠️ RFC 7009 §2.1 的 form 字段名是 `token` / `token_type_hint` / `client_id`，
    //    跟换 token 那套（`grant_type=authorization_code`）完全不同 —— 别照抄。
    let fields = [
        ("token", token),
        ("token_type_hint", token_type_hint),
        ("client_id", client_id),
    ];

    match http.post_form_raw(endpoint, &fields) {
        // 200 = 撤掉了（哪怕那个 token 本来是无效的，规范也要求回 200 —— 幂等）。
        Ok((200, _)) => Revocation::Revoked,
        Ok((status, body)) => Revocation::Failed {
            detail: format!("对方回了 HTTP {status}：{}", truncate(&body)),
        },
        Err(e) => Revocation::Failed {
            detail: match e {
                OAuthError::Network { detail, .. } => format!("发不出去（{detail}）"),
                OAuthError::Timeout { .. } => "对方没回话（超时）".to_string(),
                other => other.summary(),
            },
        },
    }
}

fn truncate(s: &str) -> String {
    let t = s.trim();
    if t.chars().count() <= 200 {
        return t.to_string();
    }
    let cut: String = t.chars().take(200).collect();
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::{pick_token, Revocation};

    /// **优先 refresh token** —— 这条守的是「断开之后对方还能不能签新票」。
    ///
    /// ⚠️ 负控在下面：只有 access token 时才该用它，不能因为「refresh 更重要」
    /// 就编一个空串发过去。
    #[test]
    fn 撤销优先拿_refresh_token() {
        assert_eq!(
            pick_token("access-1", Some("refresh-1")),
            ("refresh-1", "refresh_token"),
            "有 refresh_token 却拿了 access_token —— 对方还能用 refresh 签新的票，等于没断开"
        );
    }

    /// 没有 refresh token（有些 AS 只在首次授权时给）⇒ 退到 access token。
    #[test]
    fn 没有_refresh_时用_access_token() {
        assert_eq!(pick_token("access-1", None), ("access-1", "access_token"));
        // ⚠️ 空串不算「有」—— 那是对方给了个空字段，发一个空 token 去撤销
        //    只会换回一个 400，而且看起来像我们的 bug。
        assert_eq!(
            pick_token("access-1", Some("")),
            ("access-1", "access_token")
        );
    }

    /// 三种结果**不能压成同一个值**。
    ///
    /// 这条看起来像废话（枚举当然不同），但它守的是「哪天有人为了省事
    /// 把 `NotAttempted` 和 `Failed` 合并成一个 `Failed`」—— 那两句话
    /// 对用户的意义完全不同：一个「没救了」，一个「重试可能行」。
    #[test]
    fn 撤销结果三分不能合并() {
        let a = Revocation::Revoked;
        let b = Revocation::NotAttempted {
            detail: "对方没提供撤销端点".into(),
        };
        let c = Revocation::Failed {
            detail: "超时".into(),
        };
        assert_ne!(a, b);
        assert_ne!(b, c);
        assert_ne!(a, c);
    }
}
