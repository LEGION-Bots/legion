//! **MCP OAuth 的审计日志** —— 被拒 / 刷新 / 断开三条路共用**一个出口**（#1237 ①）。
//!
//! # 它解决什么
//!
//! 2026-11-29 真机验断开时，日志里只有一句（webui 那边 `console.error` 转过来的）：
//!
//! ```text
//! [mcp] 拿到票后重连失败 {"id":"t1.sentry","error":"HTTP 401：这个 server **需要登录**…"}
//! ```
//!
//! 这句话**说完就没下文了**。要判「这次没带票」还是「带了对方不认」，只能靠人在外面
//! 拿同一张票手工再打一次 —— 而那是**用户机器上不会发生的事**。事后无法审计。
//!
//! `disconnect` 更彻底：**一行都不写**，结果只回给界面。撤销到底发出去没有、
//! 对方回了几，事后只能问用户「界面写的是哪句」。
//!
//! # 为什么三条路必须走同一个出口
//!
//! 同一件事写三份必不一致 —— 三个地方各拼一次字段名，第一次改动就会有两条漂掉，
//! 而且不会有任何测试红（`grep` 不到只是「那条日志没了」，不是报错）。
//! ⇒ 形状是「**一个 `Audit` 枚举 + 一个 `emit`**」，谁要记新事就加变体，
//! 字段名和落盘方式只有这一处。
//!
//! # ⛔ 红线：不打 token 明文
//!
//! 日志文件在 `~/.legion/logs/`，**用户会把它贴给别人看**（贴 issue、发给朋友）。
//! ⇒ 票只以 [`BearerMark`] 的形态出现：`sha256` 的**前 8 位十六进制**。
//! 8 位足够区分「这张票」和「那张票」（一次登录一张，不同票撞上前 32 位概率可忽略），
//! 又不足以还原。判据见 `tests/oauth_audit.rs` 里的负向那条：
//! **序列化结果里 `contains(token)` 必须为 false**。
//!
//! # ⚠️ 级别：发布版默认 WARN，成功的审计看不见
//!
//! `LogLevel::default_for_build()` 在 `release` 下是 **WARN**（`logging.rs:144`）。
//! 所以这里的级别策略是**按「谁需要看到」定的，不是按「好不好看」**：
//!
//! | 事件 | 级别 | 发布版可见 | 理由 |
//! |---|---|---|---|
//! | [`Audit::Rejected`] | warn | ✅ | 401 本身就是「可能要出事」 |
//! | [`Audit::Refreshed`] 失败 | warn | ✅ | 刷新失败 ⇒ 用户会被踢出登录 |
//! | [`Audit::Refreshed`] 成功 | info | ❌ | 正常路径；要看就 `LEGION_LOG=info` |
//! | [`Audit::Disconnected`] 撤销失败/没试 | warn | ✅ | **对方那边可能还挂着授权** |
//! | [`Audit::Disconnected`] 撤销成功 | info | ❌ | 正常路径 |
//!
//! ⚠️ 这张表意味着：#1237 ② 那条「日志里有一次 refresh」的判据，在 release 包里
//! **默认看不见**。所以那条判据的主判据是**盘上票文件 mtime 变了**，日志只是辅助。
//! 这不是实现偷懒 —— 是把「判据在目标环境里成立吗」先算清楚（`prod WARN` 是我们自己定的策略）。
//!
//! # 边界（刻意不做的事）
//!
//! - **不记响应 body**：401 的 body 完全可能永不结束（`transport.rs:post_once` 的注释），
//!   读它会把「要登录」拖成「超时」—— 那是另一种归错因。
//! - **不记 URL 全文**：里面有 server id 就够了，完整地址可能是用户的内网主机名。
//! - **不自己开文件**：走 `tracing` → `tracing_bridge` → `LogWriter`，
//!   跟其它日志同一个文件、同一个轮转/上限策略。

use serde::Serialize;

use super::revoke::Revocation;

/// 一把 token 在日志里能露出的**全部**信息。
///
/// ⚠️ **只有两态**，且不含任何原文。为什么不是「token 的字符数」：
/// 长度能把票的形态（JWT / 不透明串）暴露出去，而判断「带没带票」用不着它。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum BearerMark {
    /// 这次请求**没带票**（我们手里压根没有活 token）。
    ///
    /// 跟 `Present` 分开，就是 #1237 ① 的全部：那句「重连失败 401」
    /// 让「**我们的 bug**（没带票）」和「**票/对方的问题**（带了不认）」
    /// 长得一模一样，而两者下一步动作完全不同。
    Absent,
    /// 带了。`sha8` = `sha256(token)` 的前 8 位十六进制。
    Present { sha8: String },
}

