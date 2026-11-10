//! **工具过滤**（#314 批 4）—— 平台域 ∩ agent 域。
//!
//! # 两层控制面（判据见 #314 §11.2）
//!
//! | 层 | 谁定 | 回答什么 |
//! |---|---|---|
//! | **平台域** | 人（`McpServerConfig.tools_filter`）| 这些工具**任何 agent 都不许用** |
//! | **agent 域** | agent 自己（`attach` 的 include）| 我**这个 agent** 此刻要哪几把 |
//!
//! ```text
//! agent 实际可见 = 平台域放行的 ∩ agent 域选的
//! ```
//!
//! ⭐ **最硬的一条**：平台域排除掉的，agent 写 `include` 也拿不回来。
//! 否则「能自己提权的开关不算开关」。

use legion_core::domain::mcp::{glob_match, ToolFilter};

// ─────────── glob 语义 ───────────

#[test]
fn glob_只支持星号和问号() {
    // `*` 任意串（含空）
    assert!(glob_match("issue_*", "issue_list"));
    assert!(glob_match("issue_*", "issue_"));
    assert!(glob_match("*_delete", "issue_delete"));
    assert!(glob_match("*", "anything"));
    assert!(!glob_match("issue_*", "get_issue"));

    // `?` 恰好一个字符
    assert!(glob_match("get_?", "get_a"));
    assert!(!glob_match("get_?", "get_ab"));
    assert!(!glob_match("get_?", "get_"));

    // 中间的 `*`
    assert!(glob_match("a*b*c", "axxbxxc"));
    assert!(!glob_match("a*b*c", "axxbxx"));

    // 字面量
    assert!(glob_match("exact", "exact"));
    assert!(!glob_match("exact", "exactly"));

    // ⚠️ `[]` **故意不支持**（toml 里是数组语法，支持了会把人绕晕）
    // 它会被当成普通字符 ⇒ 匹配不上
    assert!(!glob_match("[abc]", "a"), "[] 不该被当成字符类");
}

// ─────────── ToolFilter 语义 ───────────

#[test]
fn 空规则等于全量() {
    let f = ToolFilter::default();
    assert!(f.is_empty());
    assert!(f.allows("anything"), "空规则 = 全放行，不是全禁止");
}

#[test]
fn include_为空则全量() {
    let f = ToolFilter {
        include: vec![],
        exclude: vec!["*_delete".into()],
    };
    // include 空 ⇒ 起点是全量
    assert!(f.allows("issue_list"));
    assert!(!f.allows("issue_delete"));
}

#[test]
fn exclude_永远优先() {
    let f = ToolFilter {
        include: vec!["issue_*".into()],
        exclude: vec!["*_delete".into()],
    };
    // include 选了 issue_*，但 exclude 把它挡掉
    assert!(f.allows("issue_list"));
    assert!(!f.allows("issue_delete"), "exclude 必须压过 include");

    // include 之外的自然也不放行
    assert!(!f.allows("get_issue"));
}

// ─────────── ⭐ 交集判据（最重要的一条） ───────────

/// ⭐⭐ **平台域排除掉的，agent 写什么都拿不回来**。
///
/// 这条是权限边界，不是过滤器细节：如果 agent 能通过 include 拿回被排除的工具，
/// 那平台域 exclude 就只是个摆设 —— 「能自己提权的开关不算开关」。
#[test]
fn 平台域排除的_agent_拿不回来() {
    // 平台域：不许用 *_delete
    let platform = ToolFilter {
        include: vec![],
        exclude: vec!["*_delete".into()],
    };
    // agent 域：我就要 issue_delete
    let agent = ToolFilter {
        include: vec!["issue_delete".into()],
        exclude: vec![],
    };

    let all = ["issue_list", "issue_delete", "get_issue"];

    // ① 平台域先筛
    let after_platform: Vec<&str> = all.iter().copied().filter(|t| platform.allows(t)).collect();
    assert_eq!(after_platform, vec!["issue_list", "get_issue"]);

    // ② agent 域在**结果之上**再筛 —— issue_delete 已经不在了
    let visible: Vec<&str> = after_platform
        .iter()
        .copied()
        .filter(|t| agent.allows(t))
        .collect();

    assert!(
        visible.is_empty(),
        "平台域排除的必须拿不回来，实际：{:?}",
        visible
    );
}

/// agent 域的 include 能缩小范围（平台域放行 ≠ 全部挂上）。
#[test]
fn agent_域能缩小范围() {
    let platform = ToolFilter::default(); // 平台域全放行
    let agent = ToolFilter {
        include: vec!["issue_*".into()],
        exclude: vec![],
    };

    let all = ["issue_list", "get_issue", "issue_create"];
    let visible: Vec<&str> = all
        .iter()
        .copied()
        .filter(|t| platform.allows(t) && agent.allows(t))
        .collect();

    assert_eq!(visible, vec!["issue_list", "issue_create"]);
}

// ─────────── apply 保序 ───────────

#[test]
fn apply_保序() {
    let f = ToolFilter {
        include: vec![],
        exclude: vec!["b".into()],
    };
    let tools = vec!["a", "b", "c"];
    assert_eq!(f.apply(&tools, |t| t), vec!["a", "c"]);
}
