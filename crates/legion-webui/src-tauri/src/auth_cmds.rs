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
//! ② release 的凭据源构造（现在在 `legion_ides::boot::credential_source`）曾经在**未登录时构造失败**
//!    （issue #486 要的那个保证），于是「登录命令靠它拿实例」就变成死锁 ——
//!    没登录就永远登录不了。
//!
//!    ⚠️ #609 之后那条「构造期失败」已经拆了（判定推到 `llm_credentials()`），
//!    死锁的**直接诱因**没了。但**这个文件仍然不该拿那个全局实例**：
//!    理由 ①（两个事实源）没变，而这才是更硬的那一条。
//!
//!    ⇒ 把 ② 当历史背景读，别当成「现在还会死锁」—— 但换成用全局实例前，
//!      先想清楚 ① 怎么解决。
//!
//! ## ⚠️ 三条发网络的必须 `spawn_blocking`
//!
//! `request_code` / `login` / `logout` 都是**同步 `ureq`**，一次阻塞 2-5 秒。
//! 写成普通 `fn` ⇒ 用户点「发送验证码」那一刻**整个界面冻住**
//! （模板与判据见 `agent_cmds::agent_prewarm` 的文档）。
//!
//! `auth_state` 是例外：只读一个小文件、不发网络 ⇒ 普通 `fn`。

use serde::Serialize;

use legion_ides::dgc_account::{AuthChannel, DgcAccount, DgcError};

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
    /// ⭐ **我们自己的请求拼错了**（漏字段 / 渠道不认识 / 组合矛盾）。
    ///
    /// ## ⚠️ 为什么它必须跟 `unknown` 分开
    ///
    /// 两者的**用户处置完全不同**：
    ///
    /// | | 用户该做什么 |
    /// |---|---|
    /// | `unknown` | 重试（可能是网络抖动 / 上游抽风） |
    /// | `invalid_request` | **什么都别做** —— 重试一百次也一样，是我们的 bug |
    ///
    /// 混成一个 `unknown` ⇒ 界面给「重试」按钮 ⇒ 用户反复点，
    /// 而后台什么都没发生（请求本身就不合法）。
    ///
    /// 服务端侧对应 422（pydantic 校验失败）和 400（字段组合矛盾）。
    InvalidRequest,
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
        DgcError::Status { code: 429, .. } => R::RateLimited,
        // 发码接口不带 token ⇒ 它的 401 不是「登录态」问题，说不清就归 unknown
        DgcError::Unauthorized(_) if ctx == Context::RequestCode => R::Unknown,
        DgcError::Unauthorized(_) => R::SessionExpired,
        DgcError::Net(_) => R::Network,
        DgcError::NotLoggedIn => R::NotSignedIn,
        DgcError::NoBaseUrl => R::Misconfigured,
        // ⭐ 我方请求拼错 —— 422（pydantic 校验失败）/ 400（组合矛盾）
        //    ⚠️ 别映射成 `bad_code`：那会让用户去改一个根本没错的验证码
        DgcError::Status { code: 422, .. } | DgcError::Status { code: 400, .. } => {
            R::InvalidRequest
        }
        // 渠道不认识 —— 同样是调用方 bug
        DgcError::UnsupportedChannel(_) => R::InvalidRequest,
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

    // ⚠️⚠️ **进程内的 access_token 缓存也必须清**（#622）
    //
    // 它跟 `invalidate_cache()` 是**两个不同层的缓存**：
    //
    // | 缓存 | 存什么 | 在哪 |
    // |---|---|---|
    // | `domain::account::invalidate_cache()` | 账户信息（余额那些）| legion-core |
    // | `DgcAccount::invalidate_token_cache()` | access_token | legion-ides |
    //
    // 不清后者的后果：**「登出再登另一个号」会拿到前一个号的 access_token**。
    // 那是把两个用户的身份混在一起，比 401 糟糕得多。
    //
    // ⚠️ token 缓存是**进程级 static**（#622 的 single-flight 闸门），
    //    所以这里不需要「哪个实例」—— 一次清掉全进程的。
    legion_ides::dgc_account::DgcAccount::invalidate_token_cache();
}