/// 一个 `client_id` 在日志里能露出的**全部**信息。
///
/// 记它是因为 #1237 ① 要回答的第三个问题：**这次是复用旧 client 还是新注册了一个**。
/// 复用路径出问题时（对方不认这个 client），只看票是看不出这一层的。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum ClientMark {
    /// 手里没有 `client_id`（没走过 DCR，或者记录读不出来）。
    Unknown,
    Known {
        sha8: String,
    },
}

/// 一条审计事件。
///
/// ⭐ 它是**可断言的纯数据**，落盘（[`emit`]）是副作用 —— 判据直接比它，
/// 不用去抓日志文件（抓文件那条另外有一条端到端测试守着，见 `tests/oauth_audit_lands.rs`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "op", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Audit {
    /// 带票的请求被 **401 拒了**。
    ///
    /// ⚠️ 只记 401，不记其它非 2xx：这是**鉴权**那本账。500 / 403 有自己的错误链，
    /// 混进来会让「这条日志说明登录有问题」这个读法失效。
    Rejected {
        server: String,
        bearer: BearerMark,
        client: ClientMark,
        /// 对方回的 HTTP 码（这里恒为 401，留着是为了将来放宽时不改结构）。
        http: u16,
        /// `WWW-Authenticate` 里的 `error`（如 `invalid_token`）。
        ///
        /// ⚠️ `Some("invalid_token")` + 票还剩很久没过期 ⇒ 是**被撤销**，不是过期。
        /// 这就是 #1237 ① 要的那个区分（2026-11-29 那次断开验的就是它）。
        challenge: Option<String>,
        /// 这是**撞 401 → 刷新 → 重发**之后的第二次尝试吗。
        ///
        /// `false` = 第一次（票可能只是过期了，刷新是正常路径）；
        /// `true` = 刷新过了还是不认（⇒ 刷新那条路或授权关系本身有问题）。
        /// 把两者压成一条，就会把「正常的刷新前奏」误读成「登录坏了」。
        after_refresh: bool,
    },
    /// 撞 401 之后的**一次刷新**（`session::refresh_now`，全仓唯一调用点）。
    Refreshed {
        server: String,
        /// 刷新**之前**手里那把票（用来跟刷新后的新票区分）。
        bearer: BearerMark,
        ok: bool,
        /// 失败时一句话说清是哪一步（对方回的错误 / 本地锁坏了 / 没 refresh_token）。
        detail: Option<String>,
    },
    /// 用户点了「断开」。
    ///
    /// ⚠️ `removed` 和 `revocation` 是**两件事**：删掉本地票 ≠ 撤销了授权。
    /// 前者是 `bool`（幂等，本来就没有也不算错），后者是三态（见 [`Revocation`]）。
    Disconnected {
        server: String,
        client: ClientMark,
        removed: bool,
        revocation: Revocation,
    },
}

impl Audit {
    /// 落盘时那条记录的 `fields`。
    ///
    /// 之所以单独开一个方法而不是直接 `serde_json::to_value`：将来加变体时
    /// **落盘形状和测试断言的形状**要能分别演进，别让测试锁死序列化细节。
    pub fn fields(&self) -> serde_json::Value {
        serde_json::to_value(self).unwrap_or(serde_json::Value::Null)
    }

    /// 这条事件该用哪个级别 —— **全仓唯一判断点**（见模块注释那张表）。
    ///
    /// ⚠️ 别在调用点各写一个 `tracing::warn!`：那样「哪个事件在发布版可见」
    /// 就散在三个文件里，改一处必漂。
    pub fn level(&self) -> tracing::Level {
        use tracing::Level;
        match self {
            // 401 本身就是「可能要出事」
            Self::Rejected { .. } => Level::WARN,
            // 失败必可见，成功是正常路径
            Self::Refreshed { ok, .. } => {
                if *ok {
                    Level::INFO
                } else {
                    Level::WARN
                }
            }
            // 撤销没成 ⇒ 对方那边可能还挂着授权，那是要人处理的事
            Self::Disconnected {
                removed,
                revocation,
                ..
            } => match revocation {
                Revocation::Revoked => Level::INFO,
                Revocation::NotAttempted { .. } => {
                    // ⚠️ 例外：本来就没有票（幂等）不算「可能还挂着」。
                    //    用户反复点断开不该刷屏。
                    if *removed {
                        Level::WARN
                    } else {
                        Level::INFO
                    }
                }
                Revocation::Failed { .. } => Level::WARN,
            },
        }
    }
}

