//! **一次完整授权的过程编排** —— 从「要登录」到「token 落到盘上」。
//!
//! # 为什么拆成 `begin` 和 `complete` 两半
//!
//! 中间必须插进**用户**：他要看见浏览器、点同意。而这件事发生在我们进程之外。
//!
//! ```text
//! begin()   : 发现 → bind → 注册 → 拼 URL  ⇒ 返回一个能直接丢给浏览器的地址
//!            ↓（人去看、去点；这段时间我们**不能握着任何锁**）
//! complete(): 等回调 → 换 token → 落盘  ⇒ 返回落盘记录
//! ```
//!
//! 合成一个函数就只有两个选择，都不行：阻塞到用户点完（工具调用卡死 5 分钟），
//! 或者轮询（谁轮询谁要有个后台线程 + 一张全局表，那是另造一套状态机）。
//!
//! # ⚠️ 顺序是硬约束：**先 bind，再注册**
//!
//! `redirect_uri` 里带着端口，端口只有 bind 之后才知道；而注册时提交的
//! `redirect_uris` 会被授权服务器**逐字符**记住。顺序反了，注册出来的 client
//! 绑死在另一个端口上 —— 用户点完同意，浏览器跳到一个没人听的地址，
//! 界面上就是「一直在授权中」。
//!
//! ⇒ [`begin`] 里的顺序不能调：`discover` → `bind` → `register` → `build`。

use std::path::PathBuf;
use std::time::Duration;

use super::auth_url::{build, AuthRequest};
use super::discovery::discover;
use super::error::OAuthError;
use super::exchange::exchange_code;
use super::http::OauthHttp;
use super::loopback::{Callback, LoopbackListener};
use super::registration::dynamic_register;
use super::store::{self, TokenRecord};
use crate::domain::scope::Scope;
use crate::paths::Roots;

/// 等用户点完同意的上限。
///
/// ⚠️ 5 分钟不是「随便定一个」：太短会在人正读权限说明时误判超时，
/// 太长则一个关掉的标签页会让「授权中」一直挂着，用户以为程序死了。
pub const CALLBACK_TIMEOUT: Duration = Duration::from_secs(300);

/// 一次已经发起、正等回调的授权。
///
/// ⚠️ 它**持有监听端口** —— 放在变量里就意味着那个端口一直占着。
/// 这是有意的：丢掉它就等于丢掉回调地址，而授权服务器那边已经把 code
/// 发往那个端口了。
pub struct PendingAuth {
    listener: LoopbackListener,
    req: AuthRequest,
    auth_url: String,
    token_endpoint: String,
    resource: String,
    dir: PathBuf,
    server_id: String,
}

impl PendingAuth {
    /// 交给系统浏览器打开的那个地址。
    pub fn auth_url(&self) -> &str {
        &self.auth_url
    }

    /// 授权服务器会回调的地址（判据要拿它跟 `redirect_uri` 比）。
    pub fn redirect_uri(&self) -> &str {
        self.listener.redirect_uri()
    }

    /// 端口 —— 测试要靠它构造「浏览器」那一跳。
    pub fn port(&self) -> u16 {
        self.listener.port()
    }

    /// `state` —— 测试/诊断用；它也决定了哪个回调算数。
    pub fn state(&self) -> &str {
        &self.req.state
    }

    /// 等用户点完，然后换 token 并落盘。
    pub fn complete(self, timeout: Duration) -> Result<TokenRecord, OAuthError> {
        // ⚠️ 先取出 redirect_uri —— `wait` 会消费掉监听器，而换 token 时
        //    还得带上它（RFC 6749 §4.1.3 要求 `redirect_uri` 与授权请求**逐字相同**）。
        let redirect_uri = self.listener.redirect_uri().to_string();
        let cb = self.listener.wait(&self.req.state, timeout)?;

        let code = match cb {
            Callback::Code(code) => code,
            // ⚠️ 取消**不是错误码**，是用户的选择 —— 所以文案必须是「要不要再试」，
            //    而不是「出错了，报给开发者」。
            Callback::Denied { error, description } => {
                return Err(OAuthError::Denied { error, description })
            }
        };

        let http = OauthHttp::new();
        let tokens = exchange_code(
            &http,
            &self.token_endpoint,
            &self.req.client_id,
            &code,
            &redirect_uri,
            self.req.pkce.verifier(),
            Some(&self.resource),
        )?;

        let rec = TokenRecord {
            tokens,
            token_endpoint: self.token_endpoint,
            client_id: self.req.client_id,
            resource: self.resource,
        };
        store::save(&self.dir, &self.server_id, &rec)?;
        Ok(rec)
    }
}

/// 发起一次授权 —— 返回「要打开哪个地址」+ 一个等回调用句柄。
///
/// `prm_url` 是**数据**：阶段 0.5 从 `WWW-Authenticate` 的
/// `resource_metadata` 里读出来的那个地址，不是我们拼的。
///
/// ## ⚠️ 没有 `resource` 参数（2026-11-29 改的）
///
/// 上一版多一个 `resource: &str`，让调用方把「这张票是给谁的」传进来。
/// 可是调用方只有 PRM 的**地址** —— `resource` 的值在 PRM 文档里，不 GET 就不知道。
/// 于是一个必填参数变成了「存在但无法正确填写」：传什么都能编译，且都能错。
/// 现在这个值由 [`discover`] 自己从文档里读 —— 只有一个来源，没有填错的余地。
///
/// `owner` 决定 token 落哪个域（`None` = 公共）。跟 `secrets::resolve`
/// 的「私有优先、公共兜底」**方向相反** —— 那里是查找，这里是归属。
pub fn begin(
    roots: &Roots,
    scope: &Scope,
    server_id: &str,
    prm_url: &str,
) -> Result<PendingAuth, OAuthError> {
    let http = OauthHttp::new();

    // ① 发现
    let server = discover(prm_url, &http)?;

    // ② **先 bind** —— 端口是后面两步的输入（见模块注释那条硬约束）
    let listener = LoopbackListener::bind()?;
    let redirect_uri = listener.redirect_uri().to_string();

    // ③ 注册（把带端口的地址交给授权服务器记下来）
    let client_id = dynamic_register(&server, &redirect_uri, &http)?;

    // ④ 拼 URL（state + PKCE 在这里生成）
    //
    // ⚠️ `resource` 只能取 `server.resource` —— 它是 PRM 文档说的那个值。
    //    这里如果换成调用方传的、或者自己拼的，就是拿一把 audience 不对的票
    //    去撞目标 server。
    let req = AuthRequest::new(client_id, redirect_uri, Some(server.resource.clone()));
    let auth_url = build(&server, &req)?;

    let token_endpoint = server
        .token_endpoint
        .clone()
        .ok_or_else(|| OAuthError::BadDocument {
            url: server.source.url().to_string(),
            // ⚠️ 这条单独说：注册成功了、授权页也拼得出来，唯独换 token 没地方去。
            //    报成「文档不对」并把缺的字段点名，才能报给对方的作者。
            detail: "授权服务器元数据里没有 `token_endpoint` —— 能授权但换不到 token".to_string(),
        })?;

    Ok(PendingAuth {
        listener,
        req,
        auth_url,
        token_endpoint,
        resource: server.resource,
        dir: store::dir_for(roots, scope),
        server_id: server_id.to_string(),
    })
}
