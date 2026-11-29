//! 微信 iLink 的**绑定入口** —— 扫码登录 + 绑定状态 + 解绑。
//!
//! # 这层为什么在壳里
//!
//! 跟 `start_weixin_loops`（`agent_cmds.rs`）同一个位置：它读 `profiles/*/secrets/`、
//! 写 `profiles/<id>/secrets/` —— 那是**家目录布局**的知识，属于壳（`FsProfileStore`
//! 也在这层）。`legion-mail-weixin` 只知道「token 文件叫什么」，不知道「谁的家在哪」。
//!
//! # ⚠️ 一个微信只能绑一个伙伴 —— 这个判据的全部分支都在这里
//!
//! 上游只认最后一次绑定的 token（`agent_cmds.rs:2211` 那段）。所以「谁绑着」
//! 这个问题的答案**只能是文件在谁家**（同一个扫法，别写第二份）。
//!
//! 于是三种状态必须分开，而且**都要显示给用户**：
//!
//! | 磁盘上 | 含义 | UI |
//! |---|---|---|
//! | 没有 token 文件 | 谁都没绑 | 每个伙伴都显示「连接」 |
//! | 恰好一个 | 绑给他了 | **所有**伙伴都显示「已由 X 绑定」 |
//! | 多于一个 | 坏了（进站循环会拒起） | 报错，让人删掉多余的 |
//!
//! ⚠️ 第三种必须显式 —— `start_weixin_loops` 遇到多个 token 时**微信一条都不通**
//! （它 `return None`，只 `eprintln!`）。UI 上如果还显示「已连接」，
//! 那就是「界面说绿、实际全断」，本次接入最难查的形状。
//!
//! # ⭐ 登录成功后**不用重启**（2026-11-29 热生效）
//!
//! 早期这一层只会两句：写文件 + 回一句 `needsRestart: true`。实事是
//! `start_weixin_loops` 只在 `AgentService::new` 里装配一次 —— 用户扫完码
//! 看着界面写「已连接」，发微信没反应，然后要自己去找重启。
//!
//! 现在写盘之后直接调 [`crate::agent_cmds::AgentService::reload_weixin_loops`]：
//! 停旧循环（**join 到底，不是只立旗子**）→ 现读盘装配新的一套。
//!
//! ⚠️ **它是阻塞的**（最长一个 `poll()` 周期，iLink 实测 18 秒、内层超时 45 秒），
//! 所以只能在本模块的**后台线程**里调 —— 见 [`spawn_reload`]。
//!
//! 热生效失败时 `done` 事件里仍然是 `needsRestart: true` + 一条 `applyError`：
//! 把「为什么没热成功」原样交给用户，不静默退回「你去重启吧」。
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use legion_core::{FsProfileStore, ProfileStore as _};
use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// 前端监听的事件名。一个会话的多条消息共用它，靠 `loginId` 分。
///
/// `:` 分隔是 Tauri 事件名的惯例（跟 `agent:stream` 一致）。
const EVENT: &str = "weixin:login";

/// 热重载跑完之后发的事件（**不带 `loginId`** —— 解绑也有它）。
///
/// ## 为什么不用 `weixin:login` 的某一种 kind
///
/// `weixin:login` 的所有事件都必须带 `loginId`（可能同时开着两个会话）。
/// 而「解绑后的重载」根本不属于任何登录会话 —— 硬塞一个假 `loginId` 进去，
/// 会让前端那个「只认第一个 id」的匹配逻辑去拿它当自己的事件。
const APPLIED_EVENT: &str = "weixin:applied";

/// 热重载的结果，只给这个模块内部用。
#[derive(Debug)]
enum Applied {
    /// 现在绑给谁、在跑（`None` = 一个也没绑，循环已停）。
    Ok(Option<String>),
    /// 弄不成。文案直接给用户看。
    Failed(String),
}

// ─────────────────────── 绑定状态 ───────────────────────

/// 「现在谁绑着微信」—— 扫盘的结果，不是缓存。
///
/// ⚠️ **每次现扫**，不缓存：用户可能在两个窗口里各点一次，缓存会让第二个人
/// 看到过期结论。扫十来个文件是微秒级的事。
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WeixinBindState {
    /// 绑在哪个伙伴上。`None` = 谁都没绑（正常状态）。
    pub owner: Option<String>,
    /// 多于一个时的完整名单 —— **非空就是坏状态**，UI 要报警不能报绿。
    ///
    /// 判据：`start_weixin_loops` 遇到多个 token 直接不起（微信一条都不通），
    /// 所以这个字段非空时「能用」这件事是假的。
    pub conflicts: Vec<String>,
    /// 有没有接入点覆盖文件（`secrets/ilink_base_url`）。
    ///
    /// 只用来显示「接入点被改过」——**不读内容**（那是 token 同级的东西，
    /// 没必要往 IPC 上送）。
    pub custom_base_url: bool,
}

