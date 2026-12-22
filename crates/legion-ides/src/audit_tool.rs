//! `legion_audit` / `legion_audit_detail` 的**执行体**。
//!
//! 查的是「这个 agent 自己干过什么」（`chat_tool_call` 表）。
//!
//! # ⚠️ 为什么是两个工具，不是一个带 `detail: true`
//!
//! | 方案 | 好处 | 坏处 |
//! |---|---|---|
//! | 一个 tool + `detail` 布尔 | toolset 不膨胀 | ⚠️「空参读什么」歧义爆炸（流水账没有「当前值」）；而且 `detail` 是个布尔开关 —— 正是 §9.2 要戒的形状 |
//! | **两个 tool**（本实现） | description 各自干净，agent 不易用错 | toolset 多一个 |
//!
//! 判据来自 `docs/tool-design.md` §9.5：**列表瘦 / 详情胖**，
//! 体积问题用**两级**解，不用**截断**解。
//!
//! # ⚠️⚠️ 四条边界（写进 description，也是实现纪律）
//!
//! 1. **只读** —— 不能删、不能清空。清库是**人的动作**（`delete_agent_history` 不是工具）
//! 2. **默认只看自己，跨 agent 必须显式要** —— `agent_id` 在构造时绑死，`scope` 不传
//!    就是它。要看别人的，得显式传 `scope: "all"` 或 `scope: "<id>"`，而且：
//!    - 结果里**每行都带属主 `agent_id`**（`ToolCallBrief::agent_id`）
//!    - `status.scope` 说明**这次实际查的是谁**
//!    - 跨 agent 时 `message` 里点名一句「这些是**别的 agent** 的流水」
//!    - `detail` 取到别人的，也在 `message` 里点名
//!
//!    ⚠️ **这同一条在 2026-11-25（#950）之前是反的**：那时写的是「查询条件里**没有**
//!    『查别人的』这个口子（⚠️ 曾经写的是「**结构上**够不到」——**那句是吹的**，
//!    见下面第五条）」。现在把这个口子开了，靠的就不是「没有入口」，而是
//!    **「显式 + 逐行标注」** —— 这两件事不能只做一半。
//! 3. **`ok` ≠ 业务成功** —— 上游 `ok = detail.is_none()`，`read` 一个不存在的文件也 `ok=true`
//! 4. **没有库时如实说看不到** —— 不是「0 条」（0 和「不知道」是两件事）
//! 5. **⚠️ `legion_audit_dump` 落盘的文件，文件系统层面挡不住别的 agent**
//!
//! 第 5 条是 2026-11-20 加调档时**主动降级**的一条承诺，写在这里免得下一个人
//! 接着拿「结构约束」自我安慰：
//!
//! | | 列表 / 详情 | 调档的文件 |
//! |---|---|---|
//! | 是谁在挡 | 查询条件（接口层） | **没人挡** |
//! | 别的 agent 能不能看 | 不能（要传自己的 id） | **能**：一句 `cat $TMPDIR/legion-audit-dump/t3/*.txt` |
//!
//! 而且这**不是新开的口子**：`~/.legion/legion.db` 本身就是 `-rw-r--r--`，
//! 任何 agent 一句 `sqlite3` 就能查全库。落盘只是把文件系统层面本来就存在的事实
//! 摆到台面上。**同用户的 agent 之间挡不住，也不需要挡** —— 那不是这个工具能解决的事。
//!
//! ⇒ 所以别写「spill 目录随机命名 / 权限 700 就够了」：随机名挡不住 `ls`，
//! 而权限只是让人多开一个 `sudo`。

use anyhow::{Context, Result};
use async_trait::async_trait;
use chrono::{Local, NaiveDate};
use ides_core::tool::{Tool, ToolSpec};

use legion_core::chat_log::{self, ToolCallScope, AUDIT_MAX_PAGE_SIZE};
use legion_core::domain::chat::{OkFilter, ToolCallQuery};

use crate::scope::{AuditTarget, LegionScope};
use crate::tools::platform_spec;

