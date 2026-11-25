//! `legion_show` 的**端到端**测试：真 agent → 真装配链 → 真工具。
//!
//! # 这个测试守什么
//!
//! 单测（`src/show_tool.rs` 里那批）验的是「工具自己工作」；
//! 但 `legion_show` 曾经**只在 `PlatformToolset` 里有声明、没有 `set.add`**（issue #105）
//! —— 那种病单测发现不了（每个执行体自己都好好的）。
//!
//! ⇒ 必须让**真的 agent 循环**去调它，走 `assemble_agent` 那条真装配入口。
//!
//! # ⚠️ 两条路都不起浏览器（这是刻意的）
//!
//! | 场景 | 走到哪 | 会弹窗吗 |
//! |---|---|---|
//! | 空参（读回当前） | `document::read_current` | ❌ |
//! | 不存在的路径 | `show_external` 的 `is_file()` 检查 | ❌（**在起浏览器之前**就返回错误） |
//!
//! 「真的把窗口开出来」这件事**自动化验不了**（要人眼看、要等 CDP），
//! 只能人肉 —— 见 PR 正文的「遗留」。**不声称验过没验过的东西。**

use std::sync::Arc;

use ides_core::{AssistantReply, FakeLlm, Input, ToolCall};
use legion_core::chat_log;
use legion_core::db::Db;
use legion_core::domain::chat::{ToolCallQuery, ToolCallRecord};
mod common;

use common::agent_for_test;
use legion_ides::tool_audit::ToolAuditSink;
use legion_ides::{memory_db_path, open_memory};

fn audit_sink(db: Arc<Db>, agent: &str) -> Arc<dyn ides_core::event::EventSink> {
    Arc::new(ToolAuditSink::new(
        Arc::new(ides_core::event::NullSink),
        db,
        agent,
        "testrun",
    ))
}

/// 走到条件成立；**超时必须 panic 并说清等的是什么**。
///
/// ⚠️ 别写成「超时静默返回」—— 那会把「没等到」伪装成「值不对」，
/// 报错指向症状而不指向根因（`tool_audit_e2e.rs` 里踩过）。
async fn wait_until<F: Fn() -> bool>(f: F, what: &str) {
    for _ in 0..240 {
        if f() {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("等了 6 秒仍未成立：{what}\n（这不是抖动 —— 往上查工具有没有注册、scope 有没有绑上）");
}

fn in_memory_db() -> Arc<Db> {
    let db = Db::open_in_memory().expect("建库");
    chat_log::migrate(&db).expect("迁移");
    Arc::new(db)
}

/// 造一个 agent + 跑一个剧本，返回（审计库, agent id）。
async fn run_script(
    script: Vec<AssistantReply>,
    tool_name: &str,
    args: &str,
) -> (Arc<Db>, &'static str) {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();

    let db = in_memory_db();
    let llm = Arc::new(FakeLlm::new(script));
    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();

    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws)
        .events(audit_sink(db.clone(), "t1"))
        .chat_log(db.clone(), "t1", "testrun")
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("打开那个报告给我看看"));

    let want = tool_name.to_string();
    wait_until(
        || {
            let page = chat_log::list_tool_calls(&db, "t1", &ToolCallQuery::default()).unwrap();
            page.items.iter().any(|i| i.name == want && i.ok.is_some())
        },
        &format!("审计表里出现一条带结果的 {tool_name} 调用（参数 {args}）"),
    )
    .await;

    (db, "t1")
}

fn find_call(db: &Db, agent: &str, name: &str) -> ToolCallRecord {
    let page = chat_log::list_tool_calls(db, agent, &ToolCallQuery::default()).unwrap();
    let item = page
        .items
        .iter()
        .find(|i| i.name == name)
        .unwrap_or_else(|| panic!("该有一条 {name}"));
    chat_log::get_tool_call(db, agent, item.seq)
        .unwrap()
        .expect("详情该能查到")
}

