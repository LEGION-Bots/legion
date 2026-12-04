//! **聊天记录落盘的端到端验收**。
//!
//! 判据：**别只验「hook 装上了」，要验「数据真落库了、内容对」**。
//! 装上了但没写进去，跟没装是一样的 —— 只是更难发现。
//!
//! ⚠️ 这个文件里的测试**必须走真链路**：
//! `spawn_runtime` → `submit` → LLM → `TurnEnd` hook → `chat_log::append_turn`。
//! 不 mock hook、不直接调 `append_turn`（那样验的是存储层，不是接线）。

use std::sync::Arc;

use ides_core::{FakeLlm, Input};
use legion_core::chat_log;
use legion_core::db::Db;

mod common;

use common::agent_for_test;
use legion_ides::{memory_db_path, open_memory};

/// 测试用的「家」—— **每个测试一份**（#697），跑完自动删。
fn tmp_ws() -> std::path::PathBuf {
    common::temp_home("legion-chatlog-ws-")
}

/// 空剧本的假 LLM —— 每次调用都失败（`end_reason = Failed`）。
fn fake_llm_failing() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![]))
}

/// 「说一句话就正常收尾」的假 LLM（不联网、不花钱）。
fn fake_llm() -> Arc<FakeLlm> {
    Arc::new(FakeLlm::new(vec![
        ides_core::AssistantReply::text("收到"),
        ides_core::AssistantReply::text("收到"),
        ides_core::AssistantReply::text("收到"),
        ides_core::AssistantReply::text("收到"),
    ]))
}

fn chat_db() -> Arc<Db> {
    let db = Arc::new(Db::open_in_memory().expect("开内存库"));
    chat_log::migrate(&db).expect("建表");
    db
}

/// ⭐⭐ 端到端：跑真一轮，验「库里有一轮对话，且内容对得上」。
#[tokio::test]
async fn a_real_turn_lands_in_chat_log() {
    let dir = tempfile::tempdir().unwrap();
    let memory = open_memory(memory_db_path(dir.path()), fake_llm()).unwrap();

    let db = chat_db();
    // ⭐ 装上落盘（这就是生产路径的形状，只是库在内存里）
    let assembled = agent_for_test(fake_llm(), "你是一个简洁的助手。", memory, tmp_ws())
        .chat_log(db.clone(), "t1", "testrun")
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("你好呀"));

    // 等这一轮跑完（FakeLlm 是空剧本，很快；但 TurnEnd hook 之后才落盘）
    for _ in 0..100 {
        if chat_log::count_turns(&db, "t1").unwrap() > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    // ── 断言 ①：真的落了一轮 ──
    let n = chat_log::count_turns(&db, "t1").expect("数轮数");
    assert_eq!(n, 1, "跑完一轮后，库里应当正好有 1 轮（实际 {n}）");

    // ── 断言 ②：内容对得上 ──
    let briefs = chat_log::list_turns(&db, "t1", &Default::default()).unwrap();
    let turn = chat_log::get_turn(&db, &briefs[0].id).unwrap().unwrap();

    assert_eq!(turn.agent_id, "t1");
    assert!(
        turn.id.starts_with("t1#"),
        "turn id 应当是 `{{agent_id}}#{{turn_id}}`（和前端 turnId 同构），实际 {:?}",
        turn.id
    );
    assert_eq!(
        turn.first_user_input(),
        Some("你好呀"),
        "用户那句话必须原样存下来"
    );

    // ── 断言 ③：`started_at` 不是空的、且是 ISO 格式 ──
    assert!(
        turn.started_at.ends_with('Z') && turn.started_at.contains('T'),
        "started_at 应当是 UTC ISO8601，实际 {:?}",
        turn.started_at
    );

    // ── 断言 ④：`end_reason` 正常收尾 = None（不是某个变体）──
    assert_eq!(
        turn.end_reason, None,
        "正常说完不该有结束原因（Completed → None）"
    );

    // ── 断言 ⑤：elapsed_ms **有值**（2026-10-27 改）
    //
    // 之前这里断言 `None`，理由是「前端才是唯一事实源，适配器不掐第二份表」。
    // 但那条判据的代价是**刷新后耗时永久消失**，而历史恰恰要展示它。
    //
    // 现在的立场：这不是第二份事实源，是**两个不同视角**——
    // 前端从 submit 到 done 收到（含 IPC/渲染排队），
    // 适配器从 TurnStart 到 TurnEnd（agent 真正在跑）。
    // 历史只能用后者（前端的那个只活在会话里）。
    let ms = turn.elapsed_ms.expect("适配器应当测出这一轮花了多久");
    assert!(
        ms >= 0,
        "耗时不可能是负数（用了单调时钟 Instant，不是会被校时影响的 SystemTime）"
    );

    rt.shutdown().await;
}