/// 扫 `profiles/*/secrets/ilink_bot_token`，回答「谁绑着」。
///
/// # ⚠️ 为什么不调 `secrets::resolve`
///
/// 跟 `start_weixin_loops` 同一个理由（那段注释在 `agent_cmds.rs:2105`）：
/// `resolve` 会兜底到公共层 ⇒ 每个 agent 都「持有」同一把钥匙 ⇒
/// 「一个微信只能绑一个伙伴」当场失效。
fn scan_bind_state() -> Result<WeixinBindState, String> {
    let root = legion_core::default_profiles_root();
    let profiles = FsProfileStore::new(root).list().map_err(|e| {
        format!(
            "列不出伙伴（{}）：{e}",
            legion_core::default_profiles_root().display()
        )
    })?;

    let mut holders: Vec<String> = Vec::new();
    let mut custom_base_url = false;
    for p in &profiles {
        let path = p.home.join(legion_mail_weixin::TOKEN_FILE_NAME);
        match std::fs::read_to_string(&path) {
            Ok(raw) => {
                if !raw.trim().is_empty() {
                    holders.push(p.id.clone());
                    if p.home
                        .join(legion_mail_weixin::BASE_URL_FILE_NAME)
                        .is_file()
                    {
                        custom_base_url = true;
                    }
                }
            }
            // 没这个文件 = 这个伙伴没登录过微信。正常。
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            // ⚠️ 读不了 ≠ 没登录。静默跳过会让「权限坏了」显示成「谁都没绑」，
            //    于是用户去扫一次，把好好的 token 覆盖掉。
            Err(e) => return Err(format!("读 {} 失败：{e}", path.display())),
        }
    }

    Ok(match holders.len() {
        0 => WeixinBindState {
            owner: None,
            conflicts: Vec::new(),
            custom_base_url: false,
        },
        1 => WeixinBindState {
            owner: Some(holders.remove(0)),
            conflicts: Vec::new(),
            custom_base_url,
        },
        _ => WeixinBindState {
            owner: None,
            conflicts: holders,
            custom_base_url,
        },
    })
}

/// 前端问「现在谁绑着」。
///
/// 每次打开通信 tab 都调一次 —— 判据是「文件在谁家」而不是「界面上次怎么显示」。
#[tauri::command]
pub async fn weixin_bind_state() -> Result<WeixinBindState, String> {
    scan_bind_state()
}

// ─────────────────────── 会话登记（为了能取消） ───────────────────────

/// `loginId` → 取消旗标。
///
/// ⚠️ 为什么必须有：`poll()` 一次最长阻塞 35 秒（长轮询）。用户关掉对话框之后
/// 那个线程还在轮询，最长要等二维码过期（约 2 分钟）才自己退出。
/// 没有取消 = 用户点了三次「连接」就三个线程在打上游，而它们**都还活着**。
fn sessions() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static S: OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 一次会话的 id。
///
/// ⚠️ 不用 `uuid`（壳里没这个依赖，为一行字加一个 crate 不值得）。
/// 判据只要「同一个进程里不撞」：纳秒时间戳 + 一个自增数。
fn next_login_id() -> String {
    use std::sync::atomic::AtomicU64;
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("wx-{t}-{n}")
}

// ─────────────────────── 登录 ───────────────────────

/// 前端要的东西：这一次会话的 id。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginStarted {
    pub login_id: String,
}