/// 拼一个「没有库」的返回 —— 必须**明说看不到**，不能说 0 条。
fn no_library(reason: &str) -> String {
    serde_json::json!({
        "items": [],
        "status": {
            "matched": null,
            "scanned": null,
            "returned": 0,
            "hasMore": false,
            "available": false,
        },
        "changed": [],
        "message": format!(
            "看不到工具流水：{reason}。\n\
             ⚠️ 这不是「0 条」—— 是**读不到**。别据此说「你没调用过工具」。"
        ),
    })
    .to_string()
}

/// 把字符串参数取出来（空串当没给）。
fn opt_str(v: &serde_json::Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_args(arguments: &str) -> Result<serde_json::Value> {
    if arguments.trim().is_empty() {
        // ⚠️ 空参数是**正当用法**（空参 = 看最近几条）
        return Ok(serde_json::json!({}));
    }
    serde_json::from_str(arguments)
        .with_context(|| format!("参数不是合法 JSON（收到：{arguments}）"))
}

// ───────────────────────── 列表 ─────────────────────────

pub struct LegionAuditTool {
    audit: Option<AuditTarget>,
}

impl LegionAuditTool {
    pub fn new(scope: &LegionScope) -> Self {
        Self {
            audit: scope.audit_target().cloned(),
        }
    }
}

#[async_trait]
impl Tool for LegionAuditTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_audit")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let Some(target) = &self.audit else {
            // ⚠️ 没有库 ⇒ 如实说看不到（不是 0 条）
            return Ok(no_library("这个环境没有接聊天记录库"));
        };

        // `ok` 三态 —— 认不出来的值**报错不猜**（猜错会让 agent 以为筛过了）
        let ok = match opt_str(&args, "ok") {
            None => None,
            Some(s) => Some(OkFilter::parse(&s).ok_or_else(|| {
                anyhow::anyhow!("`ok` 只能是 \"succeeded\" / \"failed\" / \"pending\"，收到 {s:?}")
            })?),
        };

        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize);
        let cursor = args.get("cursor").and_then(|v| v.as_i64());

        let q = ToolCallQuery {
            name: opt_str(&args, "name"),
            ok,
            q: opt_str(&args, "q"),
            from: opt_str(&args, "from"),
            to: opt_str(&args, "to"),
            limit,
            cursor,
        };

        // ── scope：**默认 self**（#950）──
        //
        // 三态：不传 / "self" ⇒ 自己；"all" ⇒ 全库；其他非空串 ⇒ 当 agent_id 用。
        //
        // ⚠️ **不校验那个 id 存不存在** —— 查不到就是 0 条 + 一句提示。
        //    静默改成 self 会造出最坏的一种假：agent 以为「查了别人、结果 0 条」，
        //    而实际上它查的是自己。
        let me = target.agent_id().to_owned();
        let scope_arg = opt_str(&args, "scope");
        // 实际生效的 scope 标签 —— 写进 `status.scope`，让调用方一眼看到"这次查的是谁"
        let scope_label = match scope_arg.as_deref() {
            None | Some("self") => me.clone(),
            Some("all") => "all".to_owned(),
            Some(other) => other.to_owned(),
        };

        // ⚠️ 必须 clone Arc 进 spawn_blocking —— 借 `&self` 的引用活不到任务里
        let db = target.db().clone();
        let query_agent = me.clone();
        // ⚠️ SQLite 是阻塞的 ⇒ 别卡在 async 线程上
        let page = tokio::task::spawn_blocking(move || {
            // ⚠️ `ToolCallScope` 借 agent id，所以得**在闭包里现造** ——
            //    在外面造好再 move 进来会因为借用不满足 `'static` 被拒。
            let scope = match scope_arg.as_deref() {
                None | Some("self") => ToolCallScope::Agent(&query_agent),
                Some("all") => ToolCallScope::All,
                Some(other) => ToolCallScope::Agent(other),
            };
            chat_log::list_tool_calls_scoped(&db, scope, &q)
        })
        .await
        .context("审计查询任务挂了")??;

        // ── 统一信封（docs/tool-design.md §0.5.4）：根 / status / changed ──
        //
        // ⚠️⚠️ `available` **两种路径都必须有**。
        //    第一版只在「没有库」时给 `available: false`，正常返回里没这个键 ——
        //    于是 agent 读 `status.available` 拿到 `undefined`，
        //    而 `if (status.available)` 对 `undefined` 是 **falsy** ⇒
        //    **把「能查到」误判成「看不到」**。
        //
        // ⇒ 判据：**同一个字段，两条路都得有值**。只在一条分支给，
        //   等于让另一条分支产生「缺省即否定」的歧义。
        let mut status = serde_json::to_value(&page.status).unwrap_or_default();
        status["available"] = serde_json::json!(true);
        // ⚠️ 这条不能省：`scanned` 的分母随 scope 变（自己 vs 全库），
        //    不给 `scope`，调用方没法知道那个数是什么的分母。
        status["scope"] = serde_json::json!(scope_label);

        let mut out = serde_json::json!({
            "items": page.items,
            "status": status,
            "changed": [],   // ⭐ 读操作给 []，不是省略
            "nextCursor": page.next_cursor,
        });

        // ── 提示语：可能同时命中多条，所以**收集再拼**，不互相覆盖 ──
        let mut notes: Vec<String> = Vec::new();

        // ⚠️ limit 被夹了必须说 —— 不许让 agent 以为它看见了全部
        if page.status.limit_clamped() {
            notes.push(format!(
                "⚠️ 你要 {} 条，一次最多给 {} 条（已按 {} 条返回）。用 nextCursor 翻页。",
                page.status.limit_requested.unwrap_or(0),
                AUDIT_MAX_PAGE_SIZE,
                page.status.limit_applied,
            ));
        }

        // ⚠️ 跨 agent 必须**在 message 里点明**，不能只靠调用方自己逐行看 `agentId`。
        //    agent 读 message 的频率远高于逐行看字段；不说这一句，
        //    它会把别人删的东西写进「我干过什么」的叙事里 —— 那正是 #950 要解决的问题本身。
        let is_foreign = scope_label != me;
        if is_foreign {
            notes.push(format!(
                "⚠️ 这些是**别的 agent** 的流水（scope = `{scope_label}`），不是你自己的。\
                 \n每行的 `agentId` 是**这条的属主**，不是你。"
            ));
        }

        // `0 条` 有两种含义（不存在 / 真没干过），**必须分开说，且明确不替你改 scope**
        if is_foreign && scope_label != "all" && page.status.scanned == 0 {
            notes.push(format!(
                "⚠️ agent `{scope_label}` 在库里**一条流水都没有** —— \
                 这个 id 可能不存在，也可能它真没调用过工具。\
                 我没有把它换成你自己（没静默改 scope）。"
            ));
        }

        if !notes.is_empty() {
            out["message"] = serde_json::json!(notes.join("\n\n"));
        }

        Ok(out.to_string())
    }
}

