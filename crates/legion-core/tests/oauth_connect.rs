//! **阶段 3a-1 的判据**：授权那台状态机（`AuthCoordinator`）。
//!
//! # 这一层为什么不能只在单测里摆个假的
//!
//! 它管的全是**时间**和**线程**：谁先谁后、超时算谁的、换代之后旧线程还能不能写。
//! 这些错法在 mock 里一个都看不见 —— 而且它们的症状长得像「界面偶尔卡一下」：
//!
//! | 错法 | mock 里 | 真机上 |
//! |---|---|---|
//! | 「已连接」存内存副本 | 看不出来 | 文件和内存不一致时界面信错的那个 |
//! | 文件读不出来退化成「没登录」 | 看不出来 | 用户白跑一趟重新授权，真相永不出现 |
//! | 连点两下各起一条线程 | 看不出来 | 两个端口、两次注册，回调只打中一条 |
//! | 换代没做 | 看不出来 | 超时很久的旧线程盖掉新一次授权的结果 |
//!
//! ⇒ 这里起**真 TCP 假 AS**（完整发现链：PRM → AS 元数据 → 注册 → 换 token，
//! 并且独立验 S256），真的起后台线程，真的按秒等。

mod support;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use support::*;

use legion_core::domain::scope::Scope;
use legion_core::mcp::oauth::connect::{AuthCoordinator, AuthState, Stage};
use legion_core::paths::Roots;

// ==================== 小工具 ====================

/// 轮询到状态满足条件（或超时）。
///
/// ⚠️ 传进来的条件必须**只依赖可观察状态**（不含 Sleep 次数）。
/// 这里 20ms 一次、最长 10 秒 —— 后台线程跑的是真网络活。
fn wait_for(
    coord: &AuthCoordinator,
    roots: &Roots,
    scope: &Scope,
    id: &str,
    pred: impl Fn(&AuthState) -> bool,
    what: &str,
) -> AuthState {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let st = coord.status(roots, scope, id);
        if pred(&st) {
            return st;
        }
        if Instant::now() > deadline {
            panic!("等「{what}」超时，最后的状态是 {st:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn pending_url(st: &AuthState) -> Option<String> {
    match st {
        AuthState::Pending { auth_url, .. } => Some(auth_url.clone()),
        _ => None,
    }
}

/// 替用户在浏览器里点「同意」：把 code 绑到 URL 里的挑战上，再跳回调。
///
/// ⚠️ 走的是**真 TCP** —— 回调那一跳必须真的连到监听端口，
/// 不然「端口对不对」这条判据就白验了。
fn consent(as_: &FakeFullAs, auth_url: &str, code: &str) -> (u16, String) {
    let challenge = q(auth_url, "code_challenge");
    assert!(!challenge.is_empty(), "授权 URL 里没有 PKCE 挑战");
    as_.issue(code, &challenge);

    let state = q(auth_url, "state");
    let redirect = q(auth_url, "redirect_uri");
    let port: u16 = redirect
        .rsplit(':')
        .next()
        .and_then(|p| p.split('/').next())
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("redirect_uri 里抠不出端口：{redirect}"));
    http_get(
        &format!("127.0.0.1:{port}"),
        &format!("/callback?code={code}&state={state}"),
    )
}

fn coord() -> AuthCoordinator {
    AuthCoordinator::new()
}

// ==================== 判据 ====================

/// **判据 3a-1**：发起之后界面**能拿到地址**，而且那个地址是假 AS 给的。
///
/// 这条看起来最像废话（`begin` 本来就返回 URL），但它守的是「两段式」的**那段缝**：
/// 地址必须在**用户点头之前**就出现在状态里 —— 否则界面没有任何东西可以交给浏览器。
#[test]
fn 发起之后界面拿得到要去点的地址() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = coord();

    let first = c.begin(&roots, &scope, "srv", &as_.prm_url());
    assert_eq!(
        first,
        AuthState::Starting,
        "`begin` 只该**立刻**报「正在准备」，不许在 IPC 线程里等网络"
    );

    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "等到有地址",
    );

    let url = pending_url(&st).unwrap();
    assert!(
        url.starts_with(&format!("{}/authorize?", as_.base)),
        "地址该指向假 AS 的 /authorize，实际 {url}"
    );
    assert!(!q(&url, "code_challenge").is_empty(), "必须带 PKCE 挑战");
    assert!(!q(&url, "state").is_empty(), "必须带 state");
    match st {
        AuthState::Pending {
            expires_in_secs, ..
        } => assert!(
            expires_in_secs > 200,
            "5 分钟的上限，刚发起时剩余秒数该很大，实际 {expires_in_secs}"
        ),
        _ => unreachable!(),
    }
}

