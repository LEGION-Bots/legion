//! **#1237 ①** 的判据 —— MCP OAuth 审计日志。
//!
//! 这一份只断言**纯数据**（`Audit` / `BearerMark` / `ClientMark` / `level()`）：
//! 不起 subscriber、不碰文件、不联网。落盘那条另有 `oauth_audit_lands.rs` 守着
//! （它必须单文件单测试 —— `set_global_default` 一个进程只能成功一次）。
//!
//! ## 这些判据在守什么（一句话一条）
//!
//! | 判据 | 守的病 |
//! |---|---|
//! | `absent_is_not_present` | 「没带票」和「带了不认」被压成一句话 —— 就是 #1237 ① 那个原样 |
//! | `never_leaks_the_token` | 日志里出现 token 明文（用户会把日志贴给别人看） |
//! | `same_token_same_mark` | 指纹不确定 ⇒ 事后没法把两次事件串起来 |
//! | `different_tokens_differ` | 指纹撞了 ⇒ 分不清是哪张票 |
//! | `rejected_carries_http_and_challenge` | 只剩一句「401」，没有 `invalid_token` ⇒ 分不清被撤销和过期 |
//! | `empty_string_is_absent` | `Some("")` 被当成「有票」 |
//! | `level_makes_failures_visible_in_release` | 发布版 WARN 下，**该看见的那几条看不见** |

use legion_core::mcp::oauth::audit::{
    challenge_error, mark_bearer, mark_client, redact_revocation, redact_secrets, Audit,
    BearerMark, ClientMark, REDACTED,
};
use legion_core::mcp::oauth::revoke::Revocation;

// ─────────────────── 票 / client 的指纹 ───────────────────

/// ⭐ **最核心的一条**：没带票和带了票必须是两个不同的值。
///
/// 2026-11-29 18:22:57 那行日志之所以查不出来，就是因为这两种情况
/// 都表现成同一句「HTTP 401 需要登录」。
#[test]
fn absent_is_not_present() {
    let absent = mark_bearer(None);
    let present = mark_bearer(Some("some-access-token"));

    assert_eq!(absent, BearerMark::Absent);
    assert_ne!(absent, present, "「没带票」和「带了票」必须是两个值");
    assert!(matches!(present, BearerMark::Present { .. }));
}

/// ⛔ **红线**：任何形态里都不能带出 token 原文。
///
/// 判据打到三个出口上：`Debug`（`{:?}` 会进日志/断言失败信息）、`Serialize`（落盘）、
/// 以及 `sha8` 本身的长度。任何一个漏了，用户把日志贴给别人时票就出去了。
#[test]
fn never_leaks_the_token() {
    let token = "eyJhbGciOiJSUzI1NiJ9.SUPER-SECRET-PAYLOAD.signature";
    let mark = mark_bearer(Some(token));

    let dbg = format!("{mark:?}");
    assert!(!dbg.contains(token), "Debug 里出现了 token 原文：{dbg}");

    let json = serde_json::to_string(&mark).expect("BearerMark 必须能序列化");
    assert!(
        !json.contains(token),
        "落盘 JSON 里出现了 token 原文：{json}"
    );
    // 连一个够长的片段都不该出现（防止「截一半」这种假脱敏）
    assert!(
        !json.contains("SUPER-SECRET"),
        "出现了 token 的一段：{json}"
    );

    // 而且指纹本身必须短 —— 8 个字符
    if let BearerMark::Present { sha8 } = &mark {
        assert_eq!(sha8.len(), 8, "指纹必须 8 位，实际：{sha8}");
    } else {
        panic!("应当是老 Present");
    }
}

/// 同一张票每次算出来的指纹必须一样 —— 否则事后没法把两条事件串成一条链。
#[test]
fn same_token_same_mark() {
    let a = mark_bearer(Some("token-abc"));
    let b = mark_bearer(Some("token-abc"));
    assert_eq!(a, b);
}

/// 不同的票必须给出不同的指纹 —— 否则「这次用的是哪张票」这个问题没有答案。
#[test]
fn different_tokens_differ() {
    let a = mark_bearer(Some("token-abc"));
    let b = mark_bearer(Some("token-xyz"));
    assert_ne!(a, b);
}

/// `Some("")` 是「没有票」，不是「带了空票」。（`session::bearer()` 已把空串吞成
/// `None`，这里守的是**将来有人从别处直接传**的那条路。）
#[test]
fn empty_string_is_absent() {
    assert_eq!(mark_bearer(Some("")), BearerMark::Absent);
    assert_eq!(mark_bearer(None), BearerMark::Absent);
}

