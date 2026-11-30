//! **一次连接期间"我手里这把 token 是谁的、还能不能用"** —— transport 用的那个句柄。
//!
//! # 为什么不能把 token 直接拼进 `transport.headers`
//!
//! `HttpTransport` 在**构造时**把 `headers` 拷进来（`transport.rs:1326`），
//! 之后每次请求照着发。手填的 token 正好适合这个模型：装的时候写死，
//! 用到它过期为止，人来改。
//!
//! OAuth 的 token 不是这样：
//!
//! | | 手填 | OAuth |
//! |---|---|---|
//! | 谁更新 | 人（改配置） | 进程（撞 401 → 刷新） |
//! | 一次连接内会不会变 | 不会 | **会** |
//!
//! ⇒ 拼进 headers 的后果是：刷新成功了，但**这条连接还在用旧 token 发请求**，
//! 于是一直 401 —— 而日志上「刷新成功」四个字会让下一个人往完全错的方向查。
//!
//! **所以 bearer 必须是请求时现读的**（[`OAuthSession::bearer`]），
//! 而刷新就地改内存里的那一份，下一条请求立刻用上新的。
//!
//! # ⚠️ 刷新只能重试**一次**
//!
//! 「401 ⇒ 刷新 ⇒ 重试」如果写成循环，一个总是 401 的 server（token 被吊销、
//! 或者它压根不认 OAuth）会变成**无限打**：每次调用都刷一次 token、再 401 一次。
//! 对授权服务器来说是一串无效刷新，对我们来说是永远不返回。
//!
//! ⇒ 判据在 `transport` 那侧：`retried` 只置一次。这里只负责「刷一次」这件事本身。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use crate::domain::mcp::{McpServerConfig, McpTransport};
use crate::domain::scope::Scope;
use crate::paths::Roots;

use super::audit;
use super::error::OAuthError;
use super::exchange::{refresh, TokenSet};
use super::http::OauthHttp;
use super::store::{self, TokenRecord};

/// 一次连接期间持有的授权状态。
pub struct OAuthSession {
    /// 活着的那份 token。`Mutex` 是因为刷新发生在**请求线程**里，
    /// 而 bearer 要在同一线程的下一次请求时读到新值（不是跨线程共享，是就地更新）。
    tokens: Mutex<TokenSet>,
    /// 刷新要用的那些不变量。
    token_endpoint: String,
    client_id: String,
    resource: String,
    /// ⚠️ 刷新写回时必须**原样带上**。
    ///
    /// 丢掉的后果不是报错，而是：票用过一次刷新之后，「断开」就再也撤销不了
    /// —— 而界面上看起来一切正常（本地票删了），对方那边的授权却一直在。
    /// 这是「同一件事两个出口」的典型形态，所以它必须穿过刷新这条路径。
    revocation_endpoint: Option<String>,
    /// 落盘位置 —— 刷新轮转之后要写回去，否则下一次启动用的还是旧 refresh token。
    dir: PathBuf,
    server_id: String,
}

impl OAuthSession {
    /// 为一个 server 装配会话 —— **没有落盘记录就返回 `None`**（它不需要 OAuth）。
    ///
    /// ## ⚠️ 文件在但读不出来时**报错**，不返回 `None`
    ///
    /// `None` 的语义是「这个 server 没配 OAuth」。把它当成「读不出来」的答案，
    /// 症状是：凭据文件被截断 ⇒ 不带 bearer ⇒ 401 ⇒ 界面说「要登录」⇒
    /// 用户去重新授权，而真相（文件坏了）一次都没被说出来。
    pub fn load(roots: &Roots, config: &McpServerConfig) -> Result<Option<Arc<Self>>, OAuthError> {
        // 只有 HTTP 传输能带 Bearer（stdio 的凭据走 env，不是这套）。
        if !matches!(config.transport, McpTransport::Http { .. }) {
            return Ok(None);
        }
        let scope = Scope::from_agent(config.owner.clone());
        let dir = store::dir_for(roots, &scope);
        let Some(rec) = store::load(&dir, &config.id)? else {
            return Ok(None);
        };
        Ok(Some(Arc::new(Self::from_record(
            rec,
            dir,
            config.id.clone(),
        ))))
    }

    fn from_record(rec: TokenRecord, dir: PathBuf, server_id: String) -> Self {
        Self {
            tokens: Mutex::new(rec.tokens),
            token_endpoint: rec.token_endpoint,
            client_id: rec.client_id,
            resource: rec.resource,
            revocation_endpoint: rec.revocation_endpoint,
            dir,
            server_id,
        }
    }

    /// 现在该发的那把 bearer（请求时现读）。
    pub fn bearer(&self) -> Option<String> {
        let t = self.tokens.lock().ok()?;
        if t.access_token.is_empty() {
            return None;
        }
        Some(t.access_token.clone())
    }