/// ⭐⭐ **模型清单也跟着登录态变**（#612）—— 跟 `invalidate_cache` 并列，但**分开放**。
///
/// ## 为什么跟 `after_auth_state_changed` 拆成两个函数
///
/// 那个函数被单测直接调（`登录态变化之后缓存必须作废`），而这里**要发网络请求**。
/// 混在一起的话，一条本该 0ms 的缓存单测会变成「真去打 dgc」。
/// 判据：**副作用不同频的东西不要塞进同一个函数**。
///
/// ## 两个时机分别做什么
///
/// | | 该发生什么 |
/// |---|---|
/// | 登录成功 | 拉到 `available-models` ⇒ 填 `default_model` |
/// | 登出 | 默认模型清回「不知道」（那里卖的商品没了）|
///
/// ## ⚠️ 为什么必须在这里也做一次（不能只做启动那次）
///
/// 默认模型的来源是「登录 + 网络」。进程启动那一刻，首次安装的用户
/// **必然还没登录** ⇒ 启动那次拉不到。只在启动时刷 = #609 那个坑：
/// 启动时判死、之后永不重建。
///
/// ## ⚠️⚠️ 为什么**不再**开线程（#649）
///
/// 煊 2026-11-18 拍了一条更强的判据：
///
/// > 「我们要登录成功才会进入主界面创建 agent。这个『登录成功』其实包含了一整个
/// >  dgc 数据流程 —— 登录、拿凭据、拉 available-models 等一系列。等这些数据都
/// >  齐全没有失败，那么就进入主页。」
/// >
/// > 「**我们不要再做这种在运行的过程中兜底和处理的设计了**……太麻烦了。
/// >  直接登录的时候就硬卡，保证那一次一定要过门。」
///
/// 以前这里是 `std::thread::spawn(...)`，理由是「不该让用户多等一个网络往返」。
/// 那个理由**当时**是对的，但它换来一条竞态窗口：
///
/// ```text
/// login() 写 session.toml → 回 ok → 前端 signedIn=true → 切主界面
///                                     ↑ 此刻 available-models 可能还在路上
/// ```
///
/// ⇒ 用户进得去主页，但 `create_agent` 那一刻**没有默认模型可给**，
///   只能写 `model: None`，再靠 router 的 `RouteSource::Default` 在运行期兜底 ——
///   而那正是 #648 要拆掉的东西。
///
/// ⇒ 现在**刻意慢一点**：多等一个网络往返，换「进主页时数据一定齐」。
///   那个「等」用户看得懂（登录转圈）；「进去了但发不出消息」他看不懂。
///
/// ## 为什么拆成两个函数（以前是一个 + 一个 `signed_in: bool`）
///
/// | 函数 | 时机 | 失败怎么办 |
/// |---|---|---|
/// | [`prime_after_login`] | 登录成功 | ⭐ **返错 ⇒ 登录命令返 false + 作废 session** |
/// | [`clear_after_logout`] | 登出 | 只记日志（纯本地操作，几乎不会失败）|
///
/// 用布尔参数区分两条路径是个反面教材：它们的**错误语义相反**
/// （一个必须阻断登录、一个不该阻断登出），塞进同一个返回值里，
/// 必然有一边要妥协 —— 而妥协的通常是「该阻断」的那边。
///
/// ⭐⭐ **登录成功后的 priming** —— 数据齐了才让用户进主页（#649）。
///
/// # 做什么（顺序不能换）
///
/// ```text
/// ① 拿凭据并填进 router   ← 不填的话 /v1/* 全是 503
/// ② 拉 available-models   ← 拉不到就没有默认模型
/// ③ 填默认模型进路由表     ← 没有这一步，逻辑名查不到（#648 后就是直接报错）
/// ④ 落盘缓存             ← 让「点开菜单」不用干等网络
/// ```
///
/// ②③ 都在 [`crate::model_refresh::refresh`] 里面做，这里只负责判成败。
///
/// # ⚠️ 哪一步失败算「数据不齐」
///
/// ①② 失败**都算** —— 它们直接决定「进去之后能不能干活」。
///
/// **④ 失败不算**：清单已经在内存里了、默认模型也填好了。缓存是「下次启动少打
/// 一次网络」的优化，它失败只丢**速度**，不丢正确性 —— 为它把用户挡在门外没道理。
/// （同 `logging` 那条纪律：附带动作失败不该让主流程失败。）
///
/// # ⚠️ 两种「不是失败」的情况
///
/// - **没起 router**（viewer / 测试）：没有「发请求」这件事可做，不是数据不齐。
/// - **dgc 说 `empty: true`**（还没配货）：数据流程**跑通了**，只是没货。
///   把它当失败会让用户永远登不进去。界面那边已有「暂无可选模型」的灰字（t3 做的）。
///
/// 返回的 `Err` 文案会**直接上界面**，所以要说清是哪一步断的
/// （用户据此判断「重试」还是「找我们」）。
fn prime_after_login(app: Option<tauri::AppHandle>) -> Result<(), String> {
    // ⚠️ 取一次 `Roots`，别在下面重复 `Roots::detect()` ——
    //    那样「profile 在哪」就有了第二个答案。
    let roots = legion_core::Roots::detect();
    let data_root = roots.data().to_path_buf();

    // ── ① 凭据：登录后**填进 router** ──
    //
    // ⚠️⚠️ 这是 #622 里「倒反天罡」的那一半：router 是**启动时**建的，
    //    而 dgc 的凭据要**登录后**才拿得到。首次安装的用户启动那一刻必然没登录
    //    ⇒ 建出来是空表。以前没有任何人在登录后往里填 ⇒ 现象是
    //    `[models] 拉到了默认模型 ...，但没起 router ⇒ 不填`。
    let sources = legion_ides::boot::resolve_provider_sources(&data_root);
    match legion_core::local_server::global() {
        Some(srv) => {
            let n = srv.sync_llm_providers(&sources);
            if n == 0 {
                // 登录成功了却一条凭据都没有 ⇒ 进去之后一条消息都发不出去。
                // 这正是「硬卡」要拦的情况：让用户在登录页看到，而不是进去之后才撞 503。
                return Err(
                    "登录成功，但没拿到任何模型服务凭据 —— 云端暂时发不出请求，请重试".to_string(),
                );
            }
            eprintln!("[llm-router] ⭐ 登录后填入了 {n} 个 provider 凭据");
        }
        // 没起 server（viewer / 测试）⇒ 这件事不适用，不是错
        None => eprintln!("[llm-router] 没起 server ⇒ 跳过上游填充（viewer / 测试）"),
    }

    // ── ② 模型清单（内部顺带 ③ 填默认模型、④ 写缓存）──
    match crate::model_refresh::refresh(&data_root) {
        // `Ok(None)` = 读不到登录态。刚 `login()` 成功不该出现 —— 当数据不齐处理。
        Ok(None) => Err("登录成功，但读不到本地登录态 —— 请重试".to_string()),
        Ok(Some(_avail)) => {
            // ── ⚠️⚠️ ③ 迁移：已有 agent 里缺 model 的，补上 ──
            //
            // 这一步是 #648（拆 router 兜底）的**前提**：拆掉 `RouteSource::Default`
            // 之后，没有 model 的 agent 会立刻发不出消息。
            //
            // ⚠️ 为什么在**登录成功后**做，而不是启动时：启动那一刻首次安装的用户
            //    必然还没登录 ⇒ 没有默认模型可补。那正是「倒反天罡」（#622）。
            //
            // ⚠️ 幂等，所以**每次登录都跑**（煊 2026-11-18 拍）——
            //    不需要额外记「迁移过没」这个状态（多一个状态就多一处会漂）。
            //    代价是一次目录扫描（几个 profile，可忽略）。
            migrate_missing_models(&roots);

            // ⭐⭐ **登录后通知前端**（「登录就把选择器刷好」的关键一步）
            //
            // 不发这条事件的话：拉完了、缓存也有了，但界面一个字都不知道 ——
            // 用户还得点开菜单再触发一次拉取。
            notify_models_changed(app.as_ref());
            Ok(())
        }
        Err(e) => Err(format!("拉取模型清单失败：{e}")),
    }
}

