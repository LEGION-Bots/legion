//! **阶段 3a-3 的判据**：取消 / 撤销 / client 复用。
//!
//! # 这一单修的三件事，各自的最坏后果
//!
//! | 事 | 不修的后果 |
//! |---|---|
//! | `Pending` 的「取消」 | 用户关掉浏览器就得干等 5 分钟，界面上一个能点的东西都没有 |
//! | 断开时调撤销端点 | 我们这边「断开了」，对方账号里那个应用还挂着——**用户不知道去哪删** |
//! | client 与票分开存 | 每断开重连一次，授权服务器上就多一条匿名 `legion`（真机实测过） |
//!
//! # 为什么全部走真 TCP
//!
//! - 取消那条的关键是「**线程真的被打断了吗**」—— 打桩验不了，只能量时间；
//! - 撤销那条的关键是「**发出去的 form 里到底是哪个 token**」—— 只能看对方收到什么；
//! - client 复用那条的关键是「**有没有再打一次 `/register`**」—— 只能数对方的计数。
//!
//! ⇒ 这里一条都不 mock，起假 AS、起真后台线程、真的打网络。

mod support;

use std::time::{Duration, Instant};

use support::*;

use legion_core::domain::scope::Scope;
use legion_core::mcp::oauth::connect::{AuthCoordinator, AuthState, CancelOutcome};
use legion_core::mcp::oauth::error::OAuthError;
use legion_core::mcp::oauth::loopback::{CancelSignal, LoopbackListener};
use legion_core::mcp::oauth::revoke::Revocation;
use legion_core::mcp::oauth::store;
use legion_core::paths::Roots;

// ==================== 小工具 ====================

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

/// 从授权 URL 里抠出回环端口 —— 判「有没有复用同一个 redirect_uri」要用它。
fn redirect_port(auth_url: &str) -> u16 {
    let redirect = q(auth_url, "redirect_uri");
    redirect
        .rsplit(':')
        .next()
        .and_then(|p| p.split('/').next())
        .and_then(|p| p.parse().ok())
        .unwrap_or_else(|| panic!("redirect_uri 里抠不出端口：{redirect}"))
}

/// 替用户在浏览器里点「同意」。
fn consent(as_: &FakeFullAs, auth_url: &str, code: &str) -> (u16, String) {
    let challenge = q(auth_url, "code_challenge");
    assert!(!challenge.is_empty(), "授权 URL 里没有 PKCE 挑战");
    as_.issue(code, &challenge);
    let state = q(auth_url, "state");
    let port = redirect_port(auth_url);
    http_get(
        &format!("127.0.0.1:{port}"),
        &format!("/callback?code={code}&state={state}"),
    )
}

/// 走完整一次授权，直到「已连接」。
fn drive_to_connected(
    c: &AuthCoordinator,
    roots: &Roots,
    scope: &Scope,
    id: &str,
    as_: &FakeFullAs,
) {
    c.begin(roots, scope, id, &as_.prm_url());
    let st = wait_for(
        c,
        roots,
        scope,
        id,
        |s| matches!(s, AuthState::Pending { .. }),
        "拿到地址",
    );
    let url = pending_url(&st).expect("等到了 Pending 却没地址");
    consent(as_, &url, "CODE-1");
    wait_for(
        c,
        roots,
        scope,
        id,
        |s| matches!(s, AuthState::Connected { .. }),
        "连上",
    );
}

// ==================== 一、取消 ====================