/// ⭐⭐ `end_reason` 真的接线通了（正向验证）。
///
/// 上游 `TurnCtx.end_reason` 是 2026-10-27 才加的（阿呆提的需求）。
/// 这条测试的作用是：**如果上游哪天把这个字段又弄丢了，这里会红**。
///
/// 用空剧本的 FakeLlm ⇒ LLM 调用失败 ⇒ `TurnEndReason::Failed`
/// ⇒ 落库时应当是 `Some(ChatTurnEnd::Failed)`，**不是 None**。
#[tokio::test]
async fn failed_turn_stores_end_reason() {
    use legion_core::domain::chat::ChatTurnEnd;

    let dir = tempfile::tempdir().unwrap();
    let memory = open_memory(memory_db_path(dir.path()), fake_llm_failing()).unwrap();

    let db = chat_db();
    let assembled = agent_for_test(fake_llm_failing(), "测试", memory, tmp_ws())
        .chat_log(db.clone(), "t1", "testrun")
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("这句会失败"));
    for _ in 0..100 {
        if chat_log::count_turns(&db, "t1").unwrap() > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let briefs = chat_log::list_turns(&db, "t1", &Default::default()).unwrap();
    assert_eq!(
        briefs.len(),
        1,
        "失败的一轮**也要存**（不然用户看到对话消失）"
    );

    let turn = chat_log::get_turn(&db, &briefs[0].id).unwrap().unwrap();
    assert_eq!(
        turn.end_reason,
        Some(ChatTurnEnd::Failed),
        "LLM 失败 ⇒ end_reason 必须是 Failed。\n\
         如果是 None：说明 `ctx.end_reason` 没接上（上游字段丢了？）。"
    );

    rt.shutdown().await;
}

/// ⚠️⚠️ **跨运行不丢数据** —— 2026-10-27 真 bug 的回归测试。
///
/// # 那条 bug
///
/// 上游 `turn_id` 是**实例内自增**（重启后从 1 重来）。而 `chat_turn.id`
/// 原来是 `{agent}#{turn_id}` ⇒ **重启后第一轮和上次运行的记录撞主键**
/// ⇒ `append_turn` 的幂等逻辑认为「这轮存过了」⇒ **静默丢弃整轮对话**。
///
/// 表现：聊了一晚上，重启后新说的几轮**库里一条都没有**，界面上还因为
/// `each_key_duplicate` 整个聊天区渲染崩溃。
///
/// # 这条测试怎么验
///
/// 模拟「两次运行」：同一个库里，两个不同的 `run_id` 各跑一轮。
/// 如果 id 里没有 run_id，第二次会被当成重复 ⇒ 库里只有 1 轮 ⇒ 红。
#[tokio::test]
async fn same_turn_id_in_two_runs_are_two_rows() {
    let db = chat_db();

    // ── 运行 A ──
    {
        let dir = tempfile::tempdir().unwrap();
        let memory = open_memory(memory_db_path(dir.path()), fake_llm()).unwrap();
        let assembled = agent_for_test(fake_llm(), "测试", memory, tmp_ws())
            .chat_log(db.clone(), "t1", "run_A")
            .build();
        let rt = legion_ides::spawn_runtime(&assembled);
        rt.submit(Input::user("第一次运行的对话"));
        for _ in 0..100 {
            if chat_log::count_turns(&db, "t1").unwrap() >= 1 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        rt.shutdown().await;
    }

    // ── 运行 B（模拟重启：turn_id 又从 1 开始，但 run_id 不同）──
    {
        let dir = tempfile::tempdir().unwrap();
        let memory = open_memory(memory_db_path(dir.path()), fake_llm()).unwrap();
        let assembled = agent_for_test(fake_llm(), "测试", memory, tmp_ws())
            .chat_log(db.clone(), "t1", "run_B")
            .build();
        let rt = legion_ides::spawn_runtime(&assembled);
        rt.submit(Input::user("重启之后的对话"));
        for _ in 0..100 {
            if chat_log::count_turns(&db, "t1").unwrap() >= 2 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        rt.shutdown().await;
    }

    let n = chat_log::count_turns(&db, "t1").unwrap();
    assert_eq!(
        n, 2,
        "两次运行各一轮 ⇒ 库里必须 2 轮（实际 {n}）。\n\
         如果只有 1 轮：说明 id 没带 run_id，重启后新一轮被幂等逻辑**静默丢弃**了 —— \
         那是数据丢失，不是显示问题。"
    );

    // 两轮内容都要在（不能只剩一轮的内容）
    let briefs = chat_log::list_turns(&db, "t1", &Default::default()).unwrap();
    let previews: Vec<&str> = briefs.iter().map(|b| b.first_user.as_str()).collect();
    assert!(previews.contains(&"重启之后的对话"), "实际：{previews:?}");
    assert!(previews.contains(&"第一次运行的对话"), "实际：{previews:?}");
}

/// ⚠️⚠️ **哨兵**：不装 `ChatLogTarget` 时不该有任何写入。
///
/// 这条守的是反方向：如果哪天 hook 变成「无论如何都装」，
/// 测试库会被污染、而且生产/测试的行为差异会消失。
#[tokio::test]
async fn without_target_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let memory = open_memory(memory_db_path(dir.path()), fake_llm_failing()).unwrap();

    let db = chat_db();
    let assembled = agent_for_test(fake_llm_failing(), "测试", memory, tmp_ws()).build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("这句不该被存"));
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    assert_eq!(
        chat_log::count_turns(&db, "t1").unwrap(),
        0,
        "没给 ChatLogTarget 就不该落盘"
    );

    rt.shutdown().await;
}