/// **判据 1（盘是唯一真相）**：授权成功后状态是「已连接」，而且它**真的在读盘**。
///
/// ## 怎么分辨「读盘」和「内存里存了个 true」
///
/// 成功之后把文件删掉，再问一次：
///
/// - 读盘 ⇒ 变成 `Idle`（盘上确实没有了）；
/// - 存内存标记 ⇒ 仍然说「已连接」—— 而文件已经没了，用户下次启动会莫名其妙
///   回到「要登录」，界面上却一直显示连着的。
#[test]
fn 已连接是读盘读出来的_不是内存里记的() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = coord();

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "等到有地址",
    );
    let url = pending_url(&st).unwrap();
    let (code, _) = consent(&as_, &url, "CODE-1");
    assert_eq!(code, 200, "回调那一页该是 2xx");

    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Connected { .. }),
        "等到已连接",
    );
    match st {
        AuthState::Connected { expires_at } => {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_secs() as i64;
            let at = expires_at.expect("假 AS 给了 expires_in，这里必须有绝对时刻");
            assert!(
                at > now + 3000,
                "expires_at 该是**绝对**时刻（约 1 小时后），实际 {at} vs now {now}"
            );
        }
        _ => unreachable!(),
    }

    // ★ 反控：删掉落盘记录，状态必须**跟着变**
    let dir = legion_core::mcp::oauth::store::dir_for(&roots, &scope);
    let path = dir.join("srv");
    assert!(path.exists(), "成功之后该有落盘文件：{}", path.display());
    std::fs::remove_file(&path).unwrap();

    assert_eq!(
        c.status(&roots, &scope, "srv"),
        AuthState::Idle,
        "文件都没了还说「已连接」⇒ 这个状态不是读盘读出来的"
    );
}

/// **判据 3**：`Pending` 期间再点一次，返回同一个地址，**不重新注册、不换端口**。
///
/// 用户连点两下是必然事件。重做的代价不只是多注册一个 client：
/// 两条线程会同时等回调，而用户那次回调只会打中**其中一条** ——
/// 另一条一直等到超时，然后把它自己那个失败写进状态里。
#[test]
fn 连点两下只有一次注册_地址也不变() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = coord();

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "等到有地址",
    );
    let url1 = pending_url(&st).unwrap();

    let again = c.begin(&roots, &scope, "srv", &as_.prm_url());
    assert_eq!(
        pending_url(&again).as_deref(),
        Some(url1.as_str()),
        "第二次点击必须返回**同一个**地址（幂等），实际 {again:?}"
    );

    // 给它足够的时间去犯错（如果实现真的又发起了一次，注册计数会立刻涨）。
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(
        as_.registers(),
        1,
        "连点两下只该注册 1 个 client（实际 {}）—— 第二次点击不该重新走发现链",
        as_.registers()
    );

    // 正控：这一次回调仍然收得到 ⇒ 上面那个「1」不是「压根没注册」
    let (status, _) = consent(&as_, &url1, "CODE-2");
    assert_eq!(status, 200);
    wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Connected { .. }),
        "等到已连接",
    );
}

