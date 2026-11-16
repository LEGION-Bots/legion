//! **登录四条 IPC 的 Rust 侧**（issue #594）。
//!
//! 契约在前端 `lib/ipc/contract.ts`（PR #587 合入）—— 本文件是它的另一半。
//! 形状、错误码、三条红线都由契约定，这里只负责
//! **收参数 → 叫 `DgcAccount` → 把 `DgcError` 显式翻译成 `AuthFailureReason`**。
//!
//! ## ⚠️ 为什么不复用启动时那个 `Arc<dyn CredentialSource>`
//!
//! `DgcAccount` 构造后**不持有任何 token**（每次从 session 文件读、现刷，见其类型注释），
//! 所以临时 `from_env()` 构造一个实例，跟启动时装配的那个**共享同一个
//! `~/.legion/session.toml`** —— 磁盘是唯一事实源，两个实例不可能不一致。
//!
//! 做成「全局单例」要付两笔代价：
//!
//! ① 「当前登录是谁」会有两个事实源（内存里的 + 文件里的）；
//! ② release 的 `agent_cmds::build_credential_source` 在**未登录时构造失败**
//!    （issue #486 要的那个保证），于是「登录命令靠它拿实例」变成死锁 ——
//!    没登录就永远登录不了。
//!
//! ## ⚠️ 三条发网络的必须 `spawn_blocking`
//!
//! `request_code` / `login` / `logout` 都是**同步 `ureq`**，一次阻塞 2-5 秒。
//! 写成普通 `fn` ⇒ 用户点「发送验证码」那一刻**整个界面冻住**
//! （模板与判据见 `agent_cmds::agent_prewarm` 的文档）。
//!
//! `auth_state` 是例外：只读一个小文件、不发网络 ⇒ 普通 `fn`。

use serde::Serialize;

use legion_ides::dgc_account::{DgcAccount, DgcError};

// ─────────────────────────────────────────────────────────────
// 传输形状 —— 对齐 `contract.ts` 的 `AuthResult` / `AuthFailureReason`
// ─────────────────────────────────────────────────────────────

/// 失败原因 —— **给代码 switch 的，不是文案**。
///
/// ⚠️ 只加变体，别改已有名字：前端是联合类型（`switch` 穷举检查），
/// 改名等于让别处的 `case` 静默失效。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthFailureReason {
    /// 验证码错 ← HTTP 422
    BadCode,
    /// 发太频 ← HTTP 429
    RateLimited,
    /// 登录态失效 ← 401/403（需要重新登录）
    SessionExpired,
    /// 网络不通
    Network,
    /// 没登录（没有 session 文件）
    NotSignedIn,
    /// 我们没配好（`DGC_BASE_URL` 缺失）—— **不该让用户看见原始文本**
    Misconfigured,
    /// 说不清
    Unknown,
}

/// `{ ok: true }` —— 成功**没有别的字段**。
#[derive(Debug, Clone, Serialize)]
pub struct AuthOk {
    ok: bool,
}

/// `{ ok: false, reason, message }`
#[derive(Debug, Clone, Serialize)]
pub struct AuthFail {
    ok: bool,
    reason: AuthFailureReason,
    message: String,
}

/// ⭐ 登录类命令的统一返回（`contract.ts::AuthResult`）。
///
/// ## ⚠️ 为什么返回值而不是 `Err(String)`
///
/// Tauri 把 `Err(String)` 转成 **Promise reject**，前端只能拿到**一个字符串** ——
/// `reason` 和 `message` 揉成一团，代码只能去**匹配文案**。那不是契约。
///
/// `untagged` 让成功就是 `{"ok":true}`（不多带空字段），
/// 失败就是 `{"ok":false,"reason":…,"message":…}`。
#[derive(Debug, Clone, Serialize)]
#[serde(untagged)]
pub enum AuthResult {
    Ok(AuthOk),
    Fail(AuthFail),
}

fn ok() -> AuthResult {
    AuthResult::Ok(AuthOk { ok: true })
}