/// client 同理：空串 = 不知道，不是「已知一个空 client」。
#[test]
fn client_mark_three_way() {
    assert_eq!(mark_client(None), ClientMark::Unknown);
    assert_eq!(mark_client(Some("")), ClientMark::Unknown);

    let known = mark_client(Some("pVhXvw-client-id"));
    match known {
        ClientMark::Known { sha8 } => assert_eq!(sha8.len(), 8),
        ClientMark::Unknown => panic!("传了非空 client_id 却算成 Unknown"),
    }
}

// ─────────────────── 事件形状 ───────────────────

/// ⭐ 一条 401 拒掉的事件，落盘时**必须**同时带上：
/// 票的指纹、client 的指纹、HTTP 码、对方给的 `error`。
///
/// 少任何一个，都退回到 #1237 ① 那句「说完就没下文」。
#[test]
fn rejected_carries_http_and_challenge() {
    let e = Audit::Rejected {
        server: "t1.sentry".to_string(),
        bearer: mark_bearer(Some("the-token")),
        client: mark_client(Some("the-client")),
        http: 401,
        challenge: Some("invalid_token".to_string()),
        after_refresh: false,
    };

    let f = e.fields();

    assert_eq!(f["op"], serde_json::json!("rejected"));
    assert_eq!(f["server"], serde_json::json!("t1.sentry"));
    assert_eq!(f["http"], serde_json::json!(401));
    assert_eq!(f["challenge"], serde_json::json!("invalid_token"));
    assert_eq!(f["afterRefresh"], serde_json::json!(false));

    // 两个指纹都在，且都是 present/known
    assert_eq!(f["bearer"]["state"], serde_json::json!("present"));
    assert_eq!(f["client"]["state"], serde_json::json!("known"));

    let s = f.to_string();
    assert!(!s.contains("the-token"), "事件 JSON 里带了 token 原文：{s}");
    assert!(
        !s.contains("the-client"),
        "事件 JSON 里带了 client_id 原文：{s}"
    );
}

/// 「没带票被拒」这条也得能表达 —— 它是**我们的 bug**，不是票的问题。
#[test]
fn rejected_can_say_absent() {
    let e = Audit::Rejected {
        server: "x".to_string(),
        bearer: BearerMark::Absent,
        client: ClientMark::Unknown,
        http: 401,
        challenge: None,
        after_refresh: false,
    };
    let f = e.fields();
    assert_eq!(f["bearer"]["state"], serde_json::json!("absent"));
    assert_eq!(f["client"]["state"], serde_json::json!("unknown"));
}

/// 断开必须同时说清**两件事**：本地删了没（bool）和对方撤了没（三态）。
///
/// 压成一个 `bool` 的病：`Revoked` 和 `Failed` 都会表现成「已断开」，
/// 而后者意味着对方那边还挂着授权（#1227 那张「界面说撤销了其实没撤」）。
#[test]
fn disconnect_says_both_removed_and_revocation() {
    let cases = [
        (true, Revocation::Revoked, "revoked"),
        (
            true,
            Revocation::Failed {
                detail: "HTTP 500".to_string(),
            },
            "failed",
        ),
        (
            true,
            Revocation::NotAttempted {
                detail: "没有撤销端点".to_string(),
            },
            "notAttempted",
        ),
        (
            false,
            Revocation::NotAttempted {
                detail: "本来就没有票（幂等）".to_string(),
            },
            "notAttempted",
        ),
    ];

    for (removed, rev, kind) in cases {
        let e = Audit::Disconnected {
            server: "s".to_string(),
            client: ClientMark::Unknown,
            removed,
            revocation: rev.clone(),
        };
        let f = e.fields();
        assert_eq!(f["op"], serde_json::json!("disconnected"));
        assert_eq!(f["removed"], serde_json::json!(removed));
        assert_eq!(
            f["revocation"]["kind"],
            serde_json::json!(kind),
            "revocation 种类丢了：{f}"
        );
    }
}

/// 刷新事件要能区分「刷新前手里是哪把票」和「成没成」。
///
/// 记刷新前的票，是为了回答「刷完之后用的还是不是同一张」——
/// 轮转（refresh token 换来一把新 access token）出问题时，这是唯一能看出来的地方。
#[test]
fn refreshed_carries_before_and_result() {
    let ok = Audit::Refreshed {
        server: "s".to_string(),
        bearer: BearerMark::Present {
            sha8: "deadbeef".to_string(),
        },
        ok: true,
        detail: None,
    };
    let f = ok.fields();
    assert_eq!(f["op"], serde_json::json!("refreshed"));
    assert_eq!(f["ok"], serde_json::json!(true));
    assert_eq!(f["bearer"]["sha8"], serde_json::json!("deadbeef"));

    let bad = Audit::Refreshed {
        server: "s".to_string(),
        bearer: BearerMark::Absent,
        ok: false,
        detail: Some("invalid_grant".to_string()),
    };
    let f = bad.fields();
    assert_eq!(f["ok"], serde_json::json!(false));
    assert_eq!(f["detail"], serde_json::json!("invalid_grant"));
}