/// **判据 2（文件坏了 ≠ 没登录）**：落盘记录被改坏之后，状态必须说「存储出问题」。
///
/// ⚠️ 这是这一层最贵的一条：退化成 `Idle` 的话，界面会说「还没连接」，
/// 用户去点连接、重新授权 —— 一切看起来都正常，而真相（文件坏了 / 权限不对）
/// 一次都没被说出来。
#[test]
fn 落盘记录坏了_要说存储坏了_不许说没登录() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let dir = legion_core::mcp::oauth::store::dir_for(&roots, &scope);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("srv"), "{ 这不是 json").unwrap();

    let c = coord();
    match c.status(&roots, &scope, "srv") {
        AuthState::Failed { stage, message, .. } => {
            assert_eq!(stage, Stage::Store, "该断在存储那一步");
            assert!(
                message.contains("凭据") || message.contains("token") || message.contains("读"),
                "文案得说出是凭据/存储的事，实际：{message}"
            );
        }
        other => panic!("读不出来不能报成「没登录」，实际 {other:?}"),
    }
}

/// **判据 4（换代）**：等用户超时之后，**再点一次能真的重新发起**。
///
/// 两件事一起验：
/// 1. 超时变成 `Failed{Waiting, retryable: true}`（人没走完，值得再点）；
/// 2. 再点一次会走完整流程（注册计数 1 → 2），拿到一个**新端口**的地址。
///
/// ⚠️ 2 是 1 的反控：只验「超时后报失败」的话，一个「永远超时」的实现也是绿的。
#[test]
fn 等用户超时之后_再点一次能重新发起() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    // 把「等用户」缩到 400ms —— 生产是 5 分钟，那在一个用例里等不起。
    let c = AuthCoordinator::new().with_callback_timeout(Duration::from_millis(400));

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "等到有地址",
    );
    let url1 = pending_url(&st).unwrap();

    // 谁都不去点 → 到点该说「等你等超时了」，而且**可重试**
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Failed { .. }),
        "等到超时",
    );
    match &st {
        AuthState::Failed {
            stage,
            retryable,
            message,
        } => {
            assert_eq!(*stage, Stage::Waiting, "这是「人没点完」，不是对方的故障");
            assert!(*retryable, "人没点完当然该允许再点一次：{message}");
        }
        _ => unreachable!(),
    }

    // ★ 反控：再点一次必须**真的**重新发起，而不是把那个失败状态回给用户
    let again = c.begin(&roots, &scope, "srv", &as_.prm_url());
    assert_eq!(again, AuthState::Starting, "重试该重新进入「正在准备」");
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "重试之后等到有地址",
    );
    let url2 = pending_url(&st).unwrap();
    assert_ne!(
        q(&url1, "redirect_uri"),
        q(&url2, "redirect_uri"),
        "重试该绑一个新端口（旧的那个已经关掉了）"
    );
    assert_eq!(
        as_.registers(),
        2,
        "重试要重新注册一次（每个端口一个 client）"
    );
}

/// **判据：用户点了「不同意」≠ 故障**。
///
/// 这条判的是「下一步该说什么」：`access_denied` 用户自己选的，
/// 文案不能是「出错了，报给开发者」，也不能说成「对方不认我们」。
#[test]
fn 用户点了不同意_说是等他那侧没走完() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = coord();

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "等到有地址",
    );
    let url = pending_url(&st).unwrap();

    // 浏览器带着 error 回来（RFC 6749 §4.1.2.1）
    let state = q(&url, "state");
    let redirect = q(&url, "redirect_uri");
    let port: u16 = redirect
        .rsplit(':')
        .next()
        .and_then(|p| p.split('/').next())
        .and_then(|p| p.parse().ok())
        .unwrap();
    let (status, _) = http_get(
        &format!("127.0.0.1:{port}"),
        &format!("/callback?error=access_denied&error_description=nope&state={state}"),
    );
    assert!(status >= 200, "浏览器那页总得有个响应，实际 {status}");

    match wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Failed { .. }),
        "等到失败",
    ) {
        AuthState::Failed {
            stage,
            retryable,
            message,
        } => {
            assert_eq!(stage, Stage::Waiting);
            assert!(retryable, "用户点错了，当然该能再点一次");
            assert!(
                message.contains("access_denied")
                    || message.contains("不同意")
                    || message.contains("取消"),
                "文案该说清是「没同意」这件事，实际：{message}"
            );
        }
        other => panic!("实际 {other:?}"),
    }
}

