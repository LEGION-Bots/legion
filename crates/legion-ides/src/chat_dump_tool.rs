//! `legion_chat_dump` 的**执行体** —— 把**一天的聊天记录**落成一个文件，只回路径。
//!
//! # 为什么是「落文件 + grep」而不是「检索工具」（issue #755）
//!
//! 一个检索工具要自己实现：关键词分词、日期区间、大小写、分页游标、SQL 拼串。
//! 而 `grep` 这五样**本来就有**，还自带一套我们想不到的组合条件。
//!
//! | 本来要写 | 落文件之后 |
//! |---|---|
//! | 分词 / 大小写 / LIKE | 无（`grep` 按字节匹配，中文两字词照样命中） |
//! | 日期 query（时区 / 跨天） | 无（**一天一个文件**，日子在文件名里） |
//! | 分页 / cursor | 无（`read offset=N limit=200`） |
//! | 按工具名 / 状态筛 | 无（头行 `### call bash …` 就是索引） |
//!
//! ⇒ **五个功能不存在，五个 bug 也不存在。**
//!
//! # ⚠️ 跟 `legion_audit_dump` 的分工（别做成两份重复的档）
//!
//! | | `legion_audit_dump` | `legion_chat_dump`（本工具） |
//! |---|---|---|
//! | 回答 | 我**干了**什么 | 我们**说了**什么 |
//! | 带正文的 | 工具结果 + 完整参数 | user / assistant 的话 + 思考 |
//! | 工具那部分 | 全文 | 只有指针（`audit seq=N`） |
//!
//! 工具结果正文是聊天记录的 **90.9%**（`chat_message` 真库实测：24,014 条
//! tool = 27.99M / 30.82M 字符）。两边都落 = 同一个字节存两遍，而且**必然漂**。
//! ⇒ 本档只留 `audit seq=N`，要正文跨一步 `grep -n 'seq=N' <那天的 audit 档>`。
//!
//! # 边界（跟审计三兄弟同一条纪律）
//!
//! 1. **只读** —— 不删、不改。清库是**人的动作**（`delete_agent_history` 不是工具）
//! 2. **只看自己** —— `agent_id` 在构造时绑死，查询条件里没有「查别人的」这个口子
//! 3. **没有库时如实说看不到** —— 不是「0 轮」（0 和「不知道」是两件事）
//! 4. **⚠️ 落盘的文件挡不住别的 agent** —— 同用户的 agent 之间本来就能 `sqlite3`
//!    读全库，这不是本工具新开的口子（同 `audit_tool` 第 5 条）

use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{Local, NaiveDate};
use ides_core::tool::{Tool, ToolSpec};

use legion_core::chat_log;

use crate::scope::{AuditTarget, LegionScope};
use crate::tools::platform_spec;

/// 拼一个「没有库」的返回 —— 必须**明说看不到**，不能说 0 轮。
fn no_library(reason: &str) -> String {
    serde_json::json!({
        "item": null,
        "status": { "available": false },
        "changed": [],
        "message": format!(
            "看不到聊天记录：{reason}。\n\
             ⚠️ 这不是「0 轮」—— 是**读不到**。别据此说「我们没聊过」。"
        ),
    })
    .to_string()
}