/// 开一次登录。
///
/// # 返回之后发生什么
///
/// 所有进展都走 [`EVENT`] 事件，`payload.kind` 区分：
///
/// ```text
/// qr       { qrcode, content }        ← content 是 **URL**，前端要自己编码成二维码
/// status   { status }                 ← wait / scaned / expired / bindedRedirect / needVerifyCode
/// done     { agentId, userId, botId, needsRestart }   ← token 已落盘
/// error    { message }
/// ```
///
/// # ⚠️ 为什么用线程而不是 async
///
/// `LoginClient::poll` 是**同步阻塞**的（它内部 `block_on`）。放进 async 命令里
/// 会把 tokio 的工作线程摁住 35 秒 —— 那段时间同一个 runtime 上的别的命令都卡。
///
/// # ⚠️ `agent_id` 必须先存在
///
/// 落盘路径是从 `FsProfileStore.list()` 里查出来的那个 `p.home`，**不是**
/// `profiles_root.join(agent_id)`。后者会被 `agent_id = "../.."` 穿越出去。
#[tauri::command]
pub async fn weixin_login_start(app: AppHandle, agent_id: String) -> Result<LoginStarted, String> {
    // ① 先确认这个伙伴真的存在，拿到它的 home。
    let root = legion_core::default_profiles_root();
    let profiles = FsProfileStore::new(root)
        .list()
        .map_err(|e| format!("列不出伙伴：{e}"))?;
    let home = profiles
        .iter()
        .find(|p| p.id == agent_id)
        .map(|p| p.home.clone())
        .ok_or_else(|| format!("没有这个伙伴：{agent_id}"))?;

    // ② 已经有别人绑着了 ⇒ 直接拒，让前端去显示「已由 X 绑定」。
    //
    //    ⚠️ 不在这里做「自动解绑再绑」：那等于用户点一下就把别人的号挪走了，
    //       而界面上可能只是显示着「小月」的名字。转移必须是**显式的另一步**。
    let st = scan_bind_state()?;
    if !st.conflicts.is_empty() {
        return Err(format!(
            "有 {} 个伙伴都存着微信 token（{}）—— 一个微信只能绑一个，先删掉多余的",
            st.conflicts.len(),
            st.conflicts.join("、")
        ));
    }
    if let Some(owner) = st.owner {
        if owner != agent_id {
            return Err(format!(
                "微信已经绑给「{owner}」了。要改绑到这个伙伴，先去「{owner}」那里断开连接"
            ));
        }
    }

    let login_id = next_login_id();
    let flag = Arc::new(AtomicBool::new(false));
    sessions()
        .lock()
        .map_err(|_| "登录会话表被毒化了".to_string())?
        .insert(login_id.clone(), Arc::clone(&flag));

    let id_for_thread = login_id.clone();
    std::thread::Builder::new()
        .name(format!("weixin-login-{login_id}"))
        .spawn(move || {
            run_login(app, id_for_thread, agent_id, home, flag);
        })
        .map_err(|e| format!("起登录线程失败：{e}"))?;

    Ok(LoginStarted { login_id })
}

