//! MCP 通道装配的**判据**（#1229）—— 纯函数，能测。
//!
//! 装配这件事的 I/O 那一半（读 `McpManager`、`mail_status` probe、起循环、登域名路由）
//! 在 `agent_cmds.rs` 的 [`AgentService::sync_mcp_mail_channels`]；这里只放
//! 「哪个 server 该装配」「两个 server 撞了同一个 channel 名怎么办」这两条判断题。
//!
//! 抽出来的理由跟 `pick_owner` 一样：真机入口要读真 `McpManager`、要连网，测不了；
//! 而判据本身不需要那些。
//!
//! [`AgentService::sync_mcp_mail_channels`]: crate::agent_cmds::AgentService::sync_mcp_mail_channels

use legion_mail::adapter::{TOOL_POLL, TOOL_SEND, TOOL_STATUS};

/// 从 `McpManager::list()` 来的一行事实（不持锁、能测）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerFacts {
    pub id: String,
    /// `None` = 公共装（shared）；`Some(agent)` = 这个 agent 自己装的那份。
    pub owner: Option<String>,
    pub enabled: bool,
    /// `None` = 这个 server 现在没起来（status 不是 `Ready`）。
    ///
    /// ⚠️ **不是「它没有工具」** —— 没起来的时候工具面根本不存在（`list()` 的
    ///    `capability: None` 那条约定）。把这两种混成 `Vec::new()`，症状是
    ///    「server 还没起完 → 装配层以为它不是通道 → 它永远装配不上」。
    pub tools: Option<Vec<String>>,
}

/// 一个 server 的判定。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// 像一条通道 + 私人装 ⇒ 可以去 probe（`mail_status`）拿通道名。
    Try { server_id: String, owner: String },
    /// 自称通道但**不合规** —— 要报出来（不是静默跳过）。
    Reject { server_id: String, why: String },
    /// 不是通道 / 还没起来 —— 不吭声。
    Skip,
}

/// 工具面像不像一条邮件通道：契约要的三个名字都在。
///
/// `mail_identity` 可缺（规范里它是可选的 —— 缺 = 不声明身份）。
pub fn looks_like_mail_channel(tools: &[String]) -> bool {
    [TOOL_STATUS, TOOL_POLL, TOOL_SEND]
        .iter()
        .all(|want| tools.iter().any(|got| got == want))
}

/// 「哪些 server 可以试着装配」—— 纯函数。
///
/// ## 判据顺序（先问便宜的）
///
/// | 顺序 | 问题 | 不平了怎么办 |
/// |---|---|---|
/// | 1 | 人把它关了吗（`enabled`） | `Skip` —— 人关的不关我们的事 |
/// | 2 | 它起来了吗（`tools: Some`） | `Skip` —— 等它起（下一次同步会再看） |
/// | 3 | 工具面像一条通道吗 | `Skip` —— 绝大多数 server 都不是通道 |
/// | 4 | 是**私人装**吗（`owner: Some`） | `Reject` —— **要报出来** |
///
/// ## ⚠️ 为什么公共装（shared）是 `Reject` 不是「也能用」
///
/// v1 只认私人装：**一条通道的来信投给装它的那个 agent**（跟 weixin「一个号只投给
/// 主人、没有 fallback」同一个形状）。公共装没有「装它的那个 agent」——
/// 投给谁都是我们替它选的人。所以宁可不装配，也不替它选收件人。
pub fn judge_servers(servers: &[ServerFacts]) -> Vec<Verdict> {
    servers
        .iter()
        .map(|s| {
            if !s.enabled {
                return Verdict::Skip;
            }
            let Some(tools) = &s.tools else {
                return Verdict::Skip;
            };
            if !looks_like_mail_channel(tools) {
                return Verdict::Skip;
            }
            match &s.owner {
                None => Verdict::Reject {
                    server_id: s.id.clone(),
                    why: "公共装（shared）的 MCP server 不算一条通道 —— v1 只认私人装：\
                          来信要投给「装它的那个 agent」，公共装没有这个人"
                        .to_string(),
                },
                Some(owner) => Verdict::Try {
                    server_id: s.id.clone(),
                    owner: owner.clone(),
                },
            }
        })
        .collect()
}

/// 一个 server 从 `mail_status` 里自称的通道名（probe 之后的产物）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub server_id: String,
    pub owner: String,
    pub channel: String,
}