fn parse_args(arguments: &str) -> Result<serde_json::Value> {
    if arguments.trim().is_empty() {
        // ⚠️ 空参数是**正当用法**（空参 = 今天）
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(arguments)
        .with_context(|| format!("参数不是合法 JSON（收到：{arguments}）"))
}

fn opt_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// 落完盘之后要回的东西（**正文不往回调**）。
struct Wrote {
    date: String,
    turns: usize,
    messages: usize,
    calls: usize,
    text_bytes: usize,
    missing: usize,
    orphan_results: usize,
    multimodal: usize,
    /// 真落了文件才有（0 轮时不建空文件 —— 空文件会被误读成「那天没聊过」）
    path: Option<std::path::PathBuf>,
    file_bytes: usize,
    /// 0 轮时用来指路：这个 agent 最近的哪些天有对话
    recent: Vec<(String, usize)>,
}

/// `legion_chat_dump` —— 把**一整天的聊天记录**落成一个文件，只回路径。
///
/// ## ⚠️ 跟「截断」的区别（跟 `legion_audit_dump` 同一条判据）
///
/// | | 截断 | 落盘 |
/// |---|---|---|
/// | 剩下的那部分 | **没了** | **在文件里** |
/// | 谁决定给你多少 | 实现方 | **你**（`grep` / `read` 自己控制） |
/// | 能不能反悔 | 不能 | 能（再读一段） |
///
/// ⇒ 不替 agent 决定「你要多少」，只告诉它东西在哪。
pub struct LegionChatDumpTool {
    audit: Option<AuditTarget>,
    /// ⭐ 落盘根 —— 默认 [`legion_core::paths::chat_dump_root`]（系统临时目录）。
    ///
    /// ⚠️ **为什么要能注入**：测试绝不能往真实 `TMPDIR` 里写东西 ——
    /// 否则「你机器上之前调过什么档」会变成测试的隐藏输入。
    dump_root: Option<std::path::PathBuf>,
}

impl LegionChatDumpTool {
    pub fn new(scope: &LegionScope) -> Self {
        Self {
            audit: scope.audit_target().cloned(),
            dump_root: None,
        }
    }

    /// ⭐ 指定落盘根（**测试专用**；生产不调它，走系统临时目录）。
    pub fn with_dump_root(mut self, root: impl Into<std::path::PathBuf>) -> Self {
        self.dump_root = Some(root.into());
        self
    }

    fn dump_root(&self) -> std::path::PathBuf {
        self.dump_root
            .clone()
            .unwrap_or_else(legion_core::paths::chat_dump_root)
    }
}

#[async_trait]
impl Tool for LegionChatDumpTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_chat_dump")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let Some(target) = &self.audit else {
            return Ok(no_library("这个环境没有接聊天记录库"));
        };

        // ── 日期与时区：都是**执行层的事实**，不让 agent 传偏移 ──
        //
        // ⚠️ 让 agent 传 `tzOffsetMinutes` 看着「更灵活」，实际是让它编一个
        //    它自己都不知道的值。本地时区**这台机器知道**。
        let now = Local::now();
        let tz_minutes = now.offset().local_minus_utc() / 60;
        let today = now.date_naive();

        let day = match opt_str(&args, "date") {
            None => today,
            Some(s) => NaiveDate::parse_from_str(&s, "%Y-%m-%d").map_err(|_| {
                anyhow::anyhow!(
                    "`date` 只认 `YYYY-MM-DD`（如 \"{example}\"），收到 {s:?}。\n\
                     ⚠️ 要「昨天」得自己算 —— 这台机器的本地日期是 {today}（UTC{tz:+}）。",
                    example = today.format("%Y-%m-%d"),
                    tz = tz_minutes / 60,
                )
            })?,
        };

        // ⚠️ 必须 clone 进 spawn_blocking —— 借 `&self` 的引用活不到任务里
        let db = target.db().clone();
        let agent = target.agent_id().to_owned();
        let dir = self.dump_root().join(&agent);
        let path = dir.join(format!("{}.txt", day.format("%Y-%m-%d")));

        // ⚠️ SQLite 和文件写都是**阻塞**的 ⇒ 别卡在 async 线程上
        let out = tokio::task::spawn_blocking(move || -> Result<Wrote> {
            let dump = chat_log::dump_chat_day(&db, &agent, day, tz_minutes)?;

            if dump.turns == 0 {
                // ⚠️ 不建空文件：一个 0 轮的文件跟「那天真没聊」长得一模一样，
                //    而真正的信息是「这几天有」，得指路。
                let recent = chat_log::days_with_turns_recent(&db, &agent, tz_minutes, 7)?;
                return Ok(Wrote {
                    date: dump.date,
                    turns: 0,
                    messages: 0,
                    calls: 0,
                    text_bytes: 0,
                    missing: 0,
                    orphan_results: 0,
                    multimodal: 0,
                    path: None,
                    file_bytes: 0,
                    recent,
                });
            }

            std::fs::create_dir_all(&dir)
                .with_context(|| format!("建目录失败：{}", dir.display()))?;
            std::fs::write(&path, &dump.content)
                .with_context(|| format!("写文件失败：{}", path.display()))?;
            let file_bytes = std::fs::metadata(&path)
                .map(|m| m.len() as usize)
                .unwrap_or(0);

            Ok(Wrote {
                date: dump.date,
                turns: dump.turns,
                messages: dump.messages,
                calls: dump.calls,
                text_bytes: dump.text_bytes,
                missing: dump.missing,
                orphan_results: dump.orphan_results,
                multimodal: dump.multimodal,
                path: Some(path),
                file_bytes,
                recent: Vec::new(),
            })
        })
        .await
        .context("调档任务挂了")??;

        // ── 0 轮：说清「确实没有」，并把「哪些天有」摆出来 ──
        if out.turns == 0 {
            let mut msg = format!(
                "{} 这一天（本地时间）没有聊天记录。\n\
                 ⚠️ 这是「确实没有」，不是「看不到」—— 库是通的，只是那天没聊。",
                out.date
            );
            if out.recent.is_empty() {
                msg.push_str("\n📭 这个 agent 一轮对话都没有。");
            } else {
                let days: Vec<String> = out
                    .recent
                    .iter()
                    .map(|(d, n)| format!("{d}（{n} 轮）"))
                    .collect();
                msg.push_str(&format!(
                    "\n📅 有记录的最近几天（新→旧）：{}\n\
                     ⇒ 拿其中一个日子重新调本工具。",
                    days.join(" · ")
                ));
            }
            return Ok(serde_json::json!({
                "item": {
                    "date": out.date,
                    "path": null,
                    "turns": 0,
                },
                "status": { "available": true },
                "changed": [],
                "message": msg,
            })
            .to_string());
        }

        let path = out
            .path
            .expect("turns > 0 必然落了盘")
            .display()
            .to_string();
        let mut msg = format!(
            "✅ 已落盘：{} 轮 / {} 条消息 / {} 次工具调用（文字 {}，文件 {}）。\n\n\
             怎么读（**先看索引，再挑着看**）：\n\
             · `grep -n '^## turn=' {path}` —— 这一天每一轮（轮头带一句人话）\n\
             · `grep -n 'turn=1644' {path}` —— 直接跳到那一轮\n\
             · `grep -v '^> ' {path}` —— 去掉思考，只看说出口的话\n\
             · `read {path} offset=<行号> limit=200` —— 只看那一段\n\n\
             ⚠️ 工具**结果正文**不在这个文件里（那是全天体积的九成）。\n\
             每条调用都给了 `audit seq=N` —— 调 `legion_audit_dump` 取**同一天**的档，\n\
             再 `grep -n 'seq=N'` 看全文。",
            out.turns,
            out.messages,
            out.calls,
            human_bytes(out.text_bytes),
            human_bytes(out.file_bytes),
        );
        if out.missing > 0 {
            msg.push_str(&format!(
                "\n\n⚠️ 有 {} 次调用写着「结果没落盘 / 没有结果」—— 那些是**本来就没有输出**或**没存下来就中断**的。",
                out.missing
            ));
        }
        if out.orphan_results > 0 {
            msg.push_str(&format!(
                "\n⚠️ 有 {} 条工具结果找不到对应的调用记录（流水那半丢了）。",
                out.orphan_results
            ));
        }
        if out.multimodal > 0 {
            msg.push_str(&format!(
                "\n⚠️ 有 {} 条消息带结构化片段（图片等）—— 那些内容只在库 / UI 里，不在本文件。",
                out.multimodal
            ));
        }
        msg.push_str("\n\n💡 这个文件是**缓存**：库里才是真相源，删了下次调会重新生成。");

        Ok(serde_json::json!({
            "item": {
                "date": out.date,
                "path": path,
                "turns": out.turns,
                "messages": out.messages,
                "calls": out.calls,
                "textBytes": out.text_bytes,
                "fileBytes": out.file_bytes,
            },
            "status": { "available": true },
            "changed": [],
            "message": msg,
        })
        .to_string())
    }
}