fn fail(reason: AuthFailureReason, message: impl Into<String>) -> AuthResult {
    AuthResult::Fail(AuthFail {
        ok: false,
        reason,
        message: message.into(),
    })
}

/// 错误发生在哪个调用点。
///
/// ## ⚠️ 为什么必须带上下文：**同一个 401，在不同接口含义不同**
///
/// `expect_ok` 把 401/403 一律翻成 `DgcError::Unauthorized`（一个错误类型），
/// 但它在不同接口上指的不是同一件事：
///
/// | 调用点 | 401 的真实含义 |
/// |---|---|
/// | `POST /v1/auth/login` | **验证码错或已过期**（实测，见 [`reason_of`]） |
/// | `POST /v1/auth/refresh` | 登录态失效，要重新登录 |
/// | `GET /v1/me` 等带 token 的 | 同上 |
///
/// ⇒ 只按错误类型一刀切，就会把「验证码输错了」报成「登录态已失效」，
/// 前端据此把用户踢回登录页 —— 而他本来就在登录页，真正该做的是**标红输入框**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    RequestCode,
    Login,
    Logout,
}

/// `DgcError → AuthFailureReason`。
///
/// ⚠️ 只按**状态码 + 调用点**分，不按 `body` 里的文案分：文案会变，状态码是协议。
///
/// ## ⚠️⚠️ 与契约表的一处**实测差异**（#587 的表里没有这一条）
///
/// 契约写的是 `Status{422} → bad_code`。**实测（dev server）不是 422**：
///
/// ```text
/// POST /v1/auth/login  {"identifier":"…","code":"000000"}
/// → 401  {"detail":"验证码无效或已过期"}
/// ```
///
/// 而 `dgc_account::expect_ok` 把 401/403 一律翻成 `Unauthorized`
/// ⇒ 照契约表实现的话，**`bad_code` 永远触发不到**，用户输错验证码会看到
/// 「登录态已失效」。所以这里对**登录接口的 401** 兜成 `BadCode`。
///
/// 两个分支都留着（422 也映射成 `BadCode`）：上游哪天把语义改回 422，
/// 这里不用跟着改；改回 422 之后这条 401 分支就成了死代码，无害。
fn reason_of(ctx: Context, e: &DgcError) -> AuthFailureReason {
    use AuthFailureReason as R;
    match e {
        // ⚠️ 顺序要紧：先判上下文，再判通用码
        DgcError::Unauthorized(_) if ctx == Context::Login => R::BadCode,
        DgcError::Status { code: 422, .. } => R::BadCode,
        DgcError::Status { code: 429, .. } => R::RateLimited,
        // 发码接口不带 token ⇒ 它的 401 不是「登录态」问题，说不清就归 unknown
        DgcError::Unauthorized(_) if ctx == Context::RequestCode => R::Unknown,
        DgcError::Unauthorized(_) => R::SessionExpired,
        DgcError::Net(_) => R::Network,
        DgcError::NotLoggedIn => R::NotSignedIn,
        DgcError::NoBaseUrl => R::Misconfigured,
        // `BadResponse` / `Session` / 其它状态码 —— 都不该由用户处置
        _ => R::Unknown,
    }
}

/// 把底层错误翻成 `AuthResult`。
///
/// ⚠️ `message` **带技术原文**（`DgcError` 的 `Display` 里已经有状态码和
/// 服务端原话，排查全靠它）；给人看的友好文案由前端按 `reason` 翻译
/// （契约里明写 `misconfigured` 要显示成「服务暂时不可用」而不是
/// 让用户对着 `DGC_BASE_URL` 这串英文发呆）。
fn failure(ctx: Context, e: DgcError) -> AuthResult {
    let reason = reason_of(ctx, &e);
    eprintln!("[auth] {reason:?} ← {e}");
    fail(reason, e.to_string())
}