// ───────────────────────── 详情 ─────────────────────────

pub struct LegionAuditDetailTool {
    audit: Option<AuditTarget>,
}

impl LegionAuditDetailTool {
    pub fn new(scope: &LegionScope) -> Self {
        Self {
            audit: scope.audit_target().cloned(),
        }
    }
}

#[async_trait]
impl Tool for LegionAuditDetailTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_audit_detail")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let Some(target) = &self.audit else {
            return Ok(no_library("这个环境没有接聊天记录库"));
        };

        // ⚠️ `id` 必填 —— 详情没有「当前值」这个概念（流水账不是资源型）
        let id = args.get("id").and_then(|v| v.as_i64()).ok_or_else(|| {
            anyhow::anyhow!(
                "`id` 必填（就是列表里的 `seq`）。\n\
                     详情没有「当前值」可读 —— 先用 legion_audit 拿到 seq。"
            )
        })?;

        // ⚠️ 必须 clone Arc 进 spawn_blocking —— 借 `&self` 的引用活不到任务里
        //
        // ⚠️⚠️ 这单（#950，煊 11-24 拍板）**取消了 agent 过滤**：`seq` 是
        //    `AUTOINCREMENT` 主键、全库唯一，不存在串号。想看别人的，列表里
        //    已经能拿到 seq 和 agentId，详情只是展开同一条。
        //
        //    多要一个 `scope` 参数就是多一个调用方会漏传的地方 —— 靠纪律兜，不是靠结构。
        let db = target.db().clone();
        let me = target.agent_id().to_owned();
        let got = tokio::task::spawn_blocking(move || chat_log::get_tool_call(&db, id))
            .await
            .context("审计详情任务挂了")??;

        match got {
            Some(rec) => {
                // ⚠️ 先取属主再 move —— `rec` 进 `json!` 之后就拿不到了
                let owner = rec.agent_id.clone();
                let mut out = serde_json::json!({
                    "item": rec,
                    "changed": [],
                });
                // ⚠️ 取到别人的必须**点名**：这个工具现在故意不按 agent 过滤，
                //    不说这一句，agent 会把它当成自己干过的事写进叙事里。
                if owner != me {
                    out["message"] = serde_json::json!(format!(
                        "⚠️ 这条是 agent `{owner}` 的流水，**不是你的**。"
                    ));
                }
                Ok(out.to_string())
            }
            None => Ok(serde_json::json!({
                "item": null,
                "changed": [],
                "status": { "available": true, "found": false },
                "message": format!(
                    "没有 seq = {id} 的记录。\n\
                     ⚠️ 详情**不按 agent 过滤**（#950），所以「属于别人」不再是理由 ——\n\
                     seq 不连续，删库/换库都会跳号。"
                ),
            })
            .to_string()),
        }
    }
}