/// 给人看的体积（`1107481` → `1.06 MB`）。
///
/// ⚠️ 用 1024 进制而不是 1000：跟 `ls -lh` / Finder 一致，
/// 否则用户看到两个数不一样会以为一边算错了。
fn human_bytes(n: usize) -> String {
    const KB: f64 = 1024.0;
    let v = n as f64;
    if v < KB {
        format!("{n} B")
    } else if v < KB * KB {
        format!("{:.1} KB", v / KB)
    } else {
        format!("{:.2} MB", v / (KB * KB))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legion_core::chat_log::{append_turn, migrate, record_tool_start};
    use legion_core::domain::chat::{ChatMessage, ChatRole, ChatTurn, ToolCallRecord};
    use std::sync::Arc;

    fn db() -> Arc<legion_core::db::Db> {
        let db = legion_core::db::Db::open_in_memory().unwrap();
        migrate(&db).unwrap();
        Arc::new(db)
    }

    /// 造一轮：user 说话 → assistant 调一次 bash → tool 回了正文。
    fn seed(db: &legion_core::db::Db, agent: &str) {
        let at = "2026-11-19T12:00:00.000Z";
        let m = |role: ChatRole, content: &str, id: Option<&str>| ChatMessage {
            role,
            origin: None,
            content: content.into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: id.map(String::from),
        };
        append_turn(
            db,
            &ChatTurn {
                usage: None,
                id: format!("{agent}#1"),
                agent_id: agent.into(),
                started_at: at.into(),
                elapsed_ms: Some(1200),
                end_reason: None,
                last_finish: None,
                error: None,
                messages: vec![
                    m(ChatRole::User, "我们说过的那句话", None),
                    ChatMessage {
                        reasoning: Some("我想想".into()),
                        tool_calls: vec![legion_core::domain::chat::ChatToolCall {
                            id: "c1".into(),
                            name: "bash".into(),
                            arguments: r#"{"command":"ls"}"#.into(),
                        }],
                        ..m(ChatRole::Assistant, "我看一下", None)
                    },
                    m(ChatRole::Tool, "TOOL-BODY-ONLY", Some("c1")),
                ],
                seq: None,
            },
        )
        .unwrap();
        record_tool_start(
            db,
            &ToolCallRecord {
                agent_id: agent.into(),
                turn_id: format!("{agent}#1"),
                call_id: "c1".into(),
                iter: 1,
                name: "bash".into(),
                arguments: r#"{"command":"ls"}"#.into(),
                ok: None,
                elapsed_ms: None,
                detail: None,
                result_size: None,
                started_at: at.into(),
            },
        )
        .unwrap();
    }

    /// 造一个「带假数据根」的 dump 工具 —— **绝不让测试写用户真实的 `~/.legion`**。
    fn dump_tool(
        d: Arc<legion_core::db::Db>,
        agent: &str,
        home: &std::path::Path,
    ) -> LegionChatDumpTool {
        LegionChatDumpTool::new(&LegionScope::with_audit("/tmp", d, agent))
            .with_dump_root(home.join("legion-chat-dump"))
    }

    /// ⭐⭐ 落盘成功时：文件里有话，**返回里没有正文**。
    ///
    /// 两条必须一起验 —— 只验「文件里有」的话，一个「既落盘又内联」的
    /// 实现照样绿；而那正是这个工具想避开的。
    #[tokio::test]
    async fn dump_writes_the_file_and_returns_only_the_path() {
        let d = db();
        let home = tempfile::tempdir().unwrap();
        seed(&d, "t1");

        let tool = dump_tool(d, "t1", home.path());
        let raw = tool.call(r#"{"date":"2026-11-19"}"#).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();

        assert_eq!(v["item"]["turns"], serde_json::json!(1));
        let path = v["item"]["path"].as_str().expect("必须回路径");
        let saved = std::fs::read_to_string(path).expect("文件应当真的存在");
        assert!(saved.contains("我们说过的那句话"), "{saved}");
        assert!(
            saved.contains("> 我想想"),
            "思考要在（带 `> ` 前缀）：{saved}"
        );

        // ⚠️ 反方向 ①：返回的 JSON 里**不许**出现正文
        assert!(!raw.contains("我们说过的那句话"), "内容只能走文件：{raw}");
        // ⚠️ 反方向 ②：工具结果正文**一个字都不许**进这个档（那是 audit 档的活）
        assert!(
            !saved.contains("TOOL-BODY-ONLY"),
            "工具正文不该被抄进聊天档：{saved}"
        );
        assert!(saved.contains("audit seq="), "要给指针：{saved}");

        assert!(
            path.contains("chat-dump"),
            "落在数据根的 chat-dump 下：{path}"
        );
        assert!(path.ends_with("2026-11-19.txt"), "文件名就是日期：{path}");
    }

    /// 那天真没聊：**不建空文件**，而且要把「哪几天有」指出来。
    #[tokio::test]
    async fn dump_for_an_empty_day_points_at_days_that_have_data() {
        let d = db();
        let home = tempfile::tempdir().unwrap();
        seed(&d, "t1"); // 11-19 有

        let tool = dump_tool(d, "t1", home.path());
        let raw = tool.call(r#"{"date":"2026-11-17"}"#).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();

        assert_eq!(v["item"]["turns"], serde_json::json!(0));
        assert!(v["item"]["path"].is_null(), "0 轮就不该产文件");
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("没有聊天记录"), "{msg}");
        assert!(
            msg.contains("2026-11-19"),
            "要报出有记录的日子，否则它只能猜：{msg}"
        );
        assert!(
            !home
                .path()
                .join("legion-chat-dump/t1/2026-11-17.txt")
                .exists(),
            "0 轮的天不许建空文件"
        );
    }

    /// 日期写错就**报错**，不猜。
    #[tokio::test]
    async fn dump_rejects_a_malformed_date() {
        let d = db();
        let home = tempfile::tempdir().unwrap();
        let tool = dump_tool(d, "t1", home.path());
        let err = tool
            .call(r#"{"date":"2026-13-45"}"#)
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("YYYY-MM-DD"), "要告诉它合法写法：{err}");
        assert!(err.contains("2026-13-45"), "要把收到的东西原样回显：{err}");
    }

    /// 只看自己的。
    #[tokio::test]
    async fn dump_never_shows_another_agents_day() {
        let d = db();
        let home = tempfile::tempdir().unwrap();
        seed(&d, "t3");

        let tool = dump_tool(d, "t1", home.path());
        let v: serde_json::Value =
            serde_json::from_str(&tool.call(r#"{"date":"2026-11-19"}"#).await.unwrap()).unwrap();
        assert_eq!(v["item"]["turns"], serde_json::json!(0), "t1 那天没聊");
        assert!(!v.to_string().contains("我们说过的那句话"));
    }

    /// 没库时也要说「看不到」，不是「0 轮」。
    #[tokio::test]
    async fn dump_without_library_says_cannot_see() {
        let tool = LegionChatDumpTool::new(&LegionScope::bare("/tmp"));
        let v: serde_json::Value = serde_json::from_str(&tool.call("{}").await.unwrap()).unwrap();
        assert_eq!(v["status"]["available"], serde_json::json!(false));
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("看不到"), "{msg}");
        assert!(msg.contains("不是「0 轮」"), "要明确否认 0 轮：{msg}");
    }
}