// ─────────────────── 级别策略 ───────────────────

/// ⭐ **发布版默认 WARN**（`LogLevel::default_for_build()`）。
/// ⇒ 凡是「用户出事后要查」的那几条，级别必须是 WARN 以上，
/// 否则它们在用户机器上**一个字节都不写**。
///
/// 而「正常路径」用 INFO 是**故意的**（不刷屏）；要知道它们，`LEGION_LOG=info` 起一次。
#[test]
fn level_makes_failures_visible_in_release() {
    use tracing::Level;

    // 必须可见（WARN）
    let must_warn = [
        Audit::Rejected {
            server: "s".to_string(),
            bearer: BearerMark::Absent,
            client: ClientMark::Unknown,
            http: 401,
            challenge: None,
            after_refresh: false,
        },
        Audit::Refreshed {
            server: "s".to_string(),
            bearer: BearerMark::Absent,
            ok: false,
            detail: Some("boom".to_string()),
        },
        // 撤销失败了 —— 对方那边可能还挂着授权，这是要人处理的事
        Audit::Disconnected {
            server: "s".to_string(),
            client: ClientMark::Unknown,
            removed: true,
            revocation: Revocation::Failed {
                detail: "HTTP 500".to_string(),
            },
        },
        // 有票但压根没去撤（没有撤销端点 / 旧版记录）—— 同样是「可能还挂着」
        Audit::Disconnected {
            server: "s".to_string(),
            client: ClientMark::Unknown,
            removed: true,
            revocation: Revocation::NotAttempted {
                detail: "没有撤销端点".to_string(),
            },
        },
    ];
    for e in &must_warn {
        assert_eq!(
            e.level(),
            Level::WARN,
            "这条在发布版（WARN）会看不见：{e:?}"
        );
    }

    // 正常路径 —— INFO，可接受（`LEGION_LOG=info` 能看到）
    let normal = [
        Audit::Refreshed {
            server: "s".to_string(),
            bearer: BearerMark::Present {
                sha8: "deadbeef".to_string(),
            },
            ok: true,
            detail: None,
        },
        Audit::Disconnected {
            server: "s".to_string(),
            client: ClientMark::Unknown,
            removed: true,
            revocation: Revocation::Revoked,
        },
        // ⚠️ 幂等：本来就没有票，用户反复点断开不该刷屏
        Audit::Disconnected {
            server: "s".to_string(),
            client: ClientMark::Unknown,
            removed: false,
            revocation: Revocation::NotAttempted {
                detail: "本来就没有票（幂等）".to_string(),
            },
        },
    ];
    for e in &normal {
        assert_eq!(e.level(), Level::INFO, "正常路径不该用 WARN 刷屏：{e:?}");
    }
}

// ─────────────────── challenge 解析 ───────────────────

/// 日志里那个 `challenge` 字段跟 `transport::status_error` 必须认得出**同一个串**
/// —— 否则会出现「界面上写着 invalid_token，日志里说 None」这种两个答案。
#[test]
fn challenge_parsing_matches_real_world_headers() {
    // 2026-11-29 真机断开后，Sentry 回的就是这个形状（去掉 realm）
    assert_eq!(
        challenge_error("Bearer error=\"invalid_token\""),
        Some("invalid_token".to_string())
    );
    // 带 realm + scope 的（RFC 6750 §3 的两种都给）
    assert_eq!(
        challenge_error("Bearer realm=\"mcp\", error=\"insufficient_scope\", scope=\"tools\""),
        Some("insufficient_scope".to_string())
    );
    // 没有 error 参数 ⇒ None（不是空串）
    assert_eq!(challenge_error("Bearer realm=\"mcp\""), None);
    assert_eq!(challenge_error(""), None);
}

// ─────────────────── 自由文本里的票（脱敏）───────────────────

