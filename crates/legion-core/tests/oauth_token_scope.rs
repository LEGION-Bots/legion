//! **#1237 ③**：J8「token 落盘域由 `config.owner` 决定，不跟『谁发起授权』走」。
//!
//! # 先更正一条旧说法
//!
//! #1237 正文写的是「我没找到一条用例专门守它，变异『改成按谁发起授权写域』打下去
//! 我怀疑没有测试会红」。**这句话今天核过，是错的、要分两半看**：
//!
//! | 环节 | 有没有守 | 在哪 |
//! |---|---|---|
//! | `owner` → 目录（`store::dir_for` 是纯函数） | ✅ 早有 | `tests/oauth_flow.rs::token_落在_owner_的域里_公共和私人不混` |
//! | **`config.owner` → `Scope`**（`session::load` 那一跳） | ❌ **就是这条文件要补的** | —— |
//!
//! 第一条变异（`dir_for` 里把 `Scope::Agent` 改成 `Scope::Root`）**会红**，早就红了。
//! 但把 `session.rs:76` 的 `Scope::from_agent(config.owner.clone())` 改成 `Scope::Root`，
//! 判据 10 **依然是绿的** —— 因为它测的是 `dir_for` 这个纯函数，不测「谁在调它、拿什么调」。
//!
//! 于是真实后果是：**t2 会读不到 t1 的票（读的其实是公共域），而所有测试都是绿的**。
//! 这就是「看到绿点了但其实是空判据」。
//!
//! # 「改成按谁发起授权」这个变异打不出来 —— 那本身是判据
//!
//! `OAuthSession::load(roots, config)` 的**签名里没有调用者身份**。
//! 没有那个输入，编译期就填不进去 —— 结构上保证，不是用例保证。
//! 所以这条文件守的是**另一半**：`config.owner` 真的被用上了。

use legion_core::domain::mcp::{McpServerConfig, McpTransport};
use legion_core::domain::scope::Scope;
use legion_core::mcp::oauth::exchange::TokenSet;
use legion_core::mcp::oauth::session::OAuthSession;
use legion_core::mcp::oauth::store::{self, TokenRecord};
use legion_core::paths::Roots;

fn http_server(id: &str, owner: Option<&str>) -> McpServerConfig {
    McpServerConfig {
        icon: None,
        dgc_credential: false,

        id: id.to_string(),
        name: id.to_string(),
        enabled: true,
        tools_filter: Default::default(),
        transport: McpTransport::Http {
            url: "https://example.invalid/mcp".to_string(),
            headers: vec![],
        },
        owner: owner.map(str::to_string),
    }
}

fn record(client: &str) -> TokenRecord {
    TokenRecord {
        tokens: TokenSet {
            access_token: format!("AT-{client}"),
            refresh_token: Some(format!("RT-{client}")),
            expires_at: Some(1_800_000_000),
            token_type: Some("Bearer".to_string()),
            scope: None,
        },
        token_endpoint: "https://example.invalid/token".to_string(),
        client_id: client.to_string(),
        resource: "https://example.invalid/mcp".to_string(),
        revocation_endpoint: None,
    }
}

