//! 真 TCP 端到端：**`initialize` 就回 401 + 挑战头** —— Sentry 那个形状。
//!
//! # 为什么必须有这一条（2026-11-29 真机撞的）
//!
//! 之前所有授权判据都打在「`tools/list` 回 401」那个形状上：
//!
//! ```text
//! initialize 通 → Ready(cap) → cap.probe = Unavailable{NeedsAuth}
//! ```
//!
//! 而 Sentry 是**另一个形状**：
//!
//! ```text
//! initialize 就 401 → connect_one 返回 Err → adopt 写 Failed
//! ```
//!
//! 这条链以前只留一句人话（`why: String`），类型在建模层丢了 ⇒
//! `capability: null` ⇒ 界面没有「连接」按钮 ⇒ 整个授权链对这类 server 是死的。
//!
//! ⇒ 本文件证明两件事，且都是**走完整调用路径**（真 socket、真 JSON-RPC、真 `connect_one`）：
//!
//! 1. `initialize` 的 401 确实产出 `McpError::NeedsAuth`（不是 `Transport`）
//! 2. `adopt` 把那个挑战留在注册表的 `Failed.auth` 里
//!
//! ⚠️ 这是**单元测试造不出**的那一半：单元里我直接 `Err(McpError::NeedsAuth{..})` 塞给
//! `adopt`，那证明不了「HTTP 那条路真的会产出这个类型」。

mod support;

use std::net::TcpListener;

use legion_core::domain::mcp::ToolFilter;
use legion_core::mcp::manager::connect_one;
use legion_core::{McpError, McpManager, McpServerConfig, McpServerStatus, McpTransport};
use support::{read_full_request, write_response};

/// 一个只会说 401 的假 MCP server（每个连接都回同一个挑战）。
///
/// ⚠️ 它**不区分 method** —— 这正是要的：`initialize` 第一个打过来就被拒。
fn 只回401的server(prm: &'static str) -> String {
    let l = TcpListener::bind("127.0.0.1:0").expect("bind 失败");
    let addr = format!("http://{}", l.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in l.incoming() {
            let Ok(mut s) = stream else { break };
            let _ = read_full_request(&mut s);
            let www = format!("Bearer resource_metadata=\"{prm}\"");
            write_response(
                &mut s,
                401,
                "Unauthorized",
                // RFC 9728 / RFC 6750：受保护资源元数据的地址在这儿
                &[("WWW-Authenticate", www.as_str())],
                r#"{"error":"unauthorized"}"#,
            );
        }
    });
    addr
}

fn cfg(id: &str, url: &str) -> McpServerConfig {
    McpServerConfig {
        icon: None,
        dgc_credential: false,

        id: id.to_string(),
        name: id.to_string(),
        enabled: true,
        tools_filter: ToolFilter::default(),
        transport: McpTransport::Http {
            url: url.to_string(),
            headers: vec![],
        },
        owner: None,
    }
}

/// ⭐⭐ **`initialize` 401 ⇒ `connect_one` 必须产出 `NeedsAuth`，而且入口是挑战头原值**
///
/// 反过来说：如果哪天有人把 `status_error` 改回「HTTP 401 一律 `Transport`」，
/// 这条立刻红 —— 而真机上的症状会是「界面说『起不来』，从头到尾不提登录」。
#[test]
fn initialize_就401_产出_needs_auth_而不是_transport() {
    let prm = "http://127.0.0.1:9/.well-known/oauth-protected-resource/mcp";
    let url = format!("{}/mcp", 只回401的server(prm));

    let typed = match connect_one(&cfg("sentry", &url)) {
        Ok(_) => panic!("401 不可能连上 —— 连上了说明假 server 没回 401"),
        Err(e) => e,
    };
    let err = typed.to_string();

    match typed {
        McpError::NeedsAuth {
            resource_metadata, ..
        } => {
            assert_eq!(
                resource_metadata, prm,
                "入口必须是 `WWW-Authenticate` 里那个原值 —— 拼出来的会被 audience restrict 拒"
            );
        }
        other => panic!(
            "该是 NeedsAuth，实际是 {other:?}\n\
             ⇒ 这一条红说明「登录挑战」在传输层就退化了，界面永远拿不到入口"
        ),
    }
    assert!(
        err.contains("需要登录"),
        "人话也得在（会直接进注册表的 why）：{err}"
    );
    // 负控：不许把「要登录」说成「传输出错」
    assert!(
        !err.contains("传输错"),
        "要登录不是传输错误 —— 这句会把用户引去查网络：{err}"
    );
}

/// ⭐⭐ **`adopt` 之后，注册表里能查到那个挑战** —— 界面「连接」按钮的全部依据。
///
/// 这跟 `manager.rs` 里的单元判据是同一条链的**后半段**，但这里用的是
/// 真实 HTTP 产出的错误对象，不是手工构造的 —— 两步都对才算通。
#[test]
fn initialize_就401_时注册表里留着挑战() {
    let prm = "http://127.0.0.1:9/.well-known/oauth-protected-resource/mcp";
    let url = format!("{}/mcp", 只回401的server(prm));

    let mut m = McpManager::new();
    m.register(cfg("sentry", &url)).expect("注册该成功");

    let connected = connect_one(&cfg("sentry", &url));
    assert!(connected.is_err(), "401 不可能连上");
    assert!(
        m.adopt("sentry", connected).is_err(),
        "adopt 要回报失败，不能假装成功"
    );

    let st = m.status("sentry").expect("注册表里该有它");
    assert!(
        matches!(st, McpServerStatus::Failed { .. }),
        "该是 Failed，实际：{st:?}"
    );
    let c = st.auth_challenge().expect(
        "Failed 必须带着挑战 —— 一丢，界面 canConnect() 就是 false，\
         用户看着「起不来」却找不到任何「连接」按钮",
    );
    assert_eq!(c.resource_metadata, prm);

    // 负控：如果这台的 401 没有可识别的挑战头，就不许造一个假的出来。
    // （那一条在 `manager.rs` 的单测里；这里只确认「有挑战 ⇒ 有 auth」不是恒真。）
}
