//! **agent 域 TTL detach + 续期**（#314 批 3）。
//!
//! # 它守的是什么
//!
//! `attach` 以前是**单向棘轮**：挂上就永远挂着。挂过一次就永久占 context，
//! 理性 agent 就该避开它 —— 于是 MCP 工具被绕开不用（#314 §一②）。
//!
//! # 判据（三条，缺一条就成别的机制）
//!
//! | # | 判据 | 测试 |
//! |---|---|---|
//! | 1 | 过 TTL 没被调用 ⇒ 摘掉 | 到期就摘掉 |
//! | 2 | 期间被调用 ⇒ 计时**从调用那一刻重算** | 调用过就续期_不会过期 |
//! | 3 | **按 agent 各算各的** | 别人在用_不会给我续期 |

use legion_ides::mcp_registry::McpRegistry;
use legion_ides::mcp_registry::ATTACH_TTL;
use std::time::Duration;

#[test]
fn 到期就摘掉() {
    let mut r = McpRegistry::new();
    r.attach(
        "t1",
        "gitea",
        legion_core::domain::mcp::ToolFilter::default(),
    );

    // TTL 内：还在
    assert_eq!(r.servers_of("t1"), vec!["gitea"]);
    assert!(r.sweep_expired(ATTACH_TTL).is_empty(), "刚挂上不该过期");

    // 把起点往前推 —— 直接改内部状态（测试替身不引 sleep，秒级）
    r.backdate_for_test("t1", "gitea", ATTACH_TTL + Duration::from_secs(1));

    let expired = r.sweep_expired(ATTACH_TTL);
    assert_eq!(expired, vec![("t1".to_string(), "gitea".to_string())]);
    assert!(r.servers_of("t1").is_empty(), "摘完就没了");
}

#[test]
fn 调用过就续期_不会过期() {
    let mut r = McpRegistry::new();
    r.attach(
        "t1",
        "gitea",
        legion_core::domain::mcp::ToolFilter::default(),
    );
    r.backdate_for_test("t1", "gitea", ATTACH_TTL + Duration::from_secs(1));

    // ⭐ 关键：过期之前**用了一次**
    assert!(r.touch("t1", "gitea"), "挂着的时候 touch 应该返回 true");

    // 现在不该过期了 —— 起点被刷新成「刚刚」
    assert!(
        r.sweep_expired(ATTACH_TTL).is_empty(),
        "调用过就该续期，不该被摘"
    );
    assert_eq!(r.servers_of("t1"), vec!["gitea"]);
}

/// ⭐⭐ **按 agent 各算各的** —— 这条防的是「别人用了我就不用过期」。
#[test]
fn 别人在用_不会给我续期() {
    let mut r = McpRegistry::new();
    r.attach(
        "t1",
        "gitea",
        legion_core::domain::mcp::ToolFilter::default(),
    );
    r.attach(
        "t2",
        "gitea",
        legion_core::domain::mcp::ToolFilter::default(),
    );

    // t1 很老，t2 刚刚用过
    r.backdate_for_test("t1", "gitea", ATTACH_TTL + Duration::from_secs(1));
    assert!(r.touch("t2", "gitea"));

    let expired = r.sweep_expired(ATTACH_TTL);

    assert_eq!(
        expired,
        vec![("t1".to_string(), "gitea".to_string())],
        "只有 t1 该过期 —— t2 用它不代表 t1 的上下文没被占着"
    );
    assert!(r.servers_of("t1").is_empty());
    assert_eq!(r.servers_of("t2"), vec!["gitea"], "t2 不该受影响");
}

/// ⚠️ **重复 attach 不重置计时** —— 否则 agent 反复 attach 就能无限续命。
#[test]
fn 重复_attach_不重置计时() {
    let mut r = McpRegistry::new();
    r.attach(
        "t1",
        "gitea",
        legion_core::domain::mcp::ToolFilter::default(),
    );
    r.backdate_for_test("t1", "gitea", ATTACH_TTL + Duration::from_secs(1));

    // 再 attach 一次（已经挂着）
    r.attach(
        "t1",
        "gitea",
        legion_core::domain::mcp::ToolFilter::default(),
    );

    assert_eq!(
        r.sweep_expired(ATTACH_TTL).len(),
        1,
        "重复 attach 不算「使用」，不该续期（否则 TTL 形同虚设）"
    );
}

#[test]
fn touch_没挂过返回_false() {
    let mut r = McpRegistry::new();
    assert!(!r.touch("t1", "gitea"), "没挂过 ⇒ 不该假装续上了");
    assert!(r.servers_of("t1").is_empty(), "touch 不该隐式 attach");
}
