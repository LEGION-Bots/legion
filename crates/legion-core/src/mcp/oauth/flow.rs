//! **一次完整授权的过程编排** —— 从「要登录」到「token 落到盘上」。
//!
//! # 为什么拆成 `begin` 和 `complete` 两半
//!
//! 中间必须插进**用户**：他要看见浏览器、点同意。而这件事发生在我们进程之外。
//!
//! ```text
//! begin()   : 发现 → bind → （复用 or 注册）→ 拼 URL  ⇒ 返回一个能直接丢给浏览器的地址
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
//!
//! # ⭐ 复用上一次的 client（2026-11-29，阶段 3a-3）
//!
//! 每次授权都 DCR 一个新 client 的后果不是「多一条记录」而是**用户在
//! 授权服务器的应用列表里越堆越多**（真机实测：断开重连一次就多一条 `legion`）。
//!
//! 复用要同时满足两条（见 [`store::ClientRecord`]）：同一个 `issuer`、
//! 能把上次那个端口绑回来。任一不满足就降级成「新端口 + 重新注册」——
//! 那条路一直是正确的，只是成本高。

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::auth_url::{build, AuthRequest};
use super::discovery::{discover, AuthServer};
use super::error::OAuthError;
use super::exchange::exchange_code;
use super::http::OauthHttp;
use super::loopback::{Callback, CancelSignal, LoopbackListener};
use super::registration::dynamic_register;
use super::store::{self, ClientRecord, TokenRecord};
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
    /// RFC 7009 的撤销端点。**只从元数据读**，缺了就是 `None`。
    /// 记进 [`TokenRecord`]，好让「断开」知道去哪撤。
    revocation_endpoint: Option<String>,
    resource: String,
    dir: PathBuf,
    server_id: String,
    /// 用户点「取消」时按下去 —— 贯穿到 `wait` 的循环里（见 [`CancelSignal`]）。
    cancel: CancelSignal,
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

    /// 那个「叫停」的开关 —— 状态机拿它一份，用户点取消时按下去。
    ///
    /// ⚠️ 返回**克隆**而不是引用：状态表和等回调的线程要各持一份，
    /// 生命期不同（状态表那份活得比这条线程久）。
    pub fn cancel_signal(&self) -> CancelSignal {
        self.cancel.clone()
    }

    /// 等用户点完，然后换 token 并落盘。
    ///
    /// `cancel` 被按下去 ⇒ [`OAuthError::Cancelled`]（用户自己的动作，不是故障）。
    pub fn complete(self, timeout: Duration) -> Result<TokenRecord, OAuthError> {
        // ⚠️ 先取出 redirect_uri —— `wait` 会消费掉监听器，而换 token 时
        //    还得带上它（RFC 6749 §4.1.3 要求 `redirect_uri` 与授权请求**逐字相同**）。
        let redirect_uri = self.listener.redirect_uri().to_string();
        let cb = self.listener.wait(&self.req.state, timeout, &self.cancel)?;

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
        )
        .inspect_err(|e| {
            // ⭐ **自愈**：对方说 `invalid_client` ⇒ 我们存的那个 client_id 它不认
            // （注册记录被清理了、或者是别的 issuer 的记录）。
            //
            // 这里清掉本地记录，下次点「连接」就会**重新注册**。
            // 不清的话，用户会陷在一个永远失败的循环里，而界面上只会说
            // 「授权服务器拒绝了这个 client」——他没有任何地方能修。
            if let OAuthError::TokenRejected { error, .. } = e {
                if error == "invalid_client" {
                    let _ = store::clear_client(&self.dir, &self.server_id);
                }
            }
        })?;

        let rec = TokenRecord {
            tokens,
            token_endpoint: self.token_endpoint,
            client_id: self.req.client_id,
            resource: self.resource,
            revocation_endpoint: self.revocation_endpoint,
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
    cancel: CancelSignal,
) -> Result<PendingAuth, OAuthError> {
    let http = OauthHttp::new();

    // ⚠️ 发现链是一串网络请求（最壞能挂十几秒），每一步之间检查一次取消。
    //    不在每步内部判：那是 `http` 层的事，而它现在没有超时之外的中断机制。
    //    十几秒的尾巴可以接受 —— 比「必须等完」强。
    if cancel.is_cancelled() {
        return Err(OAuthError::Cancelled);
    }

    // ① 发现
    let server = discover(prm_url, &http)?;
    if cancel.is_cancelled() {
        return Err(OAuthError::Cancelled);
    }

    let dir = store::dir_for(roots, scope);

    // ② **先 bind** —— 端口是后面两步的输入（见模块注释那条硬约束）。
    //    这里可能复用上次的 client，所以 bind 和注册绑在一起做。
    let (listener, client_id) = obtain_client(&dir, server_id, &server, &http, &cancel)?;
    let redirect_uri = listener.redirect_uri().to_string();
    if cancel.is_cancelled() {
        // ⚠️ 这里返回后，`listener` 被 Drop —— 端口会立刻释放。
        //    这就是「取消要贯穿到底层」的意义。
        return Err(OAuthError::Cancelled);
    }

    // ③ 拼 URL（state + PKCE 在这里生成）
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
        revocation_endpoint: server.revocation_endpoint,
        resource: server.resource,
        dir,
        server_id: server_id.to_string(),
        cancel,
    })
}