/// **授权成功要通知边界一次**（顺序：先落盘、后通知）。
///
/// 边界那个回调在 tauri 里就是「重新连这个 server」。通知早了（落盘之前）
/// 的话，重连读到的还是旧记录 —— 界面上会闪一下「仍要登录」再变好。
#[test]
fn 成功之后通知边界一次_而且是落盘之后() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let calls: Arc<Mutex<Vec<(String, bool)>>> = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&calls);
    let dir_probe = legion_core::mcp::oauth::store::dir_for(&roots, &scope);

    let c = AuthCoordinator::new().with_notify(Arc::new(move |id: &str| {
        // 通知**那一刻**盘上已经有记录了 —— 这是「先落盘再通知」的判据。
        let landed = dir_probe.join(id).exists();
        sink.lock().unwrap().push((id.to_string(), landed));
    }));

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "等到有地址",
    );
    let url = pending_url(&st).unwrap();
    consent(&as_, &url, "CODE-3");
    wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Connected { .. }),
        "等到已连接",
    );

    let got = calls.lock().unwrap().clone();
    assert_eq!(got.len(), 1, "成功只该通知一次，实际 {got:?}");
    assert_eq!(got[0].0, "srv", "通知要带上 server id");
    assert!(
        got[0].1,
        "通知发出的那一刻盘上必须已经有记录（否则重连会读到旧的）"
    );
}

/// **断开之后，在飞的那条旧线程不许把状态写回来**。
///
/// 这是这条的主判据：断开之后旧线程还活着（它还在等回调，最长 5 分钟），
/// 它超时那一刻会想写一个 `Failed`。如果它写进去了，界面会在「未连接」和
/// 「授权失败」之间跳 —— 用户根本不知道自己在哪个状态。
///
/// ⚠️ 这时候盘上**还没有**记录（授权没走完），所以 `disconnect` 返回 `false`
/// —— 那不是失败，是幂等（同 `store::clear` 的语义）。
#[test]
fn 断开之后_在飞那条线程不许把状态写回来() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let notes = Arc::new(AtomicUsize::new(0));
    let n2 = Arc::clone(&notes);
    let c = AuthCoordinator::new()
        .with_callback_timeout(Duration::from_millis(600))
        // ⚠️ 宽限设成 0：这条要**亲眼看见**旧线程超时之后试图写状态那一下。
        //    生产是 15 秒宽限（让看门狗成为第一道响应），在这里会把
        //    「旧线程什么时候失败」推到 15 秒之后 —— 那这段就观测不到了。
        .with_callback_grace(Duration::from_millis(0))
        .with_notify(Arc::new(move |_: &str| {
            n2.fetch_add(1, Ordering::SeqCst);
        }));

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "等到有地址",
    );

    let outcome = c.disconnect(&roots, &scope, "srv").expect("断开不该报错");
    assert!(
        !outcome.removed,
        "这时候还一份记录都没有 ⇒ 返回 false 是幂等的正确语义，不是失败"
    );
    assert_eq!(c.status(&roots, &scope, "srv"), AuthState::Idle);
    assert_eq!(notes.load(Ordering::SeqCst), 1, "断开要通知一次（重连）");

    // 等那条线程自己超时（600ms）过去，再看状态 —— 它不许写回失败
    std::thread::sleep(Duration::from_millis(900));
    assert_eq!(
        c.status(&roots, &scope, "srv"),
        AuthState::Idle,
        "断开之后旧线程还活着，它超时那一刻不许把状态写回来"
    );
}