/// **判据 3a-3-A**：取消之后界面回到「要登录」，**不是「授权失败」**。
///
/// ## 为什么这条最容易写错
///
/// 取消和超时在代码里都长成「那条线程返回了个东西」。压成同一支的话，
/// 用户主动停一下，界面上会多出一条待处理的失败（带「再点一次」的建议）——
/// 而他明明是自己不要了。
#[test]
fn 取消之后回到要登录而不是授权失败() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = AuthCoordinator::new();

    c.begin(&roots, &scope, "srv", &as_.prm_url());
    wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "拿到地址",
    );

    assert_eq!(
        c.cancel("srv"),
        CancelOutcome::Cancelled,
        "有一条在飞的授权，取消该返回 Cancelled"
    );
    assert_eq!(
        c.status(&roots, &scope, "srv"),
        AuthState::Idle,
        "取消之后该是「要登录」"
    );

    // ⚠️ 等一会儿再看 —— 那条线程要在这个窗口里收尾。
    //    不等的话，就算它稍后把 Failed 写进去，这条判据也已经绿了。
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(
        c.status(&roots, &scope, "srv"),
        AuthState::Idle,
        "取消之后那条线程收尾时不许把它翻成失败 —— 用户是自己不要了，不是出错了"
    );
}

/// **判据 3a-3-B**：取消要真的把「等回调」打断，而不是只改状态表。
///
/// ## 这条只能量时间
///
/// 「界面显示已取消」和「后台那条线程停了」是两件事。只做前一半的话，
/// 端口还占着、线程还活着，最多再等满 5 分钟。而**没有任何状态位能反映这一点** ——
/// 唯一的判据是：`wait` 到底多久返回。
///
/// 给 30 秒超时、第 80ms 按取消 ⇒ 真打断了就是毫秒级返回；没打断就是 30 秒。
/// 差距三个数量级，不可能看错。
#[test]
fn 取消真的把等回调那条线程打断了() {
    let listener = LoopbackListener::bind().expect("bind 失败");
    let cancel = CancelSignal::new();
    let c2 = cancel.clone();

    let h = std::thread::spawn(move || {
        let t0 = Instant::now();
        // 30 秒是「没人按取消时它该等多久」。真按了就不该等到它。
        let r = listener.wait("some-state", Duration::from_secs(30), &c2);
        (r, t0.elapsed())
    });

    std::thread::sleep(Duration::from_millis(80));
    cancel.cancel();

    let (r, elapsed) = h.join().expect("那条线程 panic 了");
    match r {
        Err(OAuthError::Cancelled) => {}
        other => panic!("取消之后该返回 Cancelled，实际 {other:?}"),
    }
    assert!(
        elapsed < Duration::from_secs(2),
        "取消之后过了 {elapsed:?} 才返回 —— 它没有被真的打断，\
         只是状态表上写着「已取消」而线程还在等那 30 秒"
    );
}

/// **判据 3a-3-C**：没在飞的时候取消是幂等的，且**不许**说成「取消了」。
///
/// ⚠️ 这条守的是「界面上那个按钮点第二下」：用户连点、或者点了取消又点了断开。
/// 把它报成 `Cancelled` 就等于谎报了一次动作。
#[test]
fn 没在飞的时候取消是幂等的() {
    let c = AuthCoordinator::new();
    assert_eq!(
        c.cancel("nobody"),
        CancelOutcome::NotInFlight,
        "什么都没有的时候取消，必须如实说「没东西可停」"
    );
}

// ==================== 二、撤销 ====================

/// **判据 3a-3-D**：断开时拿 **refresh_token** 去撤销，且 form 字段名对得上 RFC 7009。
///
/// ## 为什么非得是 refresh_token
///
/// 只撤 access token 的话，refresh token 还在 —— 对方随时能签新的，
/// 那等于没断开。而 `token_type_hint` 写错（比如写成 `refresh`）有些 AS 会忽略提示，
/// 于是它去解析一把 refresh token 当 access token，回 200 但什么都没撤。
/// 这两种错都**不会报错**，所以只能断言发出去的字节。
#[test]
fn 断开时拿_refresh_token_去撤销() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = AuthCoordinator::new();

    drive_to_connected(&c, &roots, &scope, "srv", &as_);
    let outcome = c.disconnect(&roots, &scope, "srv").expect("断开不该报错");

    assert_eq!(
        outcome.revocation,
        Revocation::Revoked,
        "假 AS 的撤销端点回 200，该判成 Revoked"
    );

    let sent = as_.revokes();
    assert_eq!(sent.len(), 1, "该发一次撤销请求，实际 {} 次", sent.len());
    assert_eq!(
        sent[0].get("token").map(String::as_str),
        Some("R-JOURNEY"),
        "\n撤的必须是 **refresh_token**（假 AS 发下来的那把是 R-JOURNEY）。\n\
         拿到：{:?}\n\
         ⇒ 撤 access token 的话，refresh token 还在，对方随时能签新票 —— 等于没断开",
        sent[0].get("token")
    );
    assert_eq!(
        sent[0].get("token_type_hint").map(String::as_str),
        Some("refresh_token"),
        "RFC 7009 的提示写错时，有些 AS 会默默解析失败还回 200"
    );
}