// ───────────────────── 调档：一天一档 ─────────────────────

/// 落完盘之后要回的东西（`DayDump` 里那 1 MB 正文**不往回调**）。
struct Dumped {
    date: String,
    calls: usize,
    result_bytes: usize,
    missing: usize,
    unfinished: usize,
    /// 真的落了文件才有（0 条时不建空文件 —— 空文件会被误读成「那天没干活」）
    path: Option<std::path::PathBuf>,
    /// 落盘文件的大小。
    ///
    /// ⚠️ 跟 `result_bytes` **不是同一个数**（差文件头 + `args:` 行 + 分隔），
    /// 两个都报出来 —— 否则用户在 Finder 里看到 1.83 MB、消息里写着 1.31 MB，
    /// 会以为一边算错了。
    file_bytes: usize,
    /// 0 条时用来指路：这个 agent 最近的哪些天有记录
    recent: Vec<(String, usize)>,
}

/// `legion_audit_dump` —— 把**一整天的工具调用连结果全文**落成一个文件，只回路径。
///
/// # 为什么是「给路径」而不是「返回内容」
///
/// 工具结果本来就全量进过上下文（这就是 agent 只记得最近几轮的原因）。
/// 一天 825 条 / 1.37 MB（实测）—— **塞不回来**。
/// 而给一个文件路径之后，agent 自己就有三种看法：
///
/// ```text
/// grep -n '^## '  文件          → 这一天的调用清单
/// grep -n 'seq=9' 文件          → 直接跳过去
/// read 路径 offset=N limit=200  → 只看那一段
/// ```
///
/// ## ⚠️ 跟「截断」的区别（这条是这个设计存在的理由）
///
/// | | 截断 | 调档 |
/// |---|---|---|
/// | 剩下的那部分 | **没了** | **在隔壁文件里** |
/// | 谁决定给你多少 | 实现方 | **你**（grep / read 自己控制） |
/// | 能不能反悔 | 不能 | 能（再读一段） |
///
/// ⇒ 判据：**不替 agent 决定「你要多少」**，只告诉它东西在哪。
pub struct LegionAuditDumpTool {
    audit: Option<AuditTarget>,
    /// ⭐ 落盘根 —— 默认 [`legion_core::paths::audit_dump_root`]（系统临时目录）。
    ///
    /// ⚠️ **为什么要能注入**：测试绝不能往真实 `TMPDIR` 里写东西 ——
    /// 否则「你机器上之前调过什么档」会变成测试的隐藏输入。
    /// 跟 `LegionMcpTool::roots` 同一条纪律。
    ///
    /// ⚠️ 注意它**不是** `Roots` 的成员 —— 调档文件不在数据根里（那是缓存，
    /// 系统自己会清）。早先版本从 `Roots` 派生，读起来像是「跟资产住一起」，
    /// 实际不是。
    dump_root: Option<std::path::PathBuf>,
}