/// ⭐ **这一条是 #1237 ③ 的全部**：`session::load` 必须按 `config.owner` 找票。
///
/// 三段，每段都能单独打死一种改坏的方式：
///
/// 1. 私人票（`owner = Some("t1")`）写进 `t1` 的域 ⇒ 用 `owner=t1` 的 config 必须**读得到**；
/// 2. 同一个 server 换成 `owner = Some("t2")` ⇒ 必须**读不到**（`Ok(None)`）；
/// 3. 换成 `owner = None`（公共）⇒ 也必须**读不到**。
///
/// # 为什么第 2、3 段才是判据的核心
///
/// 只写第 1 段的话，「实现改成一律读公共域」也会绿（那时第 1 段会因为写在了错误的地方而红？
/// —— 不，它也会绿：**写和读都用了同一个错的 `dir_for`**，两边一起漂，测试看不出来）。
///
/// ⇒ 必须有「换个 owner 就读不到」这一侧。它守的是「域**真的按 owner 分开**」，
/// 而不是「写进去又读出来了」（后者在同一个错误目录里也成立）。
#[test]
fn load_finds_tokens_by_config_owner_and_only_by_it() {
    let tmp = tempfile::tempdir().expect("建临时目录失败");
    let roots = Roots::from_home(tmp.path());

    // ① 把票写进 **t1 的域**（用 `dir_for`，跟产品同一个算法）
    let t1_dir = store::dir_for(&roots, &Scope::Agent("t1".to_string()));
    store::save(&t1_dir, "srv", &record("client-t1")).expect("写 t1 的票失败");

    // ② `owner = t1` ⇒ 读得到，而且是**那一张**
    let t1_cfg = http_server("srv", Some("t1"));
    let session = OAuthSession::load(&roots, &t1_cfg)
        .expect("load 不该报错")
        .expect("owner=t1 必须读到 t1 自己那票");
    assert_eq!(
        session.client_id(),
        "client-t1",
        "读到的不是 t1 那张票（id={}）",
        session.server_id()
    );

    // ③ `owner = t2` ⇒ **读不到**。读得到就说明域没按 owner 分。
    let t2_cfg = http_server("srv", Some("t2"));
    let got = OAuthSession::load(&roots, &t2_cfg).expect("load 不该报错");
    assert!(
        got.is_none(),
        "t2 读到了 t1 的票 —— 落盘域没按 config.owner 分开（J8 破了）"
    );

    // ④ `owner = None`（公共）⇒ **读不到**。反过来的越权：公共域的票被别人拿走。
    let public_cfg = http_server("srv", None);
    let got = OAuthSession::load(&roots, &public_cfg).expect("load 不该报错");
    assert!(
        got.is_none(),
        "公共域读到了 t1 的私人票 —— 这是越权，不是「方便」"
    );
}

/// 反过来：公共域的票，私人的 config **不许**读到。
///
/// 上一条守的是一个方向（私人 → 别人看不见），这一条守另一个方向（公共 → 私人不能拿）。
/// 两条都写，是因为「域」这种东西最容易做成「一边对一边漏」。
#[test]
fn private_config_does_not_read_the_public_token() {
    let tmp = tempfile::tempdir().expect("建临时目录失败");
    let roots = Roots::from_home(tmp.path());

    let public_dir = store::dir_for(&roots, &Scope::Root);
    store::save(&public_dir, "srv", &record("client-public")).expect("写公共票失败");

    // 公共 config 读得到
    let public_cfg = http_server("srv", None);
    let s = OAuthSession::load(&roots, &public_cfg)
        .expect("load 不该报错")
        .expect("公共 config 必须读到公共票");
    assert_eq!(s.client_id(), "client-public");

    // 私人 config 读不到
    let t1_cfg = http_server("srv", Some("t1"));
    assert!(
        OAuthSession::load(&roots, &t1_cfg)
            .expect("load 不该报错")
            .is_none(),
        "t1 把公共域的票当成自己的了 —— 会让「这个 agent 有没有自己的票」变成要看界面才知道"
    );
}

/// stdio 的 server **不该**走 OAuth（凭据走 env，不是这套）。
///
/// 这条守的是 `session::load` 的第一个早退分支：如果它漏了，
/// 一个 stdio server 会被塞进一个 HTTP 的鉴权会话，然后带着 Bearer 去 spawn 进程。
#[test]
fn stdio_server_is_not_oauth() {
    let tmp = tempfile::tempdir().expect("建临时目录失败");
    let roots = Roots::from_home(tmp.path());

    let cfg = McpServerConfig {
        icon: None,
        dgc_credential: false,

        id: "srv".to_string(),
        name: "srv".to_string(),
        enabled: true,
        tools_filter: Default::default(),
        transport: McpTransport::Stdio {
            command: "npx".to_string(),
            args: vec![],
            env: vec![],
        },
        owner: Some("t1".to_string()),
    };

    assert!(
        OAuthSession::load(&roots, &cfg)
            .expect("load 不该报错")
            .is_none(),
        "stdio server 不该有 OAuth 会话"
    );
}