/// ⭐ **多轮累积**：跑两轮，库里应该是 2 轮、且是分开的两条。
///
/// 守的是「幂等写错成覆盖」或「turn id 撞车」这类问题。
#[tokio::test]
async fn two_turns_are_two_rows() {
    let dir = tempfile::tempdir().unwrap();
    let memory = open_memory(memory_db_path(dir.path()), fake_llm()).unwrap();

    let db = chat_db();
    let assembled = agent_for_test(fake_llm(), "测试", memory, tmp_ws())
        .chat_log(db.clone(), "t1", "testrun")
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("第一句"));
    for _ in 0..100 {
        if chat_log::count_turns(&db, "t1").unwrap() >= 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    rt.submit(Input::user("第二句"));
    for _ in 0..100 {
        if chat_log::count_turns(&db, "t1").unwrap() >= 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let n = chat_log::count_turns(&db, "t1").unwrap();
    assert_eq!(n, 2, "两轮应当两条（实际 {n}）");

    // 列表是新的在前
    let briefs = chat_log::list_turns(&db, "t1", &Default::default()).unwrap();
    assert_eq!(briefs[0].first_user, "第二句");
    assert_eq!(briefs[1].first_user, "第一句");

    rt.shutdown().await;
}

/// ⚠️⚠️ **核心哨兵**：`own_messages()` 而不是 `messages`。
///
/// `TurnCtx.messages` 含从历史注入的消息。用错的话第二轮会把
/// 「上一轮的注入 + 本轮」一起存进去 ⇒ **嵌套重复、每轮翻倍**
/// （ides-core 实测 5 轮就到 32 条）。
///
/// 判据：**第 2 轮存下来的 user 消息只该有 1 条**（本轮那句），
/// 不是 2 条（上轮 + 本轮）。
#[tokio::test]
async fn injected_history_is_not_stored_again() {
    let dir = tempfile::tempdir().unwrap();
    let memory = open_memory(memory_db_path(dir.path()), fake_llm()).unwrap();

    let db = chat_db();
    let assembled = agent_for_test(fake_llm(), "测试", memory, tmp_ws())
        .chat_log(db.clone(), "t1", "testrun")
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);

    for (i, text) in ["第一句", "第二句", "第三句"].iter().enumerate() {
        rt.submit(Input::user(*text));
        for _ in 0..100 {
            if chat_log::count_turns(&db, "t1").unwrap() > i {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    }

    let briefs = chat_log::list_turns(&db, "t1", &Default::default()).unwrap();
    assert_eq!(briefs.len(), 3, "三轮三条");

    // 每一轮里的 user 消息**只能有一条**（就是本轮那句）
    for b in &briefs {
        let turn = chat_log::get_turn(&db, &b.id).unwrap().unwrap();
        let user_count = turn.messages.iter().filter(|m| m.is_user()).count();
        assert_eq!(
            user_count, 1,
            "轮 {} 里有 {user_count} 条 user 消息 —— \n\
             说明用了 `ctx.messages`（含注入历史）而不是 `ctx.own_messages()`。\n\
             后果：每轮把历史重存一遍，嵌套重复、越滚越大。",
            b.id
        );
        // 而且那条必须**就是本轮**的话
        assert_eq!(
            turn.first_user_input(),
            Some(b.first_user.as_str()),
            "存下来的 user 消息应当是本轮那句"
        );
    }

    rt.shutdown().await;
}

// ══════════════════════════════════════════════════════════════
// ⭐ 「存下来了 → 叫一声」（2026-12-04）
// ══════════════════════════════════════════════════════════════
//
// 被传呼中心唤醒的一轮跑完，用户可能一直开着那个会话看：
// 内存里没有骨架（`chatStore.route` 对没打开过的会话整批丢事件）、
// 库里也没人重读 ⇒ 落盘侧存完得叫一声，前端才会去读。
//
// ⚠️ 这条链有个**很容易写成假绿**的形状：只断言「通知被调了」。
//    那样把通知提到 `append_turn` 之前也照样绿 —— 而那时的后果是
//    「前端收到通知就去读库，库里还没有这一轮」⇒ 读了白读。
// ⇒ 判据写在**回调内部**：被叫的那一刻，库里必须已经有这一轮。

/// 记账用的通知口 —— **在回调里回查库**，这才是这条链的判据。
struct RecordingNotifier {
    db: Arc<Db>,
    /// 每次被叫记一对 `(agent_id, 那一刻库里已有几轮)`
    calls: std::sync::Mutex<Vec<(String, usize)>>,
}

impl RecordingNotifier {
    fn new(db: Arc<Db>) -> Arc<Self> {
        Arc::new(Self {
            db,
            calls: std::sync::Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<(String, usize)> {
        self.calls.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl legion_ides::chat_log_hook::ChatLogNotifier for RecordingNotifier {
    fn turn_saved(&self, agent_id: &str) {
        // ⚠️ 数不出来就记 0（而不是编一个「大概有」）——
        //    断言要求 ≥1，所以「读不到库」会自己变红，不会假绿。
        let n = chat_log::count_turns(&self.db, agent_id).unwrap_or(0);
        self.calls
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((agent_id.to_string(), n));
    }
}

#[tokio::test]
async fn notifier_fires_after_the_turn_is_really_in_the_db() {
    let dir = tempfile::tempdir().unwrap();
    let memory = open_memory(memory_db_path(dir.path()), fake_llm()).unwrap();

    let db = chat_db();
    let notifier = RecordingNotifier::new(db.clone());
    let assembled = agent_for_test(fake_llm(), "测试", memory, tmp_ws())
        .chat_log_with_notifier(db.clone(), "t1", "testrun", notifier.clone())
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("你好呀"));

    for _ in 0..100 {
        if !notifier.calls().is_empty() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }

    let calls = notifier.calls();
    assert_eq!(
        calls.len(),
        1,
        "跑完一轮应当正好叫一次（实际 {calls:?}）—— 叫 0 次是没接上，多叫是重复通知"
    );
    assert_eq!(
        calls[0].0, "t1",
        "归属必须是这个 agent（前端靠它分「是不是你在看的那个」）"
    );
    assert!(
        calls[0].1 >= 1,
        "⚠️ 被叫的那一刻库里就该有这一轮（实际 {}）——\
         0 说明通知跑到 `append_turn` 前面去了，前端收到通知去读库会读个空",
        calls[0].1
    );

    rt.shutdown().await;
}

/// ⚠️ **落盘失败不许叫**（负向对照）。
///
/// 构造方式：库不给它建表（不调 `chat_log::migrate`）⇒ `append_turn` 必失败。
/// 而这一轮**真的跑完了**（用 `Recorder` 等终态）—— 否则「没叫」只能说明
/// 测试没跑起来，那是零分辨力的假绿。
#[tokio::test]
async fn notifier_stays_silent_when_the_write_fails() {
    let dir = tempfile::tempdir().unwrap();
    let memory = open_memory(memory_db_path(dir.path()), fake_llm()).unwrap();

    // ⚠️ 故意不 `chat_log::migrate` —— 表不存在，写必失败
    let db = Arc::new(Db::open_in_memory().expect("开内存库"));
    let notifier = RecordingNotifier::new(db.clone());
    // ⚠️ 收 ides-core 的 `EventSink`（`common::Recorder` 实现的是 legion-core
    //    那条 `AgentEventSink`，两者不是同一个 trait —— 别照着 host.rs 抄）。
    let sink = Arc::new(ides_core::event::CollectSink::new());
    let assembled = agent_for_test(fake_llm(), "测试", memory, tmp_ws())
        .events(sink.clone())
        .chat_log_with_notifier(db.clone(), "t1", "testrun", notifier.clone())
        .build();

    let rt = legion_ides::spawn_runtime(&assembled);
    rt.submit(Input::user("你好呀"));

    // 先立正对照：这一轮**真的跑完了**
    let ended = || {
        sink.snapshot().iter().any(|e| {
            matches!(
                e,
                ides_core::AgentEvent::Done { .. } | ides_core::AgentEvent::Error { .. }
            )
        })
    };
    for _ in 0..200 {
        if ended() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(ended(), "应当收到终态 —— 否则「没叫」什么都没证明");

    let calls = notifier.calls();
    assert!(
        calls.is_empty(),
        "落盘失败了却叫了界面（实际 {calls:?}）——\
         前端会为一次不存在的落盘去重读库"
    );

    rt.shutdown().await;
}