/// 渠道校验 —— **支持列表只在这一处**（别在命令里另写一遍 `== "email"`）。
///
/// 返回 `Some(失败结果)` = 这个渠道不支持，命令该原样返回它。
///
/// ## ⚠️ 不支持的渠道用 `unknown` **而不是** `bad_code`
///
/// `bad_code` 的语义是「验证码错了」⇒ 前端会标红输入框、让用户重输。
/// 手机号渠道根本没开，用户重输一百遍也不会对 —— 那是把人引到错的方向。
fn reject_unsupported_channel(channel: &str) -> Option<AuthResult> {
    if channel == "email" {
        return None;
    }
    Some(fail(
        AuthFailureReason::Unknown,
        format!("暂不支持的登录方式：{channel}（目前只有邮箱验证码）"),
    ))
}

/// 登录态变了之后的收尾 —— **一处定义，登录和登出共用**。
///
/// ## ⚠️ 为什么必须是函数而不是「记得调一下」
///
/// 账户信息有 15 秒缓存（`legion_core::domain::account`）。登录完不清缓存，
/// 侧栏会继续显示**登录前**那一份（未登录 / 上一个账号的余额），
/// 用户看到的是「登录了但没生效」—— 这是一种**数字是真的、只是旧的**的假数据，
/// 最容易引发客诉。
///
/// 抽成函数是为了**能被测试看见**：`登录态变化之后缓存必须作废` 那条测试
/// 直接调它。删掉里面的 `invalidate_cache()` ⇒ 那条测试红。
///
/// ⚠️ 诚实说清楚这条测试的边界：它守的是**这个函数真的清了缓存**；
/// 「`auth_login` 里有没有调它」不在测试范围内（登录要发真网络）。
/// 那一环靠代码走查 + 真机，已记在 issue #594 的未验证项里。
fn after_auth_state_changed() {
    legion_core::domain::account::invalidate_cache();
}

/// 把同步 `ureq` 挪到线程池 —— **缩在一处**，免得四条命令各写一遍。
async fn blocking<F>(f: F) -> AuthResult
where
    F: FnOnce() -> AuthResult + Send + 'static,
{
    match tauri::async_runtime::spawn_blocking(f).await {
        Ok(r) => r,
        // 线程 panic 了 —— 不是登录流程能处置的事，但也不能让前端一直等
        Err(e) => fail(AuthFailureReason::Unknown, format!("内部线程异常：{e}")),
    }
}

// ─────────────────────────────────────────────────────────────
// 四条命令
// ─────────────────────────────────────────────────────────────

/// `authState` 的返回（`contract.ts` 里字段是 **camelCase**）。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthState {
    /// 有没有 session —— `identifier` 非空即为真（一处判据，不写两个）
    pub signed_in: bool,
    /// 登录标识（邮箱）。未登录 ⇒ `None`（**不用空串冒充「没有」**）
    pub identifier: Option<String>,
}

/// ⭐ 读登录态（只读 `~/.legion/session.toml`，**不发网络、不阻塞**）。
///
/// ## ⚠️ `from_env()` 失败为什么报「未登录」而不是报错
///
/// 没配 `DGC_BASE_URL` ⇒ 就算文件里躺着一把 refresh_token 也刷不出 access_token，
/// 报「已登录」只会把用户和排障的人**引到错的方向**（去查余额、去查网络）。
/// 所以这里 `signed_in: false`，并打一行日志把真实原因说出来 ——
/// 契约里 `authState` 没有失败通道，这是唯一诚实的选择。
#[tauri::command]
pub fn auth_state() -> AuthState {
    let dgc = match DgcAccount::from_env() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("[auth] 读登录态：构造 DgcAccount 失败（视为未登录）—— {e}");
            return AuthState {
                signed_in: false,
                identifier: None,
            };
        }
    };

    let identifier = dgc.signed_in_as();
    AuthState {
        signed_in: identifier.is_some(),
        identifier,
    }
}