/// ⭐⭐ **给已有 agent 补上缺失的 model**（煊 2026-11-18 拍的方案 A）(#649)
///
/// # 为什么需要它
///
/// 老 profile（以及 #649 之前建的所有 agent）的 `legion.toml` 里**没有 `model` 键** ——
/// 它们一直靠 router 的 `RouteSource::Default` 在运行期兜底。
///
/// 而 #648 要拆掉那条兜底 ⇒ 拆完它们**立刻发不出消息**，REM 提炼也会每 tick 失败。
///
/// # 补什么值
///
/// **平台默认模型 + dgc 这个 provider** —— 也就是它们**现在实际在用的那一组**。
///
/// ⚠️ 这是方案 A 的关键性质：**行为一字不变**。写的不是「一个新的选择」，
/// 而是把原本隐式生效的值变成显式的。所以这个迁移不需要征求用户同意，
/// 也不会让他第二天发现「伙伴换模型了」。
///
/// # 为什么两个字段成对写
///
/// 只写 `model` 不写 `provider` ⇒ 会落到「平台默认 provider」，
/// 而那个默认是从 `providers.toml` 第一条取的（可能是 magpie）——
/// 结果就是「模型来自 dgc、请求发去 magpie」，静默走错上游。
///
/// # 什么时候不迁
///
/// - 拿不到平台默认（没缓存 / `empty: true`）⇒ 跳过，记一笔。**不是错误**：
///   这可能是「还没配货」，把它当失败会让用户登不进来。
/// - 某个 profile 写失败 ⇒ 记一笔继续下一个。一个坏文件不该拖住整次登录。
///
/// 返回迁了几个（只给日志和测试用）。
/// ⚠️ 接 `roots` 而不是 `data_root`：老签名收 `data_root` 却在内部又
/// `Roots::detect()` 一次，等于「profile 在哪」有两个答案。启动路径已经
/// detect 过一次，直接复用（#660）。
pub(crate) fn migrate_missing_models(roots: &legion_core::Roots) -> usize {
    let cached = match crate::model_refresh::load_cached(roots.data()) {
        Ok(Some(c)) => c,
        Ok(None) => {
            eprintln!("[migrate] 没有模型清单缓存 ⇒ 跳过补 model（老 agent 会继续走兜底）");
            return 0;
        }
        Err(e) => {
            eprintln!("[migrate] ⚠️ 读清单缓存失败（{e}）⇒ 跳过补 model");
            return 0;
        }
    };

    let Some(def) = crate::model_refresh::pick_default_model(&cached.models) else {
        eprintln!("[migrate] 平台一个可选模型都没有 ⇒ 跳过补 model");
        return 0;
    };

    migrate_missing_models_at(roots, &def)
}