/// **判据 3a-3-E**：撤销成功之后，本地那张票也没了（两半都做了）。
#[test]
fn 撤销成功之后本地票也删了() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = AuthCoordinator::new();

    drive_to_connected(&c, &roots, &scope, "srv", &as_);
    let dir = store::dir_for(&roots, &scope);
    assert!(
        dir.join("srv").exists(),
        "先得真有那张票，不然后面删的是空气"
    );

    let outcome = c.disconnect(&roots, &scope, "srv").expect("断开不该报错");
    assert_eq!(outcome.revocation, Revocation::Revoked);
    assert!(outcome.removed, "这次真有记录，removed 该是 true");
    assert!(
        !dir.join("srv").exists(),
        "票文件必须真被删掉，实际还在：{}",
        dir.join("srv").display()
    );
    assert_eq!(c.status(&roots, &scope, "srv"), AuthState::Idle);
}

/// **判据 3a-3-F**：对方没声明撤销端点 ⇒ 如实说「撤不了」，但**照样断开**。
///
/// ## ⚠️ 两条都要断
///
/// 1. 我们**不许**拿 `token_endpoint` 顶上去猜（那会把一个撤销请求打到换 token
///    的端点上，对方要么 400，要么更糟：把它当成一次畸形换票）；
/// 2. 撤销不了**不能**让断开失败 —— 用户点了断开，本地就该清干净。
///
/// 只断第 2 条的话，一个「拿 token_endpoint 去猜」的实现照样绿（因为它也会返回
/// `NotAttempted`……不，它不会。但只断第 2 条确实放过了很多错法）。
#[test]
fn 对方没声明撤销端点时如实说撤不了但照样断开() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start_without_revocation();
    let c = AuthCoordinator::new();

    drive_to_connected(&c, &roots, &scope, "srv", &as_);
    let outcome = c.disconnect(&roots, &scope, "srv").expect("断开不该报错");

    match &outcome.revocation {
        Revocation::NotAttempted { detail } => {
            assert!(
                detail.contains("撤销端点"),
                "这句得说清是「没有撤销端点」，实际：{detail}"
            );
        }
        other => panic!("对方没声明撤销端点，不该报 {other:?}"),
    }
    assert!(outcome.removed, "撤销不了也得把本地票删掉");
    assert!(
        as_.revokes().is_empty(),
        "对方没给撤销端点 ⇒ 一次都不许发（拿 token_endpoint 顶上就是猜）"
    );
}

/// **判据 3a-3-G**：撤销被对方拒了，是 `Failed`，不是 `Revoked`；**但断开仍然成立**。
///
/// ⚠️ 这条守的是「静默失效」：撤销返回 500 而代码只看「请求发出去没报错」，
/// 就会报成成功 —— 用户以为撤了，实际对方那边还挂着。
#[test]
fn 撤销被对方拒了不能算成功() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    as_.set_revoke_status(500);
    let c = AuthCoordinator::new();

    drive_to_connected(&c, &roots, &scope, "srv", &as_);
    let outcome = c.disconnect(&roots, &scope, "srv").expect("断开不该报错");

    match &outcome.revocation {
        Revocation::Failed { detail } => {
            assert!(
                detail.contains("500"),
                "该把对方的状态码带出来，实际：{detail}"
            );
        }
        other => panic!("撤销端点回了 500，不该报 {other:?}"),
    }
    assert!(outcome.removed, "撤销失败不能让「断开」失败");
    assert!(!store::dir_for(&roots, &scope).join("srv").exists());
}