/// 把一条审计事件**落盘**（经 `tracing` → `tracing_bridge` → `LogWriter`）。
///
/// # ⚠️ 为什么是 `tracing`，不是直接拿 `LogWriter`
///
/// `LogWriter` 是 **Tauri 侧的全局句柄**（`AppLog(pub Arc<LogWriter>)`），
/// 它**没有传进 core** —— MCP 这一层手里没有 writer。
/// core 里唯一的日志通道就是 `tracing`（`logging_bridge::init` 装了全局 subscriber）。
///
/// **代价（这里诚实写下，别让下一个人以为 `src` 是对的）**：
/// `tracing_bridge` 把所有 `tracing` 事件记成 `src: "upstream"`。所以这条 MCP 自己的
/// 审计日志在文件里也显示 `upstream`，靠 `fields.target`（`legion_core::mcp::oauth::audit`）
/// 和 `fields.channel`（`mcp-auth`）才能认出来。
/// 把 `LogSource` 改对是另一件事（要给 core 注入 writer，牵动 `McpManager` 的构造签名），
/// 不在 #1237 这一单里做 —— 但**必须在这里写清楚**，否则就是「同一字符串两个答案」。
///
/// # ⚠️ 没有 subscriber 时它是 no-op
///
/// `tracing` 的本质：没装 subscriber 的进程里，这里一个字节都不会写，**也不会报警**。
/// 生产装了（`logging_bridge::init` 第一件事就是装它），所以生产路径不静默；
/// 但**测试**里必须自己装 —— 这就是 `tests/oauth_audit_lands.rs` 那条端到端存在的原因。
pub fn emit(event: &Audit) {
    // 字段摊平成一个 JSON 串：`grep` 好使，又不至于让 Layer 的字段表膨胀成十几个键。
    let payload = event.fields().to_string();
    match event.level() {
        tracing::Level::WARN => {
            tracing::warn!(channel = "mcp-auth", event = %payload, "mcp 授权审计")
        }
        tracing::Level::INFO => {
            tracing::info!(channel = "mcp-auth", event = %payload, "mcp 授权审计")
        }
        // 目前只产出这两档；其余档位（ERROR/DEBUG/TRACE）不属于审计事件，
        // 落到这里说明有人乱用 —— 用 info 兜底而不是静默丢。
        _ => tracing::info!(channel = "mcp-auth", event = %payload, "mcp 授权审计"),
    }
}

/// 把一把 token 压成 [`BearerMark`] —— **全仓唯一**做这件事的地方。
///
/// ⚠️ `Some("")` 跟 `None` **一样**当成 `Absent`：空串不是票。
/// （`session::bearer()` 已经把空串吞成 `None` 了，这里再兜一次是因为
/// 将来可能有人从别处直接传 token 进来。）
pub fn mark_bearer(token: Option<&str>) -> BearerMark {
    match token {
        Some(t) if !t.is_empty() => BearerMark::Present { sha8: sha8(t) },
        _ => BearerMark::Absent,
    }
}

/// 把 `client_id` 压成 [`ClientMark`]。空串同样当 `Unknown`，理由同上。
pub fn mark_client(client_id: Option<&str>) -> ClientMark {
    match client_id {
        Some(c) if !c.is_empty() => ClientMark::Known { sha8: sha8(c) },
        _ => ClientMark::Unknown,
    }
}

/// `sha256(s)` 的前 8 位十六进制（**前 4 字节**，不是「前 8 字节再截一半」）。
fn sha8(s: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(s.as_bytes())
        .iter()
        .take(4)
        .map(|b| format!("{b:02x}"))
        .collect()
}

// ─────────────────── 自由文本里的票 ───────────────────

/// 票被抹掉之后留下的标记。
///
/// ⚠️ 显式写出来（而不是删掉），是为了让读日志的人知道「这里本来有字」——
/// 悄悄删掉会让「对方到底说了什么」变成看不出缺口的空白。
pub const REDACTED: &str = "<redacted:token>";

/// 抹除时认可的最短「票前缀」。
///
/// # 为什么不是「整票相等就抹」
///
/// `exchange::token_request` 把对方 body 截到 **200 字符**（`text.chars().take(200)`）。
/// 如果那个 body 以票开头（有的实现会把请求字段回显在错误里），截断之后
/// 进错误文案的是**票的前缀**，而不是整票 —— 整串比较根本找不到它。
///
/// # 为什么不能太小
///
/// 4~5 个字符的「前缀」会命中一大片普通英文词，把日志抹成麻。
/// 真实 OAuth 票（JWT 或高熵不透明串）远长于 12，而 12 个随机字符已经
/// 不可能碰巧出现在正常文本里。
const MIN_SECRET_PREFIX: usize = 12;