/// 拿到「一个绑好端口的监听」+「一个对这个 AS 有效的 client_id」。
///
/// 两步的耦合是结构性的：`redirect_uri` 里带端口，而它必须与注册时逐字相同。
///
/// ```text
/// 读本地 client 记录
///   ├─ 有，且 issuer 一样 → 试 bind 回那个端口
///   │                        ├─ 成 → 复用 client_id（省掉 DCR）
///   │                        └─ 败 → 端口被占 ⇒ 降级
///   └─ 没有 / issuer 变了 → 降级
/// 降级：bind 随机端口 → DCR → 存 client 记录
/// ```
///
/// ## ⚠️ 读记录失败时**降级**，不报错
///
/// 记录坏了（被手改坏 / 旧格式）⇒ 重新注册一个就是了，用户不该为此跑一趟。
/// 而如果目录本身写不进去，下面 `save_client` 会当场报错 —— 那种真问题不会被吞掉。
fn obtain_client(
    dir: &Path,
    server_id: &str,
    server: &AuthServer,
    http: &OauthHttp,
    cancel: &CancelSignal,
) -> Result<(LoopbackListener, String), OAuthError> {
    if let Ok(Some(prior)) = store::load_client(dir, server_id) {
        // ⚠️ issuer 必须一样：换了一个授权服务器，这个 client_id 是**给别人的证件**，
        //    拿去用等于拿别人的身份证办事 —— 对方要么拒，要么把票签给错的人。
        if prior.issuer == server.issuer {
            if let Ok(listener) = LoopbackListener::bind_port(prior.port) {
                return Ok((listener, prior.client_id));
            }
            // 端口绑不回来（被别的进程占了）⇒ 走降级，不报错。
        }
    }

    let listener = LoopbackListener::bind()?;
    // ⚠️ 注册之前再看一眼：DCR 是在**别人服务器上**留东西的副作用，
    //    用户已经改主意了就不该留。
    if cancel.is_cancelled() {
        return Err(OAuthError::Cancelled);
    }
    let client_id = dynamic_register(server, listener.redirect_uri(), http)?;
    // ⚠️ 注册成功后**立刻**存，不等拿到票：用户这次点了「取消」，
    //    注册在 AS 那边已经发生了。现在存下来，下次才能复用。
    store::save_client(
        dir,
        server_id,
        &ClientRecord {
            client_id: client_id.clone(),
            issuer: server.issuer.clone(),
            port: listener.port(),
        },
    )?;
    Ok((listener, client_id))
}