/// ⭐⭐ 核心 ①：agent 能调到 `legion_show`，**空参读回**能拿到结果。
#[tokio::test]
async fn agent_can_call_legion_show_to_read_back() {
    let (db, agent) = run_script(
        vec![
            AssistantReply::calls(
                "我看一下现在展示的是什么",
                vec![ToolCall {
                    id: "call_show_1".into(),
                    name: "legion_show".into(),
                    arguments: "{}".into(),
                }],
            ),
            AssistantReply::text("好的"),
        ],
        "legion_show",
        "{}",
    )
    .await;

    let c = find_call(&db, agent, "legion_show");

    // ── 断言 ①：这次调用成功了 ──
    // ⚠️ 没 `set.add` 的话（issue #105 那个病）这里是 `Some(false)` + detail 报 unknown tool
    assert_eq!(
        c.ok,
        Some(true),
        "legion_show 调用失败 —— 大概是没 `set.add`（有声明无执行体）\n detail: {:?}",
        c.detail
    );

    // ── 断言 ②：返回不是空的（真读到了东西）──
    // ⚠️ 不能只看 ok：上游把业务错误也包成正常返回。要看结果有没有内容。
    assert!(
        c.result_size.unwrap_or(0) > 0,
        "返回是空的 —— ok=true 但 result_size=0 说明里面是错误信封"
    );

    // ── 断言 ③：没崩 ⇒ detail 该是空的 ──
    //
    // ⚠️ `detail` 存的是**短原因**（工具返回 `Err` / 被中断 / 未知工具），
    //    不是工具的返回内容 —— 返回全文在 `chat_message` 里，审计表只存大小。
    //    实测：正常返回时上游给的是 `Some("")` 而不是 `None` —— 所以判「空」，
    //    不判「是不是 None」（那是上游的写法细节，不是我们要守的东西）。
    let detail = c.detail.clone().unwrap_or_default();
    assert!(
        detail.is_empty(),
        "正常读回不该有错误原因（detail 是「工具崩了」的位置）：{detail}"
    );
}