/// **判据：给前端的形状**（阶段 3a-2 的 IPC 就照这个发）。
///
/// ⚠️ 判的是**序列化出来的 JSON**，不是结构体 —— 字段名 `authUrl` /
/// `expiresInSecs` 是前后端唯一的那份契约，写错了前端就是 undefined
/// （而它不会报错，只会显示空白）。
#[test]
fn 状态序列化出来的形状() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = coord();

    let j = serde_json::to_value(c.status(&roots, &scope, "srv")).unwrap();
    assert_eq!(j, serde_json::json!({ "state": "idle" }), "实际 {j}");

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "等到有地址",
    );
    let j = serde_json::to_value(&st).unwrap();
    assert_eq!(j["state"], "pending");
    assert!(
        j["authUrl"].as_str().unwrap_or("").starts_with("http"),
        "authUrl 必须是那个能点的绝对地址，实际 {j}"
    );
    assert!(j["expiresInSecs"].as_u64().unwrap_or(0) > 0, "实际 {j}");
}

/// **断开真的删掉那条落盘记录**（上一条验的是「没记录时不报错」，这条验真删）。
///
/// ⚠️ 两条必须分开：合成一条的话，「`disconnect` 什么都不做直接返回 true」
/// 也能让上一条绿 —— 那就变成了「判据能被坏实现满足」。
#[test]
fn 断开真的删掉落盘记录() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = coord();

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "等到有地址",
    );
    let url = pending_url(&st).unwrap();
    consent(&as_, &url, "CODE-4");
    wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Connected { .. }),
        "等到已连接",
    );

    let dir = legion_core::mcp::oauth::store::dir_for(&roots, &scope);
    let path = dir.join("srv");
    assert!(path.exists(), "先得真有这份记录");

    assert!(
        c.disconnect(&roots, &scope, "srv").unwrap().removed,
        "这次真的有记录，该返回 true"
    );
    assert!(
        !path.exists(),
        "文件必须真被删掉，实际还在：{}",
        path.display()
    );
    assert_eq!(c.status(&roots, &scope, "srv"), AuthState::Idle);

    // 幂等：再断开一次不报错，返回 false
    assert!(!c.disconnect(&roots, &scope, "srv").unwrap().removed);
}

/// **断开发生在「正在准备」那一段时，那条线程不许把它变回「授权中」**。
///
/// 这段窗口是真的：用户点完连接、发现链还在跑（真机上是两三次 HTTPS 往返），
/// 他可能这时候就点了「断开」。如果那条线程收工后照样把 `Pending` 写进去，
/// 界面会永远停在「授权中」—— 而用户明明已经断开，他再点一次还会被幂等挡回去。
///
/// ⚠️ 这里持续观察一整段时间（而只不是看一眼）：状态要**一直**是 `Idle`。
#[test]
fn 断开之后再准备完成也不许变回授权中() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = AuthCoordinator::new().with_callback_timeout(Duration::from_millis(600));

    // `begin` 一返回就断开 —— 这时候后台线程几乎必然还在跑发现链。
    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let _ = c.disconnect(&roots, &scope, "srv").unwrap();
    assert_eq!(c.status(&roots, &scope, "srv"), AuthState::Idle);

    let deadline = Instant::now() + Duration::from_millis(900);
    while Instant::now() < deadline {
        let st = c.status(&roots, &scope, "srv");
        assert_eq!(
            st,
            AuthState::Idle,
            "断开之后，那条在跑的线程不许把它变回任何「在飞」状态"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// **对方的文档不对 ⇒ 断在「发现」，而且明确说「再点一次没用」**。
///
/// 这条判的是 `retryable` 的方向：一个把 `retryable` 恒写 `true` 的实现
/// 也能让「用户不同意」那条绿（那里本来就该能重试）。必须有一个
/// **不该重试**的样本，才分得清这个字段是判出来的还是编出来的。
#[test]
fn 对方文档不对_说清楚是发现那一步而且不该重试() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    // PRM 里没有 `authorization_servers` ⇒ 我们不猜（拿 MCP 的 origin 充数是错的做法）
    let as_ = FakeFullAs::start_with_prm(
        |_base| serde_json::json!({ "resource": "https://x.example/mcp" }),
    );
    let c = coord();

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    match wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Failed { .. }),
        "等到失败",
    ) {
        AuthState::Failed {
            stage,
            retryable,
            message,
        } => {
            assert_eq!(stage, Stage::Discovery, "该断在发现那一步");
            assert!(
                !retryable,
                "对方的文档不对，再点一次还是一样 —— 不许说「再试一次」：{message}"
            );
        }
        other => panic!("实际 {other:?}"),
    }
}