/// ⭐ **最要命的一条**：日志里的票常常只是**前缀**，不是整票。
///
/// `exchange::token_request` 把对方 body 截到 200 字符（`text.chars().take(200)`）。
/// 对方 body 若以票开头，进错误文案的就是「前 200 个字符」——
/// 整串比较**找不到它**，于是「我做了脱敏」和「票还是漏了」同时成立。
///
/// ⚠️ 这里的票**必须长于 200 字符**。第一版我写了个 62 字符的票，
///    `take(200)` 等于没截 —— 于是「只认整票」的变异（把 floor 改成 `chars.len()`）
///    **照样绿**，判据是空的。这就是「拿错夹具，绿得没意义」。
#[test]
fn truncation_leaves_a_prefix_and_it_must_still_be_redacted() {
    // 260 个字符：远超 200 的截断线
    let token = format!("SECRET-REFRESH-{}-END", "x".repeat(240));
    assert!(
        token.chars().count() > 200,
        "夹具必须长于截断线，否则没在测截断"
    );

    let truncated: String = token.chars().take(200).collect();
    assert!(
        truncated.chars().count() < token.chars().count(),
        "应当真的被截了"
    );
    assert!(
        !truncated.contains(&token),
        "截断后不可能还是整票 —— 否则这条测试没在测前缀"
    );

    let detail = format!("令牌无效：{truncated}");
    let out = redact_secrets(&detail, &[&token]);

    assert!(!out.contains("SECRET-REFRESH-"), "前缀漏了：{out}");
    assert!(out.contains(REDACTED), "应当留下脱敏标记：{out}");
    // 前面的说明文字要留着 —— 那是诊断信息
    assert!(out.contains("令牌无效"), "把整句抹了就没法诊断了：{out}");
}

/// 整票出现了 ⇒ 抹掉。
#[test]
fn whole_token_is_redacted() {
    let out = redact_secrets(
        "unknown token abcdef1234567890xyz",
        &["abcdef1234567890xyz"],
    );
    assert_eq!(out, format!("unknown token {REDACTED}"));
}

/// 正常文案**不许**被误伤 —— 否则日志变成一片麻，等于不可查。
///
/// ⚠️ 这里的「票」必须**和正文共享一段短前缀**（`inval` 共享自 `invalid_grant`）。
///    第一版我拿了一个毫无关系的票（`SECRET-THAT-IS-NOT-HERE`），
///    于是把 `MIN_SECRET_PREFIX` 从 12 改成 4 也**照样绿** —— 因为根本没有任何前缀
///    会匹配上。判据空着，我还以为它守着东西。
#[test]
fn ordinary_text_survives() {
    let s = "授权服务器返回 HTTP 400（https://as.example.com/token）：invalid_grant";
    // 这个票的前 4 个字符 `inval` 真实地出现在上面那句的 `invalid_grant` 里
    let unrelated_secret = "inval-SECRET-XXXX-YYYY";

    let out = redact_secrets(s, &[unrelated_secret]);
    assert_eq!(
        out, s,
        "没有**完整前缀（≥12）** 匹配的文案不该被动过（否则 MIN_SECRET_PREFIX 太小）"
    );
}

/// 空串票不进脱敏 —— 否则 `contains("")` 恒真，会把整句抹掉。
#[test]
fn empty_secret_does_not_erase_everything() {
    let s = "普通一句";
    assert_eq!(redact_secrets(s, &["", ""]), s);
}

/// 同一句里出现**多张**票（access + refresh）都要抹。
#[test]
fn both_tokens_are_redacted() {
    let at = "ACCESS-TOKEN-AAAAAAAAAAAA";
    let rt = "REFRESH-TOKEN-BBBBBBBBBBBB";
    let out = redact_secrets(&format!("at={at} rt={rt}"), &[at, rt]);
    assert_eq!(out, format!("at={REDACTED} rt={REDACTED}"));
}

/// 给用户看的那份**要原文**，只有落日志的副本才抹。
///
/// 压成一个的后果：用户看到 `<redacted:token>`，而那句话本来是他唯一能拿去
/// 找对方作者的证据。
#[test]
fn revocation_user_copy_keeps_the_original() {
    let rev = Revocation::Failed {
        detail: "对方回了 HTTP 400：unknown token ACCESS-TOKEN-ZZZZZZZZZZ".to_string(),
    };
    let redacted = redact_revocation(rev.clone(), &["ACCESS-TOKEN-ZZZZZZZZZZ"]);

    match (&rev, &redacted) {
        (Revocation::Failed { detail: orig }, Revocation::Failed { detail: log }) => {
            assert!(
                orig.contains("ACCESS-TOKEN-ZZZZZZZZZZ"),
                "用户那份被抹了：{orig}"
            );
            assert!(!log.contains("ACCESS-TOKEN"), "日志那份没抹：{log}");
        }
        _ => panic!("revocation 变体被改了：{redacted:?}"),
    }
}