// ==================== 三、client 复用 ====================

/// **判据 3a-3-H**：取消 / 断开之后再连接，**不再注册一个新 client**。
///
/// ## 为什么拿 `/register` 的计数当判据
///
/// 「没有重复注册」这件事在本地磁盘上**看不出来**（旧的 client 记录被覆盖也是
/// 一条记录）。唯一的证据在对方那边：它收到了几次注册请求。
///
/// 真机背景：断开重连一次，Sentry 的授权列表里就多一条 `legion`。
#[test]
fn 断开之后再连接不重新注册_client() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as_ = FakeFullAs::start();
    let c = AuthCoordinator::new();

    // 第一次：走完发现链 + 注册
    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let st = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "第一次拿到地址",
    );
    let first_url = pending_url(&st).unwrap();
    let first_port = redirect_port(&first_url);
    assert_eq!(as_.registers(), 1, "第一次该注册一次");

    // 用户改主意了 —— 取消（client 记录留着）
    assert_eq!(c.cancel("srv"), CancelOutcome::Cancelled);
    // ⚠️ 等端口真的放开：复用 client 必须绑回同一个端口，
    //    因为 `redirect_uri` 里带着它，而 AS 逐字比对。
    std::thread::sleep(Duration::from_millis(250));

    // 第二次：应该复用
    c.begin(&roots, &scope, "srv", &as_.prm_url());
    let st2 = wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "第二次拿到地址",
    );
    let second_port = redirect_port(&pending_url(&st2).unwrap());

    assert_eq!(
        as_.registers(),
        1,
        "\n第二次连接又去注册了一个 client —— 这次连注册端点都被打了 {} 次。\n\
         ⇒ 用户在授权服务器的应用列表里会越堆越多（真机实测过一次一条）",
        as_.registers()
    );
    assert_eq!(
        first_port, second_port,
        "\n端口变了 ⇒ `redirect_uri` 也变了 ⇒ 复用那个 client_id 是错的。\n\
         复用与端口复用必须同时成立"
    );
}

/// **判据 3a-3-I**：换了授权服务器 ⇒ **不许**复用那个 client。
///
/// ## 这条守的是「拿别人的证件办事」
///
/// `client_id` 是**某个 AS** 注册给你的。换了一个 AS 之后，那个 id 在它那里
/// 不存在 —— 拿去拼授权 URL 只会换回一个 `invalid_client`，而用户看到的是
/// 「授权失败」加一堆看不懂的字。
///
/// ⚠️ 光「不复用」还不够：必须**重新注册**。所以判据是对方的计数=1，
/// 而不是「没出错」。
#[test]
fn 换了授权服务器就不复用那个_client() {
    let tmp = tempfile::tempdir().unwrap();
    let roots = Roots::from_home(tmp.path());
    let scope = Scope::Root;
    let as1 = FakeFullAs::start();
    let as2 = FakeFullAs::start();
    let c = AuthCoordinator::new();

    c.begin(&roots, &scope, "srv", &as1.prm_url());
    wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "对第一个 AS 拿到地址",
    );
    assert_eq!(as1.registers(), 1);
    assert_eq!(c.cancel("srv"), CancelOutcome::Cancelled);
    std::thread::sleep(Duration::from_millis(250));

    // 同一个 server 换了授权服务器（比如 PRM 文档改了）
    c.begin(&roots, &scope, "srv", &as2.prm_url());
    wait_for(
        &c,
        &roots,
        &scope,
        "srv",
        |s| matches!(s, AuthState::Pending { .. }),
        "对第二个 AS 拿到地址",
    );

    assert_eq!(
        as2.registers(),
        1,
        "\n第二个授权服务器一次注册都没收到 ⇒ 我们拿第一个 AS 的 client_id 去用了。\n\
         那个 id 在它这里不存在，用户只会看到一句「授权失败」"
    );
    assert_eq!(as1.registers(), 1, "第一个 AS 不该被再注册一次");
}