/// 线程里的全流程：要二维码 → 轮询 → 成功落盘。
///
/// 每一步的结果都 emit 出去，**出错也 emit**（不 `return Err` —— 这里没有调用方
/// 能接住它了，静默退出等于用户对着转圈等到天荒地老）。
fn run_login(
    app: AppHandle,
    login_id: String,
    agent_id: String,
    home: std::path::PathBuf,
    cancelled: Arc<AtomicBool>,
) {
    let emit = |payload: serde_json::Value| {
        // ⚠️ emit 失败只有一种原因：窗口已经关了。那时候「发不出去」是正常的，
        //    但不是静默的理由 —— 落一行日志，免得以后查「为什么用户没看到提示」。
        if let Err(e) = app.emit(EVENT, payload) {
            eprintln!("[weixin] 登录事件发不出去（窗口关了？）：{e}");
        }
    };
    let send = |kind: &str, extra: serde_json::Value| {
        let mut v = serde_json::json!({ "loginId": login_id, "kind": kind });
        if let Some(obj) = v.as_object_mut() {
            if let Some(extra) = extra.as_object() {
                for (k, val) in extra {
                    obj.insert(k.clone(), val.clone());
                }
            }
        }
        emit(v);
    };

    let client = match legion_mail_weixin::LoginClient::new() {
        Ok(c) => c,
        Err(e) => {
            send("error", serde_json::json!({ "message": e }));
            return;
        }
    };

    let ticket = match client.fetch_qr() {
        Ok(t) => t,
        Err(e) => {
            send("error", serde_json::json!({ "message": e }));
            return;
        }
    };
    send(
        "qr",
        serde_json::json!({ "qrcode": ticket.qrcode, "content": ticket.content }),
    );

    loop {
        if cancelled.load(Ordering::Relaxed) {
            send("cancelled", serde_json::json!({}));
            return;
        }

        let outcome = match client.poll(&ticket.qrcode) {
            Ok(o) => o,
            Err(e) => {
                send("error", serde_json::json!({ "message": e }));
                return;
            }
        };

        match outcome {
            legion_mail_weixin::PollOutcome::Waiting => {
                std::thread::sleep(legion_mail_weixin::LoginClient::POLL_GAP);
            }
            legion_mail_weixin::PollOutcome::Scanned => {
                send("status", serde_json::json!({ "status": "scaned" }));
                std::thread::sleep(legion_mail_weixin::LoginClient::POLL_GAP);
            }
            legion_mail_weixin::PollOutcome::Expired => {
                send("status", serde_json::json!({ "status": "expired" }));
                return;
            }
            legion_mail_weixin::PollOutcome::AlreadyBound => {
                send("status", serde_json::json!({ "status": "bindedRedirect" }));
                return;
            }
            legion_mail_weixin::PollOutcome::NeedVerifyCode => {
                // ⚠️ 已知缺口：UI 没有验证码输入框。显式告诉用户，别让他对着转圈。
                send("status", serde_json::json!({ "status": "needVerifyCode" }));
                return;
            }
            legion_mail_weixin::PollOutcome::Unknown(s) => {
                send(
                    "status",
                    serde_json::json!({ "status": "unknown", "raw": s }),
                );
                return;
            }
            legion_mail_weixin::PollOutcome::Confirmed(creds) => {
                match write_credentials(&home, &creds) {
                    Ok(()) => {
                        // ⭐ 先告诉前端「在让它生效」—— 热重载要 join 一轮长轮询，
                        //    最坏几十秒。不说的话，前端会以为扫完就全好了。
                        send("status", serde_json::json!({ "status": "applying" }));

                        // ⚠️ 已经在 `weixin-login-*` 自己的线程上了，直接阻塞没问题。
                        let applied = apply_now(&app);
                        let (needs_restart, apply_error) = match &applied {
                            Applied::Ok(_) => (false, None),
                            Applied::Failed(why) => (true, Some(why.clone())),
                        };
                        send(
                            "done",
                            serde_json::json!({
                                "agentId": agent_id,
                                "userId": creds.user_id,
                                "botId": creds.bot_id,
                                // ⚠️ 只在**热生效失败**时才为 true —— 那时候真的得重启。
                                "needsRestart": needs_restart,
                                "applyError": apply_error,
                            }),
                        );
                    }
                    Err(e) => send("error", serde_json::json!({ "message": e })),
                }
                return;
            }
        }
    }
}

/// 把凭据落盘。
///
/// # 写两个文件，不写第三个
///
/// | 文件 | 写不写 | 为什么 |
/// |---|---|---|
/// | `secrets/ilink_bot_token` | ✅ | 装配层读它 |
/// | `secrets/ilink_base_url` | 只有非默认值才写 | `config.rs` 的消费侧已接好（`parse_base_url`）|
/// | bot_id / user_id | ❌ | **今天没有任何消费方**。写一个没人读的文件，等于把「未实现」藏进一个看起来完整的结构 |
///
/// ⚠️ 上游给的 `base_url` 跟默认值**一样**时不写文件：写下去之后哪天默认值变了，
/// 老机器还钉在旧的接入点上，而日志里只有一句「用了文件里的地址」。
fn write_credentials(
    home: &std::path::Path,
    creds: &legion_mail_weixin::LoginCredentials,
) -> Result<(), String> {
    let secrets = home.join("secrets");
    std::fs::create_dir_all(&secrets).map_err(|e| format!("建 {} 失败：{e}", secrets.display()))?;

    let token_path = home.join(legion_mail_weixin::TOKEN_FILE_NAME);
    std::fs::write(&token_path, &creds.token)
        .map_err(|e| format!("写 {} 失败：{e}", token_path.display()))?;

    let base_url_path = home.join(legion_mail_weixin::BASE_URL_FILE_NAME);
    match creds.base_url.as_deref().map(str::trim) {
        Some(u)
            if !u.is_empty() && u.trim_end_matches('/') != legion_mail_weixin::DEFAULT_BASE_URL =>
        {
            std::fs::write(&base_url_path, u.trim_end_matches('/'))
                .map_err(|e| format!("写 {} 失败：{e}", base_url_path.display()))?;
        }
        _ => {
            // 跟默认值一样 / 上游没给 ⇒ **删掉**可能存在的旧覆盖文件。
            //
            // ⚠️ 不删的话：上一把 token 指向的是别的接入点，这一把是默认的，
            //    而文件还在 ⇒ 新 token 打到旧接入点上，报的错是「认证失败」，
            //    看起来像 token 坏了。
            if base_url_path.is_file() {
                std::fs::remove_file(&base_url_path)
                    .map_err(|e| format!("删 {} 失败：{e}", base_url_path.display()))?;
            }
        }
    }
    Ok(())
}