/// ⭐⭐ 核心 ②：**不存在的路径** ⇒ 错误如实传到 agent（不是静默成功）。
///
/// ⚠️ 这条同时证明「参数真的交给了 `document::show`」——
/// 如果工具把 `path` 吞了，它会走「读回当前」那条路并成功。
#[tokio::test]
async fn missing_file_is_reported_to_the_agent() {
    // ⚠️ **名字必须唯一**（#697）：原来是一个固定文件名，先 `remove_file` 再断言
    //    「它不存在」。同一个 binary 里并行的测试会互抽底板，而且更阴的一种：
    //    哪天谁真往 `%TEMP%` 放了一个同名文件，这条会**假绿**（前提被破了，断言就没意义）。
    //
    // ⚠️ 但「带进程号」不算唯一（#958）：同一 test binary 里的测试跑在**同一个进程**里，
    //    `process::id()` 恒定；`subsec_nanos()` 也会重复。交给 `tempfile` 建个新目录 ——
    //    连 `remove_file` 都不需要了：「它不存在」这个前提由**构造**保证，不靠清理。
    let dir = tempfile::Builder::new()
        .prefix("legion-no-such-file-113-")
        .tempdir()
        .expect("建临时目录失败");
    let missing = dir.path().join("no-such.pdf");
    let args = format!(r#"{{"path":{}}}"#, serde_json::json!(missing));

    let (db, agent) = run_script(
        vec![
            AssistantReply::calls(
                "打开那份 PDF",
                vec![ToolCall {
                    id: "call_show_2".into(),
                    name: "legion_show".into(),
                    arguments: args.clone(),
                }],
            ),
            AssistantReply::text("打不开"),
        ],
        "legion_show",
        &args,
    )
    .await;

    let c = find_call(&db, agent, "legion_show");

    // ⭐ 打不开 = 这次调用**失败** ⇒ `ok = false` + `detail` 有原因。
    //
    // ⚠️ 这条判据反过来也说明「为什么 `show` 用 `Err` 而不是信封」：
    //    如果它返回 `Ok(错误信封)`，这里会是 `ok=true` ——
    //    agent 和运维都会以为「展示成功了」。
    assert_eq!(
        c.ok,
        Some(false),
        "打不开文件必须让 agent 看到「这次没成」（ok=false），实际 ok={:?} detail={:?}",
        c.ok,
        c.detail
    );
    let detail = c.detail.clone().unwrap_or_default();
    assert!(
        detail.contains("文件不存在"),
        "原因要传到 agent 眼前（否则它不知道去改路径）。实际 detail：{detail}"
    );
}

// ══════════════════════════════════════════════════════════════
// ⭐⭐ HTML ⇒ 右栏：**走真装配链**的接线断言（2026-11-23）
// ══════════════════════════════════════════════════════════════

/// 一个只记录「谁让我展示什么」的假界面。
///
/// 记 `(agent_id, 原件, 可写件)` —— 最后一格是 #943 的命门（PDF 要副本、不能是原件）。
#[derive(Default)]
struct RecordingPresenter {
    calls: std::sync::Mutex<Vec<(String, String, Option<String>)>>,
}

impl legion_core::document::DocPresenter for RecordingPresenter {
    fn present(
        &self,
        agent_id: &str,
        shown: &legion_core::document::ShowResult,
    ) -> Result<(), String> {
        self.calls.lock().unwrap().push((
            agent_id.to_string(),
            shown.original.clone(),
            shown.editing.clone(),
        ));
        Ok(())
    }
}

/// ⭐⭐ **接线断言**：真装配链把 `docs` 装进了 `legion_show`。
///
/// # ⚠️ 为什么这条不能用单测代替
///
/// `src/show_tool.rs` 里那批单测验的是「`LegionShowTool` 有 presenter 时会调它」。
/// 但生产装配是 `assemble_*` → `ToolDeps` → `legion_toolset` → `set.add(...)`：
/// **中间漏一行 `with_presenter`，那批单测照样全绿，而生产一次都不会调**
/// —— 用户看到的就是「agent 说打开了，屏幕上什么都没有」。
///
/// 这正是「纯函数有单测 ≠ 接线对」那一类假绿，所以必须让真 agent 循环去调它。
#[tokio::test]
async fn html_show_reaches_the_presenter_through_real_assembly() {
    // 一份真的 HTML（`show_embedded` 会先掘 `is_file()`）
    let dir = tempfile::tempdir().unwrap();
    let html = dir.path().join("报告.html");
    std::fs::write(&html, "<h1>报告</h1>").unwrap();
    let html_path = html.to_string_lossy().to_string();

    let ws = dir.path().join("ws");
    std::fs::create_dir_all(&ws).unwrap();
    let db = in_memory_db();
    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "我把报告打开给你看",
            vec![ToolCall {
                id: "call_html_1".into(),
                name: "legion_show".into(),
                arguments: serde_json::json!({ "path": html_path }).to_string(),
            }],
        ),
        AssistantReply::text("已经打开了"),
    ]));
    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();

    let presenter = Arc::new(RecordingPresenter::default());
    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws)
        .events(audit_sink(db.clone(), "t1"))
        .chat_log(db.clone(), "t1", "testrun")
        .with_docs(presenter.clone())
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("把那份报告打开"));

    wait_until(
        || !presenter.calls.lock().unwrap().is_empty(),
        "界面收到一次「展示文档」请求",
    )
    .await;

    let calls = presenter.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "一次展示只该叫一遍界面：{calls:?}");
    // ⚠️ 路径要**原样**到界面（工具不该改写 / 加前缀：界面按这个路径读文件）
    assert_eq!(calls[0].1, html_path, "路径必须原样传给界面");
    // ⭐ agent 身份也要到 —— 前端靠它决定「该不该动当前会话的右栏」
    assert_eq!(
        calls[0].0, "test-agent",
        "装配链里的身份要传到 presenter（不是空串）"
    );
}