/// 通道名在进程里**只许一个 server 认领** —— 撞名的**两个都拒**。
///
/// ## ⚠️ 为什么不「先到先得」
///
/// `McpManager::list()` 的顺序是不定的（HashMap 底）。先到先得的话，今天 A 拿到、
/// 重启之后 B 拿到，而两条通道写**同一行游标**（`mail_adapter_state` 按 channel 分行）
/// —— 同一批信被推两次、中间那批永久丢，而两条日志各自都是绿的。
///
/// 所以撞了就是「两个都不装」+ 说清是谁跟谁撞了（跟 weixin「多个伙伴都有 iLink
/// token 就谁都不绑、报出来」同一条口径）。
///
/// 返回 `(可装配的, 被拒的 (server_id, 原因))`，两边都按 `(channel, server_id)` 排好序
/// （测试与日志要确定）。
pub fn pick_unique_claims(claims: Vec<Claim>) -> (Vec<Claim>, Vec<(String, String)>) {
    use std::collections::BTreeMap;

    let mut by_channel: BTreeMap<String, Vec<Claim>> = BTreeMap::new();
    for c in claims {
        by_channel.entry(c.channel.clone()).or_default().push(c);
    }

    let mut ok = Vec::new();
    let mut rejected = Vec::new();
    for (channel, mut group) in by_channel {
        group.sort_by(|a, b| a.server_id.cmp(&b.server_id));
        if group.len() == 1 {
            ok.push(group.into_iter().next().expect("len == 1"));
        } else {
            let names: Vec<String> = group.iter().map(|c| c.server_id.clone()).collect();
            let count = group.len();
            for c in group {
                rejected.push((
                    c.server_id,
                    format!(
                        "channel {channel:?} 被 {count} 个 server 同时自称：{} —— 一个通道名只许一个 \
                         server（先到先得会连游标一起错位），都先不装",
                        names.join("、")
                    ),
                ));
            }
        }
    }
    (ok, rejected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(id: &str, owner: Option<&str>, enabled: bool, tools: Option<&[&str]>) -> ServerFacts {
        ServerFacts {
            id: id.to_string(),
            owner: owner.map(str::to_string),
            enabled,
            tools: tools.map(|t| t.iter().map(|s| s.to_string()).collect()),
        }
    }

    const CHANNEL_TOOLS: &[&str] = &["mail_status", "mail_poll", "mail_send"];

    #[test]
    fn private_install_with_the_three_tools_is_a_try() {
        let v = judge_servers(&[facts(
            "xiaoyue.telegram",
            Some("xiaoyue"),
            true,
            Some(CHANNEL_TOOLS),
        )]);
        assert_eq!(
            v,
            vec![Verdict::Try {
                server_id: "xiaoyue.telegram".to_string(),
                owner: "xiaoyue".to_string()
            }]
        );
    }

    #[test]
    fn identity_is_optional_so_two_tools_are_not_enough() {
        let missing_send = facts("a.b", Some("a"), true, Some(&["mail_status", "mail_poll"]));
        assert_eq!(judge_servers(&[missing_send]), vec![Verdict::Skip]);
    }

    #[test]
    fn a_server_that_is_not_up_yet_is_a_skip_not_a_channel() {
        // tools: None = 没起来 —— 不能当成「没有工具」而判死它
        let v = judge_servers(&[facts("xiaoyue.telegram", Some("xiaoyue"), true, None)]);
        assert_eq!(v, vec![Verdict::Skip]);
    }

    #[test]
    fn shared_install_is_rejected_out_loud() {
        let v = judge_servers(&[facts("telegram", None, true, Some(CHANNEL_TOOLS))]);
        assert!(
            matches!(v.as_slice(), [Verdict::Reject { server_id, why }] if server_id == "telegram" && why.contains("公共装")),
            "公共装要报出来（不是静默跳过）：{v:?}"
        );
    }

    #[test]
    fn a_disabled_server_is_skipped_even_if_it_has_the_tools() {
        let v = judge_servers(&[facts(
            "xiaoyue.telegram",
            Some("xiaoyue"),
            false,
            Some(CHANNEL_TOOLS),
        )]);
        assert_eq!(v, vec![Verdict::Skip]);
    }

    #[test]
    fn two_servers_claiming_the_same_channel_are_both_rejected() {
        let claims = vec![
            Claim {
                server_id: "a.telegram".into(),
                owner: "a".into(),
                channel: "telegram".into(),
            },
            Claim {
                server_id: "b.telegram".into(),
                owner: "b".into(),
                channel: "telegram".into(),
            },
            Claim {
                server_id: "a.whatsapp".into(),
                owner: "a".into(),
                channel: "whatsapp".into(),
            },
        ];
        let (ok, rejected) = pick_unique_claims(claims);
        assert_eq!(
            ok.iter().map(|c| c.server_id.as_str()).collect::<Vec<_>>(),
            vec!["a.whatsapp"],
            "没撞的那个照常装"
        );
        assert_eq!(rejected.len(), 2, "撞名的两个都拒：{rejected:?}");
        for (sid, why) in &rejected {
            assert!(sid.ends_with(".telegram"), "{sid}");
            assert!(why.contains("telegram"), "要说清撞的是哪个 channel：{why}");
            assert!(
                why.contains("a.telegram") && why.contains("b.telegram"),
                "要点名：{why}"
            );
        }
    }
}