    /// 刷一次。
    ///
    /// ⚠️ 轮转后的新 `refresh_token` **必须写回内存和磁盘** ——
    /// 只改内存的话，进程重启后拿旧的那个去刷，得到 `invalid_grant`，
    /// 用户莫名其妙被踢出登录（而这次登录才刚做过）。
    pub fn refresh_now(&self) -> Result<(), OAuthError> {
        // ⚠️ 刷新**前**手里那把票 —— 审计要记它（#1237 ②），否则「刷完之后用的
        //    还是不是同一张」这件事事后没法查。
        let before = audit::mark_bearer(self.bearer().as_deref());

        // ⭐ 脱敏用的原文（只活在这个函数里，不进任何结构体、不进日志）。
        //
        // ⚠️ 为什么刷新失败也要抹：`OAuthError::BadDocument` 的 `detail` 是
        //    **对方回的 body 截 200 字符**（`exchange.rs:147`）。对方把
        //    `refresh_token` 回显在错误里是现实发生的事 —— 票会从「对方的话」
        //    这条路漏进日志，哪怕 `BearerMark` 那边已经只存指纹。
        let (secret_rt, secret_at) = {
            let t = self.tokens.lock().ok();
            match t {
                Some(t) => (
                    t.refresh_token.clone().unwrap_or_default(),
                    t.access_token.clone(),
                ),
                None => (String::new(), String::new()),
            }
        };
        let secrets: [&str; 2] = [secret_rt.as_str(), secret_at.as_str()];

        match self.refresh_inner() {
            Ok(()) => {
                audit::emit(&audit::Audit::Refreshed {
                    server: self.server_id.clone(),
                    bearer: before,
                    ok: true,
                    detail: None,
                });
                Ok(())
            }
            Err(e) => {
                audit::emit(&audit::Audit::Refreshed {
                    server: self.server_id.clone(),
                    bearer: before,
                    ok: false,
                    // ⚠️ `to_string()` 而非 `Debug`：前者是给人看的那句。
                    //    然后**必须过一遍脱敏** —— 它里面可能夹着对方回显的票。
                    detail: Some(audit::redact_secrets(&e.to_string(), &secrets)),
                });
                Err(e)
            }
        }
    }

    /// 真正刷一次（不含审计）。
    ///
    /// ⚠️ 拆出来只为了一件事：让「成功/失败两条路都落审计」有**唯一**的收口，
    /// 而不是在三个 `?` 上各打一遍（那必然漏一个）。
    fn refresh_inner(&self) -> Result<(), OAuthError> {
        let (current_rt, access) = {
            let t = self.tokens.lock().map_err(|_| OAuthError::TokenStore {
                path: self.dir.display().to_string(),
                detail: "内存里的 token 锁被毒化了".to_string(),
            })?;
            (t.refresh_token.clone(), t.access_token.clone())
        };

        let Some(rt) = current_rt else {
            return Err(OAuthError::TokenRejected {
                endpoint: self.token_endpoint.clone(),
                error: "no_refresh_token".to_string(),
                description: Some("这次授权没给 refresh_token，只能重新授权".to_string()),
            });
        };

        let http = OauthHttp::new();
        let fresh = refresh(
            &http,
            &self.token_endpoint,
            &self.client_id,
            &rt,
            Some(&self.resource),
        )?;

        // ⚠️ 有的 AS 在刷新响应里**不给** `refresh_token`（表示沿用旧的）。
        //    这时候必须把旧的留下，不能写成 `None` —— 否则下一次刷新
        //    会报 `no_refresh_token`，看起来像「这个 server 不支持刷新」。
        let mut merged = fresh;
        if merged.refresh_token.is_none() {
            merged.refresh_token = Some(rt);
        }

        {
            let mut t = self.tokens.lock().map_err(|_| OAuthError::TokenStore {
                path: self.dir.display().to_string(),
                detail: "内存里的 token 锁被毒化了".to_string(),
            })?;
            *t = merged.clone();
        }

        let rec = TokenRecord {
            tokens: merged,
            token_endpoint: self.token_endpoint.clone(),
            client_id: self.client_id.clone(),
            resource: self.resource.clone(),
            revocation_endpoint: self.revocation_endpoint.clone(),
        };
        store::save(&self.dir, &self.server_id, &rec)?;

        // ⚠️ 留着 `access` 只是为了让这里的意图显式：**旧的那把就此作废**，
        //    值本身不进日志、不进错误。
        drop(access);
        Ok(())
    }

    /// 判据用的：现在内存里那把 access token。
    pub fn access_token(&self) -> Option<String> {
        self.bearer()
    }

    /// 这个会话是给哪个 server 装的 —— 审计日志要它（#1237 ①）。
    ///
    /// ⚠️ 不做成 `pub` 字段：`server_id` 一旦可写，「这条日志说的是谁」
    /// 就有了第二个事实源。
    pub fn server_id(&self) -> &str {
        &self.server_id
    }

    /// 手里的 `client_id` —— 审计日志用它区分「复用旧 client」和「新注册了一个」。
    ///
    /// ⚠️ 跟 `server_id` 同理，只读。
    pub fn client_id(&self) -> &str {
        &self.client_id
    }
}