impl LegionAuditDumpTool {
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
            .unwrap_or_else(legion_core::paths::audit_dump_root)
    }
}

#[async_trait]
impl Tool for LegionAuditDumpTool {
    fn spec(&self) -> ToolSpec {
        platform_spec("legion_audit_dump")
    }

    async fn call(&self, arguments: &str) -> Result<String> {
        let args = parse_args(arguments)?;

        let Some(target) = &self.audit else {
            return Ok(no_library("这个环境没有接聊天记录库"));
        };

        // ── 日期与时区：都是**执行层的事实**，不让 agent 传偏移 ──
        //
        // ⚠️ 让 agent 传 `tzOffsetMinutes` 看着「更灵活」，实际是让它编一个
        //    它自己都不知道的值 —— 它只能靠猜。本地时区**这台机器知道**。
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
        let out = tokio::task::spawn_blocking(move || -> Result<Dumped> {
            let dump = chat_log::dump_day(&db, &agent, day, tz_minutes)?;

            if dump.calls == 0 {
                // ⚠️ 不建空文件：一个 0 条的文件跟「那天没干活」长得一模一样，
                //    而真正的信息是「这两天有」，得指路。
                let recent = chat_log::days_with_calls(&db, &agent, tz_minutes, 7)?;
                return Ok(Dumped {
                    date: dump.date,
                    calls: 0,
                    result_bytes: 0,
                    missing: 0,
                    unfinished: 0,
                    path: None,
                    recent,
                    file_bytes: 0,
                });
            }

            std::fs::create_dir_all(&dir)
                .with_context(|| format!("建目录失败：{}", dir.display()))?;
            std::fs::write(&path, &dump.content)
                .with_context(|| format!("写文件失败：{}", path.display()))?;
            let file_bytes = std::fs::metadata(&path)
                .map(|m| m.len() as usize)
                .unwrap_or(0);

            Ok(Dumped {
                date: dump.date,
                calls: dump.calls,
                result_bytes: dump.result_bytes,
                missing: dump.missing,
                unfinished: dump.unfinished,
                path: Some(path),
                recent: Vec::new(),
                file_bytes,
            })
        })
        .await
        .context("调档任务挂了")??;

        // ── 0 条：说清「确实没有」，并把「哪些天有」摆出来 ──
        if out.calls == 0 {
            let mut msg = format!(
                "{} 这一天（本地时间）没有工具调用记录。\n\
                 ⚠️ 这是「确实没有」，不是「看不到」—— 库是通的，只是那天你没调过工具。",
                out.date
            );
            if out.recent.is_empty() {
                msg.push_str("\n📭 这个 agent 一条调用记录都没有。");
            } else {
                let days: Vec<String> = out
                    .recent
                    .iter()
                    .map(|(d, n)| format!("{d}（{n} 条）"))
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
                    "calls": 0,
                },
                "status": { "available": true },
                "changed": [],
                "message": msg,
            })
            .to_string());
        }

        let path = out
            .path
            .expect("calls > 0 必然落了盘")
            .display()
            .to_string();
        let mut msg = format!(
            "✅ 已落盘：{} 条 / 结果正文 {}（文件 {}）。\n\n\
             怎么读（**先看索引，再挑着看**）：\n\
             · `grep -n '^## ' {path}` —— 这一天全部的调用\n\
             · `grep -n 'seq=12345' {path}` —— 直接跳到那一条\n\
             · `read {path} offset=<行号> limit=200` —— 只看那一段",
            out.calls,
            human_bytes(out.result_bytes),
            human_bytes(out.file_bytes),
        );
        if out.missing > 0 {
            msg.push_str(&format!(
                "\n\n⚠️ 有 {} 条写着「结果丢了」—— 那些是**有过但没落盘就中断**的，不是空输出。",
                out.missing
            ));
        }
        if out.unfinished > 0 {
            msg.push_str(&format!(
                "\n⚠️ 有 {} 条写着「没有结果」—— 那些是调用没跑完，本来就没有输出。",
                out.unfinished
            ));
        }
        msg.push_str(
            "\n\n💡 这个文件是**缓存**：库里才是真相源，删了下次调会重新生成。\n\
             ⚠️ 不在**这个工具**的返回里——内容只走文件。",
        );

        Ok(serde_json::json!({
            "item": {
                "date": out.date,
                "path": path,
                "calls": out.calls,
                "resultBytes": out.result_bytes,
                "fileBytes": out.file_bytes,
                "missing": out.missing,
                "unfinished": out.unfinished,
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
    use legion_core::domain::chat::ToolCallRecord;
    use std::sync::Arc;

    fn db() -> Arc<legion_core::db::Db> {
        let db = legion_core::db::Db::open_in_memory().unwrap();
        chat_log::migrate(&db).unwrap();
        Arc::new(db)
    }

    fn seed(db: &legion_core::db::Db, agent: &str) {
        chat_log::record_tool_start(
            db,
            &ToolCallRecord {
                agent_id: agent.into(),
                turn_id: format!("{agent}#1"),
                call_id: "c1".into(),
                iter: 1,
                name: "read".into(),
                arguments: r#"{"path":"a.rs"}"#.into(),
                ok: None,
                elapsed_ms: None,
                detail: None,
                result_size: None,
                started_at: "2026-10-28T01:00:00Z".into(),
            },
        )
        .unwrap();
    }

    async fn call(tool: &LegionAuditTool, args: &str) -> serde_json::Value {
        serde_json::from_str(&tool.call(args).await.unwrap()).unwrap()
    }

    /// ⭐⭐ `available` 两条路都得有 —— 只在一条分支给，
    /// 另一条读出来是 `undefined`，而 `if (undefined)` 是 falsy ⇒ 误判成「看不到」。
    #[tokio::test]
    async fn available_is_present_on_both_paths() {
        // ① 有库
        let d = db();
        seed(&d, "t1");
        let ok = call(
            &LegionAuditTool::new(&LegionScope::with_audit("/tmp", d, "t1")),
            "",
        )
        .await;
        assert_eq!(
            ok["status"]["available"],
            serde_json::json!(true),
            "能查到时必须显式 available=true（不能靠缺省）"
        );

        // ② 没库
        let none = call(&LegionAuditTool::new(&LegionScope::bare("/tmp")), "").await;
        assert_eq!(none["status"]["available"], serde_json::json!(false));
    }

    /// 没库时**不能崩**，而且必须说「看不到」而不是「0 条」。
    #[tokio::test]
    async fn no_library_says_cannot_see_not_zero() {
        let v = call(&LegionAuditTool::new(&LegionScope::bare("/tmp")), "").await;
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("看不到"), "要说「看不到」，实际：{msg}");
        assert!(
            msg.contains("不是「0 条」"),
            "要明确否认「0 条」的解读，实际：{msg}"
        );
        // matched/scanned 是 null，不是 0 —— 0 会被读成「确实没有」
        assert!(v["status"]["matched"].is_null(), "未知必须是 null，不是 0");
        assert!(v["status"]["scanned"].is_null());
    }

    /// `ok` 只认三个值，认不出来的**报错不猜**。
    ///
    /// ⚠️ 猜（比如把 `onlyFailed` 当成 `failed`）会让 agent 以为筛过了。
    #[tokio::test]
    async fn unknown_ok_value_is_an_error_not_a_guess() {
        let d = db();
        let tool = LegionAuditTool::new(&LegionScope::with_audit("/tmp", d, "t1"));
        let err = tool.call(r#"{"ok":"onlyFailed"}"#).await.unwrap_err();
        let msg = err.to_string();
        assert!(msg.contains("succeeded"), "报错要说清合法值：{msg}");
        assert!(msg.contains("pending"));
    }

    /// 详情 **必须**给 `id` —— 流水账没有「当前值」可读。
    #[tokio::test]
    async fn detail_requires_id() {
        let d = db();
        let tool = LegionAuditDetailTool::new(&LegionScope::with_audit("/tmp", d, "t1"));
        let err = tool.call("{}").await.unwrap_err();
        assert!(err.to_string().contains("id"));
    }

    /// 详情读不到时返回 `null` + 解释，**不报错**。
    ///
    /// ⚠️ #950 之后这条的语义反过来了：详情**不再按 agent 过滤**，所以
    /// 「可能是别人的」不再是查不到的理由 —— 再这么说就是**假话**，会让 agent
    /// 以为「我得换个 scope 再试」，而它已经什么 scope 都不用传了。
    ///
    /// 所以判据从「两种可能都要提」改成三件：**点名是哪个 seq**、
    /// **说清为什么不按 agent 过滤**、**禁止再暗示越权**（负向 —— 这才是本次改动的方向）。
    #[tokio::test]
    async fn detail_missing_returns_null_with_explanation() {
        let d = db();
        let tool = LegionAuditDetailTool::new(&LegionScope::with_audit("/tmp", d, "t1"));
        let v: serde_json::Value =
            serde_json::from_str(&tool.call(r#"{"id":999}"#).await.unwrap()).unwrap();
        assert!(v["item"].is_null());
        let msg = v["message"].as_str().unwrap_or_default();
        // ① 必须点名是哪个 seq —— 不点名，agent 无法判断是查错了还是真没了
        assert!(msg.contains("999"), "要点名 seq：{msg}");
        // ② 必须解释新语义：为什么这次查不到**不是**因为越权
        assert!(
            msg.contains("不按 agent 过滤"),
            "要说清详情不按 agent 过滤，否则 agent 会以为换个 scope 就能查到：{msg}"
        );
        // ③ 负向：不许再出现「越权」类的旧解释
        for stale in ["别的 agent", "只能看自己的", "越权"] {
            assert!(
                !msg.contains(stale),
                "#950 之后详情跨 agent 可查，「{stale}」是过期解释，会误导 agent 去改 scope：{msg}"
            );
        }
    }

    /// 空参数串是**正当用法**（= 看最近几条），不是错误。
    #[tokio::test]
    async fn empty_arguments_is_valid() {
        let d = db();
        seed(&d, "t1");
        let v = call(
            &LegionAuditTool::new(&LegionScope::with_audit("/tmp", d, "t1")),
            "",
        )
        .await;
        assert_eq!(v["status"]["matched"], serde_json::json!(1));
    }

    // ═══════════════ 调档（`legion_audit_dump`）═══════════════

    /// 一条调用 + 它真的结果正文（`dump` 要经过 turn → message 两条 join）。
    ///
    /// ⚠️ `started_at` 一律用 **12:00Z**：这样 UTC、东八区、西五区都落在同一天，
    /// 测试结果不取决于跑在哪台机器上。
    fn seed_with_result(db: &legion_core::db::Db, agent: &str, call_id: &str, result: &str) {
        use legion_core::domain::chat::{ChatMessage, ChatRole, ChatTurn};
        let at = "2026-11-19T12:00:00.000Z";
        let turn_id = format!("{agent}#{call_id}");
        let plain = |role: ChatRole, content: &str, tool_call_id: Option<&str>| ChatMessage {
            role,
            origin: None,
            content: content.into(),
            parts: vec![],
            reasoning: None,
            tool_calls: vec![],
            tool_call_id: tool_call_id.map(String::from),
        };
        chat_log::append_turn(
            db,
            &ChatTurn {
                usage: None,
                id: turn_id.clone(),
                agent_id: agent.into(),
                started_at: at.into(),
                elapsed_ms: None,
                end_reason: None,
                last_finish: None,
                error: None,
                messages: vec![
                    plain(ChatRole::User, "跑一下", None),
                    plain(ChatRole::Tool, result, Some(call_id)),
                ],
                seq: None,
            },
        )
        .unwrap();
        chat_log::record_tool_start(
            db,
            &ToolCallRecord {
                agent_id: agent.into(),
                turn_id,
                call_id: call_id.into(),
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
    ) -> LegionAuditDumpTool {
        LegionAuditDumpTool::new(&LegionScope::with_audit("/tmp", d, agent))
            .with_dump_root(home.join("legion-audit-dump"))
    }

    /// ⭐⭐ 落盘成功时：文件里有全文，**返回里没有全文**。
    ///
    /// 这两条必须一起验 —— 只验「文件里有」的话，一个「既落盘又内联」的
    /// 实现照样绿；而那正是这个工具想避开的（一天 1.4 MB 塞回上下文）。
    #[tokio::test]
    async fn dump_writes_the_file_and_returns_only_the_path() {
        let d = db();
        let home = tempfile::tempdir().unwrap();
        seed_with_result(&d, "t1", "c1", "THE-WHOLE-OUTPUT");

        let tool = dump_tool(d, "t1", home.path());
        let raw = tool.call(r#"{"date":"2026-11-19"}"#).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();

        assert_eq!(v["item"]["calls"], serde_json::json!(1));
        let path = v["item"]["path"].as_str().expect("必须回路径");
        let saved = std::fs::read_to_string(path).expect("文件应当真的存在");
        assert!(
            saved.contains("THE-WHOLE-OUTPUT"),
            "结果正文必须在文件里：{saved}"
        );

        // ⚠️ 反方向：返回的 JSON 里**不许**出现正文
        assert!(
            !raw.contains("THE-WHOLE-OUTPUT"),
            "内容只能走文件，不能又跑回上下文：{raw}"
        );
        // 落盘位置要有结构（数据根 / agent / 日期.txt）
        assert!(
            path.contains("audit-dump"),
            "要落在数据根的 audit-dump 下：{path}"
        );
        assert!(path.ends_with("2026-11-19.txt"), "文件名就是日期：{path}");
    }

    /// 那天真没干活：**不建空文件**，而且要把「哪几天有」指出来。
    ///
    /// ⚠️ 只回一句「没有记录」不够 —— agent 分不清是「那天没干活」
    /// 还是「我把日子算错了」，它会一天一天地猜。
    #[tokio::test]
    async fn dump_for_an_empty_day_points_at_days_that_have_data() {
        let d = db();
        let home = tempfile::tempdir().unwrap();
        seed_with_result(&d, "t1", "c1", "x"); // 11-19 有

        let tool = dump_tool(d, "t1", home.path());
        let raw = tool.call(r#"{"date":"2026-11-17"}"#).await.unwrap();
        let v: serde_json::Value = serde_json::from_str(&raw).unwrap();

        assert_eq!(v["item"]["calls"], serde_json::json!(0));
        assert!(v["item"]["path"].is_null(), "0 条就不该产文件");
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("没有工具调用记录"), "{msg}");
        assert!(
            msg.contains("2026-11-19"),
            "要报出有记录的日子，否则它只能猜：{msg}"
        );
        assert!(
            !home
                .path()
                .join("legion-audit-dump/t1/2026-11-17.txt")
                .exists(),
            "0 条天不许建空文件"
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

    /// 只看自己的：别人的日子里没东西。
    #[tokio::test]
    async fn dump_never_shows_another_agents_day() {
        let d = db();
        let home = tempfile::tempdir().unwrap();
        seed_with_result(&d, "t3", "c9", "t3 的东西");

        let tool = dump_tool(d, "t1", home.path());
        let v: serde_json::Value =
            serde_json::from_str(&tool.call(r#"{"date":"2026-11-19"}"#).await.unwrap()).unwrap();
        assert_eq!(v["item"]["calls"], serde_json::json!(0), "t1 那天没干活");
        assert!(
            !v.to_string().contains("t3 的东西"),
            "别人的内容一个字都不该出现"
        );
    }

    /// 没库时也要说「看不到」，不是「0 条」。
    #[tokio::test]
    async fn dump_without_library_says_cannot_see() {
        let tool = LegionAuditDumpTool::new(&LegionScope::bare("/tmp"));
        let v: serde_json::Value = serde_json::from_str(&tool.call("{}").await.unwrap()).unwrap();
        assert_eq!(v["status"]["available"], serde_json::json!(false));
        let msg = v["message"].as_str().unwrap_or_default();
        assert!(msg.contains("看不到"), "{msg}");
    }
}