/// 从 `AppHandle` 里取 agent 服务，把微信循环停干净再起一遍。
///
/// ⚠️ **阻塞**（最长一个 `poll()` 周期，iLink 实测 18 秒、内层超时 45 秒）。
/// 只能在后台线程调 —— 见 [`spawn_reload`]。
fn apply_now(app: &AppHandle) -> Applied {
    use tauri::Manager as _;

    // ⚠️ 先把 `Arc` 克隆出来再调：`reload_weixin_loops` 会阻塞几十秒，
    //    不该让 `State` 的借用活那么久。
    let svc = {
        let st = app.state::<crate::agent_cmds::AgentState>();
        match st.inner().get() {
            Ok(s) => Arc::clone(s),
            Err(why) => return Applied::Failed(why),
        }
    };

    match svc.reload_weixin_loops() {
        Ok(owner) => Applied::Ok(owner),
        Err(why) => Applied::Failed(why),
    }
}

/// 把「停旧循环 + 起新循环」丢到后台线程，跑完 emit [`APPLIED_EVENT`]。
///
/// # ⚠️ 只有**解绑**走这里
///
/// | 调用点 | 在什么线程上 | 怎么调它 |
/// |---|---|---|
/// | 扫码成功 | `weixin-login-*`（自己起的） | **直接 `apply_now`** —— 它本来就不在主线程，而且结果要写进 `done` 事件 |
/// | 解绑 | **tokio worker** | 走这里 —— 直接阻塞会几十秒内把同一个 runtime 上别的命令全挂住 |
///
/// ⚠️ 扫码那条不能改成走这里：它是“发出去就不管”，拿不到结果；而 `done`
///    里必须带上「到底生没生效」。
fn spawn_reload(app: &AppHandle) -> Result<(), String> {
    let app = app.clone();
    std::thread::Builder::new()
        .name("weixin-reload".to_string())
        .spawn(move || {
            let payload = match apply_now(&app) {
                Applied::Ok(owner) => serde_json::json!({ "ok": true, "boundTo": owner }),
                Applied::Failed(why) => serde_json::json!({ "ok": false, "error": why }),
            };
            // emit 失败只有一种原因：窗口已经关了。不是静默的理由 ——
            // 否则「热生效到底成没成」就变成无迹可查。
            if let Err(e) = app.emit(APPLIED_EVENT, payload) {
                eprintln!("[weixin] 热重载结果发不出去（窗口关了？）：{e}");
            }
        })
        .map_err(|e| format!("起热重载线程失败：{e}"))
        // ⚠️ 丢掉的 `JoinHandle` **是故意的**：这是“发出去就不管”的后台任务，
        //    handler 里要的只是「线程起得来」，不是「等它跑完」。
        //    （对比：`mail_ingress` 的 handle 必须存 —— 那个 drop 会停循环。）
        .map(|_| ())
}

/// 取消一次登录。
///
/// 幂等：不存在的 `loginId` 直接返回成功（用户连点两次关闭不该报错）。
#[tauri::command]
pub async fn weixin_login_cancel(login_id: String) -> Result<(), String> {
    let guard = sessions()
        .lock()
        .map_err(|_| "登录会话表被毒化了".to_string())?;
    if let Some(flag) = guard.get(&login_id) {
        flag.store(true, Ordering::Relaxed);
    }
    Ok(())
}