/// 把 `s` 里出现的**任何一段足够长的票前缀**抹掉（#1237 红线）。
///
/// # 为什么这个函数必须存在（不能只是「反正我们不打印 token」）
///
/// 审计事件里有两个字段是**对方返回的自由文本**：
///
/// - `Refreshed.detail` ← `OAuthError::BadDocument.detail`（对方 body 截 200 字符）
/// - `Disconnected.revocation.detail` ← 撤销端点回的 body（同样截 200）
///
/// 对方把请求里的 `refresh_token` 回显在错误 body 里是**现实中会发生的事**
/// （“unknown token <value>”这类文案就是）。而我们的日志文件在 `~/.legion/logs/`，
/// **用户会拿它去贴 issue**。
///
/// ⇒ 只在 `BearerMark` 上做脱敏不够：票会从**另一条路**（对方的话）漏出去。
/// 这就是「同一字符串两个出口」的一个实例。
///
/// 空串一律跳过（否则空串会命中一切）。
pub fn redact_secrets(s: &str, secrets: &[&str]) -> String {
    let mut out = s.to_string();
    for sec in secrets {
        if sec.is_empty() {
            continue;
        }
        let chars: Vec<char> = sec.chars().collect();
        // 从长到短试：先抹最长的那个前缀（抹短的会把长的切成碎块、留下残余）。
        let floor = MIN_SECRET_PREFIX.min(chars.len());
        for take in (floor..=chars.len()).rev() {
            let prefix: String = chars[..take].iter().collect();
            if out.contains(&prefix) {
                out = out.replace(&prefix, REDACTED);
                break;
            }
        }
    }
    out
}

/// 给 [`Revocation`] 的自由文本字段做脱敏 —— **只看副本，不改返回给用户那份**。
///
/// ⚠️ 用户那边要的是原文（“对方回了 HTTP 400：…”，那是可行动信息）。
/// 只有落进日志的那一份需要抹。两个出口、两种要求，别拉平。
pub fn redact_revocation(rev: Revocation, secrets: &[&str]) -> Revocation {
    match rev {
        Revocation::Failed { detail } => Revocation::Failed {
            detail: redact_secrets(&detail, secrets),
        },
        Revocation::NotAttempted { detail } => Revocation::NotAttempted {
            detail: redact_secrets(&detail, secrets),
        },
        Revocation::Revoked => Revocation::Revoked,
    }
}

/// 从 `WWW-Authenticate` 里抠出 `error` 参数（`invalid_token` / `insufficient_scope`…）。
///
/// # 为什么自己解析，不引一个 header 解析库
///
/// 这是个**只在日志里用**的字段：解析失败 ⇒ `None`，日志照写（票和码都还在）。
/// 为它引一个依赖不值。但**必须**跟 `transport::status_error` 那套认得出同一个串 ——
/// 否则会出现「界面说 invalid_token，日志说 None」这种两个答案。
///
/// ⚠️ 大小写：RFC 7235 说参数名是 case-insensitive，实现里常见小写，这里都认。
pub fn challenge_error(www: &str) -> Option<String> {
    let lower = www.to_ascii_lowercase();
    let idx = lower.find("error=")?;
    let rest = &www[idx + "error=".len()..];
    let rest = rest.trim_start();
    let value = if let Some(stripped) = rest.strip_prefix('"') {
        // 引号包起来的：取到下一个引号
        stripped.split('"').next()?
    } else {
        // 裸的：取到逗号或空白
        rest.split([',', ' ', ';']).next()?
    };
    let v = value.trim();
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn sha8_is_8_hex_chars() {
        let m = sha8("hello");
        assert_eq!(m.len(), 8, "必须是 8 个字符（4 字节），实际：{m}");
        assert!(
            m.chars().all(|c| c.is_ascii_hexdigit()),
            "必须是十六进制，实际：{m}"
        );
    }

    #[test]
    fn challenge_quoted() {
        assert_eq!(
            challenge_error("Bearer realm=\"mcp\", error=\"invalid_token\""),
            Some("invalid_token".to_string())
        );
    }

    #[test]
    fn challenge_bare_and_case_insensitive() {
        assert_eq!(
            challenge_error("Bearer Error=invalid_token, scope=\"read\""),
            Some("invalid_token".to_string())
        );
        assert_eq!(challenge_error("Bearer realm=\"x\""), None);
    }
}