/// [`migrate_missing_models`] 的可测核心 —— 接一个 store，不碰全局路径。
///
/// 抽出来的理由跟 `fill_default_model` 一样：`default_profiles_root()` 读全局
/// 环境，测试没法造隔离的目录。
fn migrate_missing_models_at(roots: &legion_core::Roots, default_model: &str) -> usize {
    use legion_core::ProfileStore as _;

    let store = legion_core::FsProfileStore::new(roots.profiles());
    let all = match store.list() {
        Ok(v) => v,
        Err(e) => {
            eprintln!("[migrate] ⚠️ 读 profile 列表失败（{e}）⇒ 跳过补 model");
            return 0;
        }
    };

    let mut migrated = 0;
    for p in all {
        // ⚠️ 已经有 model 的**一个字都不碰** —— 那是用户自己选的，
        //    覆盖它等于「过一夜伙伴换模型了」。
        if p.model.is_some() {
            continue;
        }
        // ⚠️⚠️ **走编排函数，不能直接 `store.update_model()`**（#654）
        //
        // 这里以前只写盘、不重载路由表 ⇒ 迁移补完 model 之后，
        // **同一进程内那个 agent 依然发不出消息**（表里还是旧的，
        // 而 #653 之后查不到就报 400，不是静默落默认）。
        //
        // ⚠️ 用 `apply_agent_write` 而不是「写完再调一次 reload」：
        //    后者是两步，而「两步」正是 #654 的成因。
        match crate::model_cmds::apply_agent_write(roots, |st| {
            st.update_model(
                &p.id,
                Some(default_model.to_string()),
                Some(legion_core::providers::DGC_PROVIDER_ID.to_string()),
                p.effort,
            )
            .map_err(|e| e.to_string())
        }) {
            Ok(_) => {
                eprintln!(
                    "[migrate] ⭐ 给 {:?} 补上 model = {default_model:?}（原本隐式走平台默认）",
                    p.id
                );
                migrated += 1;
            }
            // ⚠️ 一个写失败不拖住整次登录 —— 记一笔继续。
            Err(e) => eprintln!("[migrate] ⚠️ 给 {:?} 补 model 失败（{e}）⇒ 跳过它", p.id),
        }
    }

    if migrated == 0 {
        eprintln!("[migrate] 所有 agent 都已经有 model，不用补");
    }
    migrated
}

/// **登出后的清理** —— 纯本地动作，**不该阻断登出**。
///
/// # 为什么它跟 [`prime_after_login`] 的错误语义相反
///
/// 登录失败意味着「用户不能用」，必须拦；登出失败意味着「本地还剩一点东西」，
/// 拦下来反而把用户锁死在已登录状态 —— 更糟。
///
/// ⚠️ 这里**不删 `session.toml`**：`DgcAccount::logout()` 已经按「服务端先作废、
/// 成功才删本地」的顺序删过了。登出命令返回 `ok:false` 时 session 是**故意保留**的
/// （见 `logout` 的注释：留一把「已知作废的钥匙」比留一把「不知道还活着的钥匙」安全）。
fn clear_after_logout(app: Option<tauri::AppHandle>) {
    let data_root = legion_core::Roots::detect().data().to_path_buf();

    if let Some(srv) = legion_core::local_server::global() {
        // ⚠️ 传空切片 —— 把 dgc 那条也清掉，**正是想要的**：
        //    登出了就不该再拿 dgc 的 key 发请求。
        let n = srv.sync_llm_providers(&[]);
        eprintln!("[llm-router] 登出 ⇒ 已清空 provider 凭据（剩 {n} 条）");
        // ⚠️ 以前这里还 `srv.clear_default_model()` —— 那方法已删（#648）。
        //    路由表里没有「默认模型」这个概念了，无需清。
    }

    // ⚠️ **落盘缓存也要删** —— 那份清单是「这个账户能买什么」，登出之后它不再是事实。
    //    留着会让界面继续展示前一个账户的商品。
    if let Err(e) = crate::model_refresh::clear_cached(&data_root) {
        eprintln!("[models] ⚠️ 登出时删缓存失败：{e}");
    }

    // 通知界面清空（**登出也要通知** —— 不然菜单还挂着上一个账号的清单）
    notify_models_changed(app.as_ref());
}

/// 模型清单这个域的名字（跟前端 `PlatformDomain` 里那一项**必须一致**）。
const DOMAIN_MODELS: &str = "models";