/// ⭐ 发验证码（**阻塞 2-5 秒**，真发邮件）。
///
/// ## ⚠️ `channel` 只支持 `email`
///
/// 后端 `DgcAccount::request_code` 的路径和渠道都写死 `email`（短信要等 ten 那边
/// 出接口）。别的渠道返回 `unknown` **而不是** `bad_code` ——
/// 后者会让用户以为自己输错了号码，去反复改一个根本没问题的东西。
#[tauri::command]
pub async fn auth_request_code(channel: String, target: String) -> AuthResult {
    blocking(move || {
        if let Some(r) = reject_unsupported_channel(&channel) {
            return r;
        }
        let dgc = match DgcAccount::from_env() {
            Ok(d) => d,
            Err(e) => return failure(Context::RequestCode, e),
        };
        match dgc.request_code(&target) {
            Ok(()) => ok(),
            Err(e) => failure(Context::RequestCode, e),
        }
    })
    .await
}

/// ⭐ 登录（**阻塞 2-5 秒**）。首次登录会在服务端自动建号。
///
/// ⚠️ 成功后必须 [`invalidate_cache`] —— 账户信息有缓存，
/// 不清的话侧栏会继续显示「未登录」的旧值，用户以为没登进去。
#[tauri::command]
pub async fn auth_login(identifier: String, code: String) -> AuthResult {
    blocking(move || {
        let dgc = match DgcAccount::from_env() {
            Ok(d) => d,
            Err(e) => return failure(Context::Login, e),
        };
        match dgc.login(&identifier, &code) {
            Ok(()) => {
                after_auth_state_changed();
                ok()
            }
            // ⚠️ 这里的 401 是「验证码错」——上下文是唯一能分辨它的东西
            Err(e) => failure(Context::Login, e),
        }
    })
    .await
}

/// ⭐ 退出登录（**阻塞**：先让服务端作废 refresh_token，成功才删本地）。
///
/// ## ⚠️ 网络失败时本地 session **保留** —— 这不是 bug
///
/// 见 `DgcAccount::logout` 的注释：留一把「已知作废的钥匙」，
/// 比留一把「不知道自己还活着的钥匙」安全。
/// ⇒ 前端拿到 `ok:false` 时**不要**把界面切成「已退出」（契约里也写了）。
#[tauri::command]
pub async fn auth_logout() -> AuthResult {
    blocking(move || {
        let dgc = match DgcAccount::from_env() {
            Ok(d) => d,
            Err(e) => return failure(Context::Logout, e),
        };
        match dgc.logout() {
            Ok(()) => {
                after_auth_state_changed();
                ok()
            }
            Err(e) => failure(Context::Logout, e),
        }
    })
    .await
}