/// 断开这个伙伴的微信绑定。
///
/// # ⚠️ 只删 token 文件，**不删 base_url**
///
/// 两个文件是同一次登录的产物，但语义不同：token 是「这个号」，base_url 是
/// 「这块网络怎么连到上游」。用户断开是「我不想让这个伙伴收微信了」，
/// 不是「我的网络环境变了」。删掉 base_url 下次登录会退回默认接入点 ——
/// 而那个环境可能连不通。
///
/// # ⚠️ 上游那边不会因此解绑
///
/// 我们只是删了本地文件。「上游认哪把 token」只在上游那里改得动，
/// 所以我们能做到的是「本机不再用它」。这句话必须让用户知道 ——
/// 否则他以为「断开 = 我的微信不再绑在这个软件上」。
#[tauri::command]
pub async fn weixin_unbind(app: AppHandle, agent_id: String) -> Result<(), String> {
    let root = legion_core::default_profiles_root();
    let profiles = FsProfileStore::new(root)
        .list()
        .map_err(|e| format!("列不出伙伴：{e}"))?;
    let home = profiles
        .iter()
        .find(|p| p.id == agent_id)
        .map(|p| p.home.clone())
        .ok_or_else(|| format!("没有这个伙伴：{agent_id}"))?;

    let path = home.join(legion_mail_weixin::TOKEN_FILE_NAME);
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(format!("删 {} 失败：{e}", path.display())),
    }

    // ⭐ **删了文件就热重载**：不重载的话，正在跑的那套循环还拿着刚才那把
    //    token 在收发 —— 界面上写「已断开」，实际消息还在跑，这是最坏的形状。
    //
    // ⚠️ 走后台线程（关 join 几十秒），所以这里是**“已开始”而不是“已生效”**：
    //    真正的结果走 `weixin:applied` 事件。文件已经删了，UI 现在就能刷到「未绑定」。
    spawn_reload(&app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 坏的接入点网址**不该被写进文件**。
    ///
    /// 这条测的是 `write_credentials` 的那个比较：上游给的 base_url
    /// 跟默认值只差一个尾斜杠时，不该当成「自定义接入点」写下去。
    #[test]
    fn default_base_url_with_trailing_slash_is_not_persisted() {
        let dir = std::env::temp_dir().join(format!("wx-creds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let creds = legion_mail_weixin::LoginCredentials {
            token: "tok".to_string(),
            base_url: Some(format!("{}/", legion_mail_weixin::DEFAULT_BASE_URL)),
            bot_id: Some("b".to_string()),
            user_id: Some("u".to_string()),
        };
        write_credentials(&dir, &creds).unwrap();

        assert!(
            dir.join(legion_mail_weixin::TOKEN_FILE_NAME).is_file(),
            "token 要写"
        );
        assert!(
            !dir.join(legion_mail_weixin::BASE_URL_FILE_NAME).is_file(),
            "跟默认值一样就不该写覆盖文件"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 真的不一样的接入点要写，而且**尾斜杠要削掉**。
    ///
    /// 尾斜杠不削的话 `format!("{base_url}{endpoint}")` 会拼出 `//`，
    /// 有些网关对它直接 404 —— 而那 404 长得像「接口没了」。
    #[test]
    fn custom_base_url_is_persisted_without_trailing_slash() {
        let dir = std::env::temp_dir().join(format!("wx-creds2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let creds = legion_mail_weixin::LoginCredentials {
            token: "tok".to_string(),
            base_url: Some("https://other.example.com/".to_string()),
            bot_id: None,
            user_id: None,
        };
        write_credentials(&dir, &creds).unwrap();

        let got =
            std::fs::read_to_string(dir.join(legion_mail_weixin::BASE_URL_FILE_NAME)).unwrap();
        assert_eq!(got, "https://other.example.com");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 这次登录给的是默认接入点 ⇒ 上一次留下的覆盖文件要**被删掉**。
    ///
    /// ⚠️ 不删的症状：新 token 打到旧接入点上，报「认证失败」——
    /// 看起来像 token 坏，其实是地址对不上。
    #[test]
    fn stale_base_url_is_removed_when_new_login_uses_default() {
        let dir = std::env::temp_dir().join(format!("wx-creds3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("secrets")).unwrap();

        let stale = dir.join(legion_mail_weixin::BASE_URL_FILE_NAME);
        std::fs::write(&stale, "https://old.example.com").unwrap();
        assert!(stale.is_file());

        let creds = legion_mail_weixin::LoginCredentials {
            token: "tok".to_string(),
            base_url: None,
            bot_id: None,
            user_id: None,
        };
        write_credentials(&dir, &creds).unwrap();

        assert!(!stale.is_file(), "旧覆盖文件必须删掉");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `loginId` 不重复。
    ///
    /// 判据很弱但够用：同一进程里连着生成一万个必须全不撞。
    /// ⚠️ 不用 uuid 是省一个依赖，不是省判断。
    #[test]
    fn login_ids_do_not_collide() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..10_000 {
            assert!(seen.insert(next_login_id()), "loginId 撞了");
        }
    }
}