/// ⚠️ **反面对照**：不装 `docs` 时工具会如实说「没有界面」——不能被误读成成功。
///
/// ## 为什么这条不能跟上面那条合并
///
/// 上面那条证明「装了 ⇒ 会调」；但如果**任何装配**都会调（比如 presenter 从别处
/// 冒出来），那条照样绿而语义是错的。这条从反方向钉：**不装就绝不能假装展示了**。
///
/// ⚠️ 走的是 `legion_toolset`（真装配入口）而不是直接 `LegionShowTool::new`：
/// 那样只能证明「这个类在无 presenter 时怎么说」，证明不了「装配出来的那个」是它。
#[tokio::test]
async fn real_toolset_without_docs_reports_no_ui() {
    let dir = tempfile::tempdir().unwrap();
    let html = dir.path().join("r.html");
    std::fs::write(&html, "<p>x</p>").unwrap();

    let set = legion_ides::legion_toolset(legion_ides::ToolDeps::new(
        legion_ides::scope::LegionScope::bare("/tmp"),
    ));
    let tool = set.get("legion_show").expect("legion_show 该在工具集里");

    let args = serde_json::json!({ "path": html.to_string_lossy() }).to_string();
    let out = tool.call(&args).await.expect("文件是好的，调用不该失败");
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();

    // 判据 ①：走的是**右栏那条路**（不是外部窗口）—— 否则这条测试在错误的路上
    assert_eq!(
        v["status"]["mode"],
        serde_json::json!("embedded"),
        "HTML 该走 embedded；走了 external 说明分流没生效"
    );
    // 判据 ②：没有界面时必须说出来
    let msg = v["message"].as_str().unwrap_or_default();
    assert!(msg.contains("没有界面"), "要说清没界面：{msg}");
    assert!(
        !msg.contains("已打开在右栏"),
        "没有界面时说「已打开」就是在骗 agent：{msg}"
    );
}

// ══════════════════════════════════════════════════════════════
// ⭐ 相对路径 ⇒ agent 家（issue #910 发现 1）—— 2026-11-23
// ══════════════════════════════════════════════════════════════
//
// 单测（`src/show_tool.rs`）验的是「工具自己会 join」。但这条 bug 的形状是
// **两套语义**：`write` 拼 agent 家、`legion_show` 下游 `is_file()` 拼进程 cwd。
// 只有当 agent 真的在**自己的 workspace** 里跑、真的用相对路径去 show 时，
// 「刚写成功的文件 show 却找不到」这个现象才复现得出来。

/// ⭐ **相对路径按 agent 的 workspace 解**（走真装配链）。
#[tokio::test]
async fn relative_path_resolves_against_the_agent_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    std::fs::create_dir_all(ws.join("tmp")).unwrap();
    // ⚠️ 文件**真写在家目录里**（相对路径 `tmp/报告.html` 指的就是它）
    // ⚠️ **一次 join 一个带 `/` 的相对路径**，别写 `ws.join("tmp").join("报告.html")`。
    //
    //    那两种写法在 Windows 上给出**不同的字符串**：两次 join 会把分隔符归成 `\`，
    //    而 `root.join(Path::new("tmp/x.html"))` 保留原始 `/`。同一个文件两个字符串。
    //    #912 的 windows/cargo test 正是被这个分叉抓红的 —— 生产那条是对的
    //    （跟 `FsScope::resolve` 同一个表达式），错的是这里的期望值。
    let rel = std::path::Path::new("tmp/报告.html");
    let html = ws.join(rel);
    std::fs::create_dir_all(html.parent().unwrap()).unwrap();
    std::fs::write(&html, "<h1>相对路径</h1>").unwrap();
    let want = html.to_string_lossy().to_string();

    let db = in_memory_db();
    let llm = Arc::new(FakeLlm::new(vec![
        AssistantReply::calls(
            "我把报告打开给你看",
            vec![ToolCall {
                id: "call_rel_1".into(),
                name: "legion_show".into(),
                // ⭐ 就是 agent 会写的那个形状：跟它 `write` 时用的完全一样
                arguments: serde_json::json!({ "path": "tmp/报告.html" }).to_string(),
            }],
        ),
        AssistantReply::text("已经打开了"),
    ]));
    let memory = open_memory(memory_db_path(dir.path()), llm.clone()).unwrap();

    let presenter = Arc::new(RecordingPresenter::default());
    let assembled = agent_for_test(llm, "你是一个简洁的助手。", memory, ws.clone())
        .events(audit_sink(db.clone(), "t1"))
        .chat_log(db.clone(), "t1", "testrun")
        .with_docs(presenter.clone())
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("把 tmp/报告.html 打开给我看"));

    wait_until(
        || !presenter.calls.lock().unwrap().is_empty(),
        "界面收到一次「展示文档」请求",
    )
    .await;

    let calls = presenter.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1, "一次展示只该叫一遍界面：{calls:?}");
    assert_eq!(
        calls[0].1, want,
        "相对路径必须按 **agent 的家** 解成绝对路径（界面按这个路径读文件）：{calls:?}"
    );
}