// ─────────────────────────────────────────────────────────────
// 测试
// ─────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    use legion_core::domain::account::{self, AccountSource};
    use legion_core::AccountInfo;

    /// 串行锁 —— [`account::install_source`] 是**进程级单例**，
    /// 两条测试同时改它会互相踩（`legion-core` 的测试也这么做）。
    static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 数自己被问了几次的假数据源。
    struct CountingSource(AtomicUsize);

    impl AccountSource for CountingSource {
        fn fetch(&self) -> AccountInfo {
            self.0.fetch_add(1, Ordering::SeqCst);
            AccountInfo::signed_out()
        }
    }

    /// ⭐ **登录态变了之后，账户缓存必须作废**。
    ///
    /// 判据：不清缓存 ⇒ 侧栏显示登录前那一份（未登录 / 上一个账号的余额），
    /// 用户看到「登录了但没生效」。数字是真的，只是旧的 —— 最难被当成 bug 报的那种。
    ///
    /// ⚠️ 负向验证过：注释掉 [`after_auth_state_changed`] 里的
    /// `invalidate_cache()` ⇒ 这条红（计数停在 1）。
    #[test]
    fn 登录态变化之后缓存必须作废() {
        let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        account::clear_source();

        let src = Arc::new(CountingSource(AtomicUsize::new(0)));
        account::install_source(Arc::clone(&src) as Arc<dyn AccountSource>);

        // 缓存期内的两次读只该问一次数据源
        account::current();
        account::current();
        assert_eq!(
            src.0.load(Ordering::SeqCst),
            1,
            "缓存没生效 —— 界面刷新会打爆上游"
        );

        after_auth_state_changed();
        account::current();
        assert_eq!(
            src.0.load(Ordering::SeqCst),
            2,
            "登录/登出之后必须重新读 —— 否则侧栏显示登录前那份余额"
        );

        account::clear_source();
    }

    /// ⭐ **真机端到端**（`#[ignore]`，**不进 CI** —— CI 里没有 dev server）。
    ///
    /// 它验的是「用户真正会走的那条路」：发码 → 登录 → 读状态 → session 落盘 → 登出。
    /// 单测验不了这一段：`auth_login` 要发真网络，假传输替不进 `from_env()`。
    ///
    /// ## 怎么跑（2026-11-16 实测通过）
    ///
    /// ```bash
    /// # ① 先让服务端发一条验证码（10 分钟内有效）
    /// curl -s -X POST http://127.0.0.1:8100/v1/auth/email/code \
    ///      -H 'Content-Type: application/json' \
    ///      -d '{"channel":"email","target":"cet-e2e@example.com"}'
    ///
    /// # ② 从库里反查明文（6 位数字 + pepper 的 sha256 穷举；dev 的 console 通道
    /// #    不写日志，这是唯一能拿到码的路，见 digitego-cloud 的 verification_code.py）
    ///
    /// ## ⚠️ 验证码是**一次性**的
    ///
    /// 每次重跑都要重新发码 + 重新反查。拿旧码跑会看到
    /// `bad_code`（服务端说「验证码无效或已过期」）——
    /// **那不是代码坏，是夹具过期了**（2026-11-16 亲自踩过一次，白查了半天）。
    ///
    /// # ③ 跑（LEGION_HOME 必须隔离 —— 不许写用户真实的 session.toml）
    /// LEGION_HOME=/tmp/legion-e2e DGC_BASE_URL=http://127.0.0.1:8100 \
    ///   CET_E2E_IDENTIFIER=cet-e2e@example.com CET_E2E_CODE=<码> \
    ///   cargo test -p legion-webui e2e -- --ignored --nocapture
    /// ```
    #[test]
    #[ignore = "真机：需要 digitego-cloud dev server + 预先发码反查出的验证码"]
    fn e2e_真机_登录读状态登出() {
        let identifier = std::env::var("CET_E2E_IDENTIFIER")
            .expect("缺 CET_E2E_IDENTIFIER（跑法见本测试的文档注释）");
        let code = std::env::var("CET_E2E_CODE").expect("缺 CET_E2E_CODE");

        // 前置：没配地址的话下面全是在测「配错了会怎样」，没意义
        let dgc = DgcAccount::from_env().expect("DGC_BASE_URL 没配 —— 这条测试需要真 dev server");
        let session_path = dgc.session_path().to_path_buf();
        eprintln!("session 文件：{}", session_path.display());

        // ① 初始状态：未登录（⚠️ 前置隔离目录是干净的）
        assert!(
            !auth_state().signed_in,
            "起始就该是未登录 —— 若这条挂了，先确认 LEGION_HOME 是不是新目录"
        );

        // ①.5 **先用一个错码**：必须是 `bad_code`，不能是 `session_expired`
        //
        // 这一段是真机回归守护 —— 契约表里没有「登录接口 401 是验证码错」这条，
        // 只有真服务会把它暴露出来（见 `登录接口的_401_是验证码错不是登录态失效`）。
        let wrong = tauri::async_runtime::block_on(auth_login(identifier.clone(), "000000".into()));
        match &wrong {
            AuthResult::Fail(f) => assert_eq!(
                f.reason,
                AuthFailureReason::BadCode,
                "错码必须报 bad_code（用户该改输入框），实际：{:?}",
                f.reason
            ),
            AuthResult::Ok(_) => panic!("错码居然登录成功了？"),
        }
        assert!(!auth_state().signed_in, "错码不该留下登录态");
        assert!(!session_path.exists(), "错码不该写 session 文件");

        // ② 登录
        let r = tauri::async_runtime::block_on(auth_login(identifier.clone(), code));
        assert!(matches!(r, AuthResult::Ok(_)), "登录失败：{r:?}");

        // ③ 读回登录态（走的是「读文件」那条路，不是内存）
        let st = auth_state();
        assert!(
            st.signed_in,
            "登录成功但 authState 说没登录 —— session 没落盘？"
        );
        assert_eq!(st.identifier.as_deref(), Some(identifier.as_str()));

        // ④ 磁盘是唯一事实源：session.toml 真的在
        assert!(
            session_path.exists(),
            "session 文件没写：{}",
            session_path.display()
        );

        // ⑤ 登出 ⇒ 文件被删、状态回落
        let r = tauri::async_runtime::block_on(auth_logout());
        assert!(matches!(r, AuthResult::Ok(_)), "登出失败：{r:?}");
        assert!(!auth_state().signed_in, "登出后 authState 还说已登录");
        assert!(!session_path.exists(), "登出后 session 文件还在");
    }

    /// ⭐ **`phone` 渠道返回 `unknown`，绝不返回 `bad_code`**（契约 §③）。
    ///
    /// 判据：`bad_code` 会让前端标红输入框、提示「验证码不对」，
    /// 而手机号渠道压根没开 —— 用户会去改一个没问题的号码。
    ///
    /// ⚠️ 负向验证过：把它改成 `BadCode`，最后那段断言会红。
    #[test]
    fn 不支持的渠道是_unknown_不是_bad_code() {
        assert!(
            reject_unsupported_channel("email").is_none(),
            "email 必须放行"
        );

        for ch in ["phone", "wechat", ""] {
            let r = reject_unsupported_channel(ch).unwrap_or_else(|| panic!("{ch} 不该被放行"));
            let v = serde_json::to_value(r).unwrap();
            assert_eq!(v["ok"], serde_json::json!(false));
            assert_eq!(
                v["reason"],
                serde_json::json!("unknown"),
                "{ch} 的原因必须是 unknown —— bad_code 会骗用户去改号码"
            );
        }
    }

    /// 契约里那张映射表 —— 逐条钉住。
    ///
    /// ⚠️ 负向验证过：把 `422` 改成 `Unknown`，这条会红。
    #[test]
    fn 错误映射表跟契约一致() {
        let cases = [
            (
                DgcError::Status {
                    code: 422,
                    body: String::new(),
                },
                AuthFailureReason::BadCode,
            ),
            (
                DgcError::Status {
                    code: 429,
                    body: String::new(),
                },
                AuthFailureReason::RateLimited,
            ),
            (
                DgcError::Unauthorized(String::new()),
                AuthFailureReason::SessionExpired,
            ),
            (DgcError::Net(String::new()), AuthFailureReason::Network),
            (DgcError::NotLoggedIn, AuthFailureReason::NotSignedIn),
            (DgcError::NoBaseUrl, AuthFailureReason::Misconfigured),
            // ⚠️ 500 不是「服务器忙，等一下」—— 用户没有可做的事，归 unknown
            (
                DgcError::Status {
                    code: 500,
                    body: String::new(),
                },
                AuthFailureReason::Unknown,
            ),
            (
                DgcError::BadResponse(String::new()),
                AuthFailureReason::Unknown,
            ),
            (DgcError::Session(String::new()), AuthFailureReason::Unknown),
        ];
        for (err, want) in cases {
            // 通用码在三个调用点上应当同解（除了下面单独钉的那条 401 特例）
            for ctx in [Context::RequestCode, Context::Login, Context::Logout] {
                if matches!(err, DgcError::Unauthorized(_)) {
                    continue; // 401 按调用点分叉，见下一条测试
                }
                assert_eq!(reason_of(ctx, &err), want, "映射错了：{ctx:?} / {err:?}");
            }
        }
    }

    /// ⭐⭐ **登录接口的 401 是「验证码错」，不是「登录态失效」**。
    ///
    /// 这条是 2026-11-16 真机联调时撞出来的，**契约表里没有**：
    /// 服务端对错误验证码回的是 `401 {"detail":"验证码无效或已过期"}`，
    /// 不是契约里写的 422。照契约表实现 ⇒ `bad_code` 永远不触发，
    /// 用户输错码看见的是「登录态已失效」，前端还会把他踢回登录页（他本来就在那儿）。
    ///
    /// ⚠️ 负向验证过：删掉 `reason_of` 里 `Context::Login` 那条分支 ⇒ 这条红。
    #[test]
    fn 登录接口的_401_是验证码错不是登录态失效() {
        let e = DgcError::Unauthorized(r#"登录：{"detail":"验证码无效或已过期"}"#.into());

        assert_eq!(
            reason_of(Context::Login, &e),
            AuthFailureReason::BadCode,
            "登录接口的 401 必须是 bad_code —— 归成 session_expired 会把人踢出去"
        );
        // 同一条错误在别的调用点上，仍然是「登录态失效」
        assert_eq!(
            reason_of(Context::Logout, &e),
            AuthFailureReason::SessionExpired,
            "登出接口的 401 就是登录态问题，别一起改坏"
        );
        // 发码不带 token ⇒ 它的 401 说不清，归 unknown 而不是假装知道
        assert_eq!(
            reason_of(Context::RequestCode, &e),
            AuthFailureReason::Unknown
        );
    }

    /// 形状判据：成功**不带** `reason` / `message`，失败**必须带**。
    ///
    /// 前端是按 `ok` 收窄联合类型的 —— 成功时多带字段没害处，
    /// 但失败时缺 `reason` 会让 `switch` 落到 `undefined`，静默无文案。
    #[test]
    fn 成功与失败的序列化形状() {
        let ok_json = serde_json::to_value(ok()).unwrap();
        assert_eq!(ok_json, serde_json::json!({ "ok": true }));

        let fail_json =
            serde_json::to_value(fail(AuthFailureReason::BadCode, "验证码不对")).unwrap();
        assert_eq!(
            fail_json,
            serde_json::json!({ "ok": false, "reason": "bad_code", "message": "验证码不对" })
        );
    }

    /// `reason` 的值必须是前端联合类型里那几个字面量（`snake_case`）。
    ///
    /// 拼错一个字母（比如 `badcode`）前端编译不会报，只会让那个 `case` 永不命中。
    #[test]
    fn reason_用的是_snake_case_字面量() {
        let all = [
            (AuthFailureReason::BadCode, "bad_code"),
            (AuthFailureReason::RateLimited, "rate_limited"),
            (AuthFailureReason::SessionExpired, "session_expired"),
            (AuthFailureReason::Network, "network"),
            (AuthFailureReason::NotSignedIn, "not_signed_in"),
            (AuthFailureReason::Misconfigured, "misconfigured"),
            (AuthFailureReason::Unknown, "unknown"),
        ];
        for (r, want) in all {
            assert_eq!(serde_json::to_value(r).unwrap(), serde_json::json!(want));
        }
    }

    /// `authState` 的字段是 **camelCase** —— 跟 `AccountInfo` 的 snake_case **不同**。
    ///
    /// ⚠️ 这条看着琐碎，但写错了前端拿到的是 `undefined`（TS 编译期发现不了，
    /// 因为形状是手写的 interface）。契约明写 `signedIn`，以它为准。
    #[test]
    fn auth_state_字段名是_camel_case_风格() {
        let v = serde_json::to_value(AuthState {
            signed_in: true,
            identifier: Some("a@b.com".into()),
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "signedIn": true, "identifier": "a@b.com" })
        );
        // 未登录时 identifier 是 null，不是 ""
        let v = serde_json::to_value(AuthState {
            signed_in: false,
            identifier: None,
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "signedIn": false, "identifier": null })
        );
    }
}