/// **「正在准备」卡住时，看门狗必须把它判死**。
///
/// 场景是真的：PRM 那个地址连得上但不回包（网关黑洞、对方进程卡死）。
/// 没有看门狗的话，界面会一直显示「授权中」，用户只能重启 ——
/// 而 `OauthHttp` 自己那条 10 秒超时还没到，这段时间里页面是死的。
#[test]
fn 准备阶段卡住_看门狗要判死不许一直授权中() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;

    // 一个只 listen、从不 accept 的端口：请求发得出去，永远等不到回包。
    let hole = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = hole.local_addr().unwrap().port();
    let prm = format!("http://127.0.0.1:{port}/.well-known/oauth-protected-resource");

    let c = AuthCoordinator::new()
        .with_starting_timeout(Duration::from_millis(120))
        .with_callback_timeout(Duration::from_secs(5));

    assert_eq!(c.begin(&roots, &scope, "srv", &prm), AuthState::Starting);

    // ⚠️ 上限 3 秒：HTTP 自己的超时是 10 秒，如果看门狗没生效，
    //    这里会一直等到 10 秒之后 —— 那正是「界面死了」的样子。
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match c.status(&roots, &scope, "srv") {
            AuthState::Failed {
                stage, retryable, ..
            } => {
                assert_eq!(stage, Stage::Internal, "这是我们这侧的状态坏了");
                assert!(!retryable, "状态坏了不该让用户再点一次");
                break;
            }
            other => {
                assert!(
                    Instant::now() < deadline,
                    "3 秒了还停在 {other:?} —— 看门狗没生效，界面会一直显示「授权中」"
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// **看门狗判死之后，仍然能重新发起**（不是把 id 永久锁死）。
///
/// ⚠️ 这条是上一条的反控：只验「卡住会报失败」的话，一个「一失败就再也
/// 起不来」的实现也是绿的 —— 而那种实现在真机上等于「这个 server 废了」。
#[test]
fn 看门狗判死之后还能重新发起() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();

    // 先让它卡在一个黑洞上，等看门狗判死
    let hole = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = hole.local_addr().unwrap().port();
    let bad = format!("http://127.0.0.1:{port}/.well-known/oauth-protected-resource");
    let c = AuthCoordinator::new()
        .with_starting_timeout(Duration::from_millis(120))
        .with_callback_timeout(Duration::from_secs(5));

    c.begin(&roots, &scope, "srv", &bad);
    wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| {
            matches!(
                s,
                AuthState::Failed {
                    stage: Stage::Internal,
                    ..
                }
            )
        },
        "等到看门狗判死",
    );

    // 换成真的假 AS 再点一次 —— 必须能走到「等你点」
    c.begin(&roots, &scope, "srv", &as_.prm_url());
    wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "重新发起之后等到有地址",
    );
}