/// 告诉前端「模型清单变了」。
///
/// ⚠️ `None` = **没有 AppHandle**（只在测试里出现）⇒ 静默跳过。
/// 那**不是**「不要通知」的开关 —— 生产路径一定传 `Some`。
fn notify_models_changed(app: Option<&tauri::AppHandle>) {
    let Some(app) = app else { return };
    crate::change_events::emit_domain_changed(
        app,
        DOMAIN_MODELS,
        crate::change_events::ChangedBy::System,
    );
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
/// ## ⚠️ `channel` 是 `"email" | "sms"`（**不是** `"phone"`）
///
/// 参数名叫 channel，取值就该是**通道名**。「手机号」说的是用户输入的东西，
/// 「sms」说的是码怎么送到他手上 —— 服务端要的是后者。
///
/// 认不出来的值 ⇒ `invalid_request`（**不是** `bad_code`）：
/// 后者会让用户以为自己输错了号码，去反复改一个根本没问题的东西。
#[tauri::command]
pub async fn auth_request_code(channel: String, target: String) -> AuthResult {
    blocking(move || {
        // ⚠️ 解析放在构造 DgcAccount **之前** —— 渠道不认识是调用方 bug，
        //    没必要为它去读 session 文件 / 查环境变量
        let channel = match AuthChannel::parse(&channel) {
            Ok(c) => c,
            Err(e) => return failure(Context::RequestCode, e),
        };
        let dgc = match DgcAccount::from_env() {
            Ok(d) => d,
            Err(e) => return failure(Context::RequestCode, e),
        };
        match dgc.request_code(&target, channel) {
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
pub async fn auth_login(app: tauri::AppHandle, identifier: String, code: String) -> AuthResult {
    auth_login_inner(Some(app), identifier, code).await
}

/// [`auth_login`] 的内部实现。
///
/// ## ⚠️ 为什么 `app` 是 `Option`
///
/// 命令层一定有 `AppHandle`；而**测试造不出来**（那要跑起整个 Tauri 应用）。
/// 传 `None` ⇒ 业务逻辑照跑，只是不发「模型清单变了」那条事件。
///
/// 判据：**「通知前端」这一步不该让登录流程变得不可测。**
async fn auth_login_inner(
    app: Option<tauri::AppHandle>,
    identifier: String,
    code: String,
) -> AuthResult {
    blocking(move || {
        let dgc = match DgcAccount::from_env() {
            Ok(d) => d,
            Err(e) => return failure(Context::Login, e),
        };
        match dgc.login(&identifier, &code) {
            Ok(()) => {
                after_auth_state_changed();

                // ⭐⭐ **登录门硬卡**（#649）—— 等整条数据链跑完才放行。
                //
                // 顺序不能反：先 `login()` 写 session（否则后面那些要凭据的
                // 步骤根本跑不了），再 priming，**priming 失败就把 session 抹掉**。
                //
                // ⚠️⚠️ 只返 `ok:false` 而**不作废 session** 是不够的：
                //    前端回登录页了，但 `session.toml` 还在 ⇒ 下次启动 `authState`
                //    读到 signed_in=true ⇒ **直接绕过登录门进主页** ⇒ 这道门形同虚设。
                match prime_after_login(app) {
                    Ok(()) => ok(),
                    Err(e) => {
                        dgc.discard_session();
                        // ⚠️ 用 `Network` 而不是 `Unknown`：这个场景压倒性地
                        //   是「网络/服务端没给齐数据」，用户该做的动作是**重试**。
                        //    文案里保留具体哪一步断了，方便报障时直接看。
                        fail(
                            AuthFailureReason::Network,
                            format!("服务异常，无法登录：{e}。请重试。"),
                        )
                    }
                }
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
pub async fn auth_logout(app: tauri::AppHandle) -> AuthResult {
    auth_logout_inner(Some(app)).await
}

/// [`auth_logout`] 的内部实现（`app` 为 `Option` 的理由同 `auth_login_inner`）。
async fn auth_logout_inner(app: Option<tauri::AppHandle>) -> AuthResult {
    blocking(move || {
        let dgc = match DgcAccount::from_env() {
            Ok(d) => d,
            Err(e) => return failure(Context::Logout, e),
        };
        match dgc.logout() {
            Ok(()) => {
                after_auth_state_changed();
                clear_after_logout(app);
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

    /// ⭐ #721：迁移那几条**必须独占全局路由表**。
    ///
    /// 它们以前既无锁、也不起 router —— 能不能测到「重载」那半步，取决于
    /// **别的测试有没有先把 router 起起来**。同一份代码换个执行顺序就在测
    /// 另一件事，这种测试是假绿。
    ///
    /// 锁层级：先 `TABLE_SERIAL`、再 `WRITE_LOCK`（后者在 `apply_agent_write`
    /// 里拿），跟 `model_cmds` 那边一致，不存在环。
    use crate::model_cmds::{ensure_router, TABLE_SERIAL};

    // ── ⭐⭐ 已有 agent 补 model（#649 第二步 / 方案 A）────────

    /// 造一套隔离的 `Roots`（临时目录，不碰 `~/.legion`）。
    ///
    /// ⚠️ **返回 `Roots` 而不是 `FsProfileStore`**（#654）——
    /// `migrate_missing_models_at` 现在走 `apply_agent_write`，它需要 `Roots`
    /// 才能「写完盘顺手重载路由表」。给它 store 就等于把两步拆开，
    /// 而那正是这个 bug 的成因。
    fn tmp_roots(tag: &str) -> (legion_core::Roots, std::path::PathBuf) {
        let data =
            std::env::temp_dir().join(format!("legion-migrate-test-{}-{tag}", std::process::id()));
        let home = data.join("home");
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        // ⚠️ `from_home_with_data` 是**纯函数** —— 不读环境变量，多线程测试安全。
        let roots = legion_core::Roots::from_home_with_data(&home, Some(&data));
        (roots, data)
    }

    /// 从 `tmp_roots` 拿一个 store（绝大多数断言只需要它）。
    fn store_of(roots: &legion_core::Roots) -> legion_core::FsProfileStore {
        legion_core::FsProfileStore::new(roots.profiles())
    }

    #[test]
    fn 迁移_只补缺_model_的不碰已经有的() {
        use legion_core::ProfileStore as _;
        let _guard = TABLE_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        ensure_router();
        let (roots, dir) = tmp_roots("mixed");
        let store = store_of(&roots);

        // 配过的（用户自己选的 —— 绝不能被覆盖）
        store
            .create(
                "adai",
                "阿呆",
                None,
                Some("auto/deepseek-flash".into()),
                Some("magpie".into()),
                None,
            )
            .unwrap();
        // 没配的（老的，一直靠 router 兜底）
        store
            .create("alex", "阿历", None, None, None, None)
            .unwrap();

        let n = migrate_missing_models_at(&roots, "platform-default");
        assert_eq!(n, 1, "只有 alex 缺 model");

        let all = store.list().unwrap();
        let adai = all.iter().find(|p| p.id == "adai").unwrap();
        assert_eq!(
            adai.model.as_deref(),
            Some("auto/deepseek-flash"),
            "⚠️ 已经有 model 的一个字都不许动 —— 覆盖它等于「过一夜伙伴换模型了」"
        );
        assert_eq!(adai.provider.as_deref(), Some("magpie"));

        let alex = all.iter().find(|p| p.id == "alex").unwrap();
        assert_eq!(alex.model.as_deref(), Some("platform-default"));
        assert_eq!(
            alex.provider.as_deref(),
            Some("dgc"),
            "⚠️ 两个字段成对写 —— 只写 model 会落到「平台默认 provider」，静默走错上游"
        );

        // ⭐⭐⭐ #654 的另一个调用点：补完 model，**同一进程内那个 agent 必须
        // 立刻能发消息**。不走这条断言的话，「重载」那半步测不到（假绿）。
        let routes = legion_core::local_server::global()
            .and_then(|s| s.routes())
            .expect("⚠️ 前提：路由表必须真起来了 —— 靠别的测试先起 router 不算");
        let r = routes.resolve("alex").expect(
            "⚠️ 迁移补完 model 之后路由表里必须立刻有它 —— 不在就是 #654 的另一个调用点漏了",
        );
        assert_eq!(
            r.model, "platform-default",
            "路由表里的模型要跟盘上一致（重载是从盘读的）"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// **幂等**：再跑一遍不该有任何变化（煊 2026-11-18 拍「每次登录都查」的前提）。
    ///
    /// 不幂等的话，「每次登录都跑」就会每次改写一遍文件 ——
    /// 而 `legion.toml` 是整文件覆盖写，白白多出写盘和 mtime 变化。
    #[test]
    fn 迁移是幂等的_跑第二遍什么都不做() {
        use legion_core::ProfileStore as _;
        let _guard = TABLE_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        ensure_router();
        let (roots, dir) = tmp_roots("idem");
        let store = store_of(&roots);
        store
            .create("alex", "阿历", None, None, None, None)
            .unwrap();

        assert_eq!(migrate_missing_models_at(&roots, "m1"), 1);
        let first = store.list().unwrap();
        let m1 = first.iter().find(|p| p.id == "alex").unwrap().model.clone();

        assert_eq!(
            migrate_missing_models_at(&roots, "m2"),
            0,
            "第二遍不该再改任何东西（哪怕传了不同的默认值）"
        );
        let second = store.list().unwrap();
        let m2 = second
            .iter()
            .find(|p| p.id == "alex")
            .unwrap()
            .model
            .clone();
        assert_eq!(m1, m2, "模型不该被第二遍覆盖");
        assert_eq!(m2.as_deref(), Some("m1"), "保持第一次补的那个");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 全都有 model ⇒ 返回 0，不动任何文件。
    #[test]
    fn 迁移_全都有_model_时返回零() {
        use legion_core::ProfileStore as _;
        let _guard = TABLE_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        ensure_router();
        let (roots, dir) = tmp_roots("none");
        let store = store_of(&roots);
        store
            .create(
                "adai",
                "阿呆",
                None,
                Some("m".into()),
                Some("dgc".into()),
                None,
            )
            .unwrap();

        assert_eq!(migrate_missing_models_at(&roots, "platform-default"), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    // ── ⭐⭐ 启动路径也迁移（#660）────────────────────────

    /// 缓存里那份清单（模拟「登录过、拉过、落了盘」，但这次没重新登录）。
    fn cached_models_fixture() -> legion_core::model_catalog::AvailableModels {
        legion_core::model_catalog::parse_available(
            r#"{
              "models": [{
                "model": "deepseek-flash",
                "display": "DeepSeek V4.1 Flash",
                "context": 1048576,
                "vision": true,
                "channel": "deepseek-official",
                "group": "default",
                "is_default": true
              }],
              "default_model": "deepseek-flash",
              "empty": false,
              "revision": "1-1794861367"
            }"#,
        )
        .unwrap()
    }

    /// ⭐⭐ **启动路径真的会迁移**（#660）—— 测的是「读缓存 → 挑默认 → 写盘」整条链。
    ///
    /// ⚠️ 为什么必须单独一条：上面那三条全调 `migrate_missing_models_at`
    /// （默认模型直接当参数给），**跳过了「读 `available-models.json`」这半**。
    /// 而那正是启动路径唯一多出来的东西 —— 不测它，「启动时也会迁移」就只是
    /// `main.rs` 里一句没人守的话。
    ///
    /// ⚠️ 这一条也测不到「`setup` 里那一行有没有接上」—— 那是装配代码，单元测试
    /// 够不着（同 #721 那条自洽盲区）。它测的是「一旦被叫到，就真的会迁」。
    /// 「有没有被叫到」靠启动日志（`[migrate] 启动时补了 N 个`）+ 真跑观测。
    #[test]
    fn 启动时_有缓存就把缺_model_的补上() {
        use legion_core::ProfileStore as _;
        let _guard = TABLE_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        ensure_router();
        let (roots, dir) = tmp_roots("startup");

        crate::model_refresh::save_cached(roots.data(), &cached_models_fixture()).unwrap();

        let store = store_of(&roots);
        store
            .create("alex", "阿历", None, None, None, None)
            .unwrap();

        assert_eq!(
            migrate_missing_models(&roots),
            1,
            "⚠️ 启动时缺 model 的必须被补上 —— 不补就是 #660：\
             session 还有效的人升级包后永远修不好（没任何动作能触发）"
        );
        let all = store.list().unwrap();
        let alex = all.iter().find(|p| p.id == "alex").unwrap();
        assert_eq!(
            alex.model.as_deref(),
            Some("deepseek-flash"),
            "用的应该是缓存里的默认模型"
        );
        assert_eq!(alex.provider.as_deref(), Some("dgc"), "两个字段成对写");

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 没缓存（首次安装 / 刚登出）⇒ 什么都不做，而且**不能炸**。
    ///
    /// 启动时缓存恰好不在是很正常的（新装、刚登出）—— 把它当错误会让
    /// 「启动路径」变成一个必须成功的前置条件，而它不是。
    #[test]
    fn 启动时_没缓存就跳过不报错() {
        use legion_core::ProfileStore as _;
        let _guard = TABLE_SERIAL.lock().unwrap_or_else(|p| p.into_inner());
        let (roots, dir) = tmp_roots("startup-nocache");
        let store = store_of(&roots);
        store
            .create("alex", "阿历", None, None, None, None)
            .unwrap();

        assert_eq!(migrate_missing_models(&roots), 0);
        let all = store.list().unwrap();
        assert!(
            all.iter().find(|p| p.id == "alex").unwrap().model.is_none(),
            "没默认模型可补 ⇒ 一个字都不许动（别凭空编一个）"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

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
        let wrong = tauri::async_runtime::block_on(auth_login_inner(
            None,
            identifier.clone(),
            "000000".into(),
        ));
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
        // ⚠️ 号码可用环境变量覆盖 —— **服务端对同一个号 60 秒限频**，
        // 反复重跑会撞 429（那不是代码坏，是限频；顺带也验到了 429 → RateLimited 的映射）。
        let phone = std::env::var("CET_E2E_PHONE").unwrap_or_else(|_| "13900139000".into());

        // ①.8 **短信渠道也得真能发码**（#594 之后解锁的那条路）
        //
        // ⚠️ 这条验的是「渠道真的传到了服务端」：走的路径是 `/v1/auth/sms/code`，
        // 不是 email 那条。服务端对「路径说 email、channel 说 sms」回 400，
        // 所以这条过了就等于路径和字段都对上了。
        let sms = tauri::async_runtime::block_on(auth_request_code("sms".into(), phone.clone()));
        assert!(
            matches!(sms, AuthResult::Ok(_)),
            "短信发码失败（服务端 dev 环境应为 console sender，不真发）: {sms:?}"
        );

        // ⚠️ 不认识的渠道必须是 invalid_request —— 端到端再验一遍
        let bad = tauri::async_runtime::block_on(auth_request_code("phone".into(), phone.clone()));
        match &bad {
            AuthResult::Fail(f) => assert_eq!(
                f.reason,
                AuthFailureReason::InvalidRequest,
                "phone 是调用方 bug，不能报成 bad_code：{:?}",
                f.reason
            ),
            AuthResult::Ok(_) => panic!("phone 居然发码成功了？"),
        }

        // ② 登录
        let r = tauri::async_runtime::block_on(auth_login_inner(None, identifier.clone(), code));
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
        let r = tauri::async_runtime::block_on(auth_logout_inner(None));
        assert!(matches!(r, AuthResult::Ok(_)), "登出失败：{r:?}");
        assert!(!auth_state().signed_in, "登出后 authState 还说已登录");
        assert!(!session_path.exists(), "登出后 session 文件还在");
    }

    /// ⭐ **不认识的渠道是 `invalid_request`，绝不是 `bad_code` 也不是 `unknown`**。
    ///
    /// | reason | 用户会怎么做 | 对不对 |
    /// |---|---|---|
    /// | `bad_code` | 去改验证码 | ❌ 码根本没错 |
    /// | `unknown` | 点「重试」 | ❌ 重试一百次也没用，请求本身不合法 |
    /// | `invalid_request` | 界面报 bug / 什么都不做 | ✅ |
    ///
    /// ⚠️ 负向验证过：把它映成 `Unknown`，最后那段断言会红。
    #[test]
    fn 不认识的渠道是_invalid_request() {
        for ch in ["phone", "wechat", "", "EMAIL"] {
            let e = AuthChannel::parse(ch).unwrap_err();
            assert_eq!(
                reason_of(Context::RequestCode, &e),
                AuthFailureReason::InvalidRequest,
                "{ch:?} 必须是 invalid_request —— 这是调用方 bug，不该让用户处置"
            );
        }
        // 认识的两个必须放行
        assert!(AuthChannel::parse("email").is_ok());
        assert!(AuthChannel::parse("sms").is_ok());
    }

    /// ⭐ 渠道值映射到**路径和字段两处**，且必须一致。
    ///
    /// 服务端对「路径 /email/code 但 channel=sms」回 **400**（组合矛盾），
    /// 所以这两个值只能同源。这条测试钉住它们没分叉。
    #[test]
    fn 渠道的路径和字段值必须一致() {
        for (ch, value, path) in [
            (AuthChannel::Email, "email", "/v1/auth/email/code"),
            (AuthChannel::Sms, "sms", "/v1/auth/sms/code"),
        ] {
            assert_eq!(ch.as_str(), value);
            assert_eq!(ch.code_path(), path);
            // 路径里必须含字段值 —— 这是「两者同源」的可执行判据
            assert!(
                ch.code_path().contains(&format!("/{}/", ch.as_str())),
                "{ch:?} 的路径 {:?} 里没有 {:?}",
                ch.code_path(),
                ch.as_str()
            );
        }
    }

    /// ⭐ **422 / 400 是「我方请求拼错」，不是「验证码错」**。
    ///
    /// 契约初稿写的是 `Status{422} → bad_code`（#587）。真机上那样会得到：
    /// 客户端漏了个字段 → 用户被提示「验证码不对」→ 去改一个没错的验证码。
    ///
    /// ⚠️ 负向验证过：把 422 改回 `BadCode`，这条红。
    #[test]
    fn 我方请求拼错不能报成验证码错() {
        for code in [422u16, 400] {
            let e = DgcError::Status {
                code,
                body: String::new(),
            };
            for ctx in [Context::RequestCode, Context::Login, Context::Logout] {
                assert_eq!(
                    reason_of(ctx, &e),
                    AuthFailureReason::InvalidRequest,
                    "{code} 在 {ctx:?} 上应是 invalid_request（我方 bug），不能是 bad_code"
                );
            }
        }
    }

    /// 契约里那张映射表 —— 逐条钉住（通用码部分，401 按调用点分叉见下条测试）。
    ///
    /// ⚠️ 负向验证过：把 `422` 改成 `Unknown`，这条会红。
    #[test]
    fn 错误映射表跟契约一致() {
        let cases = [
            // ⚠️ 422 是 pydantic 校验失败 = **我方请求拼错**，不是「验证码错」
            //    （契约初稿写 BadCode，真机联调后否掉 —— 见 `我方请求拼错不能报成验证码错`）
            (
                DgcError::Status {
                    code: 422,
                    body: String::new(),
                },
                AuthFailureReason::InvalidRequest,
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

    /// `authState` 的字段是 **camelCase**。
    ///
    /// ⚠️ **`AccountInfo` 也是 camelCase**（#656，2026-11-18 修）——
    /// 这里曾经写着「跟 `AccountInfo` 的 snake_case 不同」，那句话现在是**错的**。
    ///
    /// 为什么两处必须一致：它们都过 IPC，而 **IPC 适配器只转命令名、
    /// 不转返回值字段**（`ipc/naming.ts` + `ipc/tauri-adapter.ts:49`）。
    /// 只要有一侧写 snake_case，前端读到的就是 `undefined`。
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
