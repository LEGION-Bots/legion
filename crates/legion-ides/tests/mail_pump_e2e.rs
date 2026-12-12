//! **泵 + 真 host 的端到端** —— 1b「接线」唯一在代码层能验的地方。
//!
//! # 为什么这条测试必须存在
//!
//! `mail_pump.rs` 自己的测试用的是 `Recorder` 假投递器 —— 它验的是**循环**
//! （挑谁、冷却、退避、记账）。`legion-mail` 的测试验的是**库**（打包、渲染、可见性）。
//!
//! 两头都绿，中间那段仍然可以整个是错的：
//!
//! | 中间这一层做的事 | 错了会怎样 | 这条测试能验到吗 |
//! |---|---|---|
//! | `agent_id_of(who)` 选人 | 投给错的人，而且投得成、不报错 | ✅ 投错人 ⇒ 没有 turn 跑完 |
//! | `render_pack` 的 id 完整 | 截断 ⇒ agent 拿半截 id 回信，回不出去，以为自己回了 | ✅ |
//! | 带 `【传呼】` 标记 | 认不出 ⇒ 当成用户随口说的话，对用户长篇回应 | ✅ |
//! | 正文不进 prompt | 带进来 ⇒ 一次 turn 的上下文被整封信撑爆 | ✅ |
//! | 先交后标 | 标了没交 ⇒ 静默丢信 | ✅ 没投却标 delivered 会红 |
//! | 投递走 `Input::system` 而不是 `Input::User` | 前端把它画成用户气泡 | ❌ **这条验不到** |
//!
//! ## ⚠️ 为什么「`Input::system`」那一行验不到（写下来免得下次白费力气）
//!
//! `ides_core::Message` 的模块文档写得很清楚：注入消息**只能是 `role: User`**
//! （只有 user 角色能接收运行时输入），`origin` 不进模型请求。
//! ⇒ 模型看到的两种写法**内容与角色完全一样**，在 LLM 这一层无法区分。
//!
//! 区别只在**前端怎么画画**（气泡归属）—— 那得靠前端/事件层的测试，不在这里。
//!
//! 这条测试把「往库里落一封信」到「LLM 真的收到一条【传呼】」整条链走一遍。

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use legion_core::db::Db;
use legion_core::domain::agent::{AgentIdentity, AgentSpec};
use legion_core::AgentHost;
use legion_ides::IdesAgentHost;
use legion_mail::address::{Address, Channel};
use legion_mail::post::{post, Direction, NewMessage, NewRecipient};
use legion_mail::schema::migrate;

// ══════════════════════════════════════════════════════════════
// 一个记下「模型到底看到了什么」的 LLM
// ══════════════════════════════════════════════════════════════

/// 把每次请求里 **`Role::User`** 的内容都抄一份。
///
/// ⚠️ 只抄 user：投递走的就是 user 角色（见 `ides_core::Message` 的模块文档
/// —— 注入消息只能是 `role: User`，`origin` 不参与模型请求）。
#[derive(Default)]
struct SpyLlm {
    /// 每次 `complete` 收到的全部 user 内容（一次请求一条，拼起来放）
    user_said: Mutex<Vec<String>>,
}

impl SpyLlm {
    fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// 模型看到过的全部文字（把所有请求拼起来找关键字）。
    fn everything(&self) -> String {
        self.user_said
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .join("\n---\n")
    }
}

#[async_trait]
impl ides_core::LlmClient for SpyLlm {
    async fn complete(
        &self,
        m: &[ides_core::Message],
        _t: &[ides_core::ToolSpec],
    ) -> anyhow::Result<ides_core::AssistantReply> {
        // ⚠️ 这个实例被**两条路**共用：agent 对话 + gnm 记忆提炼
        //    （见 `host_contract.rs` 里 `PacedLlm` 的长注释）。两条都记下来，
        //    断言用「能不能找到」而不是「第几条」——否则提炼插一脚就红。
        let said: Vec<String> = m
            .iter()
            .filter(|x| matches!(x.role, ides_core::Role::User))
            .map(|x| x.content.clone())
            .collect();
        self.user_said
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .extend(said);
        Ok(ides_core::AssistantReply::text("收到"))
    }
}

// ══════════════════════════════════════════════════════════════
// 工具
// ══════════════════════════════════════════════════════════════

fn a(s: &str) -> Address {
    Address::parse(s).expect("测试里的地址必须合法")
}

/// ⚠️ 每个 agent 一个独立 home：home 里有 `memory.redb`，redb 有文件锁。
fn spec_at(root: &std::path::Path, id: &str) -> AgentSpec {
    let home = root.join(id);
    std::fs::create_dir_all(&home).unwrap();
    AgentSpec::new(
        AgentIdentity {
            id: id.into(),
            home: home.clone(),
            workspace: home.join("workspace"),
        },
        home.join("config.toml"),
        vec![],
        vec![],
        None,
    )
}

/// 一封从别人那里发给 `to` 的信 —— 正文是一段独一无二的串（用来验「正文没进 prompt」）。
const BODY: &str = "这封信的正文只该留在库里，不该出现在任何一次 LLM 请求里";

fn mail_from_xiaoyue(db: &Db, to: &str) -> legion_mail::post::PostOutcome {
    let mut m = NewMessage::internal_in(
        Channel::Local(Channel::LEGION.to_string()),
        a("xiaoyue@legion.local"),
        "投递端到端测试",
    );
    m.direction = Direction::Out;
    m.body_text = Some(BODY.to_string());
    m.recipients = vec![NewRecipient::to(a(to))];
    post(db, m).expect("落信")
}

// ══════════════════════════════════════════════════════════════
// 端到端
// ══════════════════════════════════════════════════════════════

/// ⭐ 落一封信 → 泵投出去 → **agent 真的被叫醒**，而且模型看到的是一条【传呼】。
///
/// 这条一旦红，说明「传呼中心能叫醒人」这件事只在假投递器上成立。
#[test]
fn a_real_agent_is_woken_by_a_real_mail() {
    let dir = tempfile::tempdir().unwrap();
    let spy = SpyLlm::new();

    // ── ① 真 host + 一个真 agent ──
    let spy_for_factory = Arc::clone(&spy);
    let host = IdesAgentHost::with_llm_factory(move |_spec, _role| {
        Ok(Arc::clone(&spy_for_factory) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    let sink = common::Recorder::new();
    host.create(&spec_at(dir.path(), "ade"), sink.clone())
        .expect("create ade");

    // ── ② 库里有一封给她的信 ──
    let db = Arc::new(Db::open_in_memory().unwrap());
    migrate(&db).expect("建表");
    let out = mail_from_xiaoyue(&db, "ade@legion.local");

    // ── ③ 起真泵（真 HostDeliverer，不是假投递器）──
    let mut pump = legion_ides::mail_pump::start_mail_pump_with(
        Arc::clone(&db),
        host.mail_deliverer(),
        legion_mail::pump::PumpConfig::default(),
        Duration::from_millis(30),
    );

    // ── ④ 这一轮真跑完了 ──
    assert!(
        sink.wait(15),
        "泵起了 15 秒，agent 一轮都没跑完 —— 信没被投出去，或者投出去没人接"
    );
    pump.stop();

    // ── ⑤ 模型看到的是一条【传呼】，不是用户随口说的一句话 ──
    let seen = spy.everything();
    assert!(
        seen.contains(legion_mail::render::MARKER),
        "模型没看到传呼标记 —— 它会把这条当用户在聊天里说的话，\
         然后对用户长篇回应，而写信的人一个字都收不到。看到的是：\n{seen}"
    );

    // ── ⑥ id 必须是**完整的** ──
    // 截断的话 agent 拿半截 id 去 `in_reply_to` 会失败，而它以为自己回了。
    assert!(
        seen.contains(&out.message_id),
        "prompt 里没有完整的 message_id（{}）—— agent 回信会失败，\
         而且它不知道自己失败了。看到的是：\n{seen}",
        out.message_id
    );

    // ── ⑦ 正文不进 prompt ──
    // 只发摘要是有意的（泵要便宜）；真带进来，一封 10 MB 的信会撑爆上下文。
    assert!(
        !seen.contains(BODY),
        "信的正文进了 prompt —— 投递只该给摘要，全文让 agent 自己调 inbox。\
         看到的是：\n{seen}"
    );

    // ── ⑧ 投出去了才记账 ──
    let state: String = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT state FROM mail_recipient WHERE message_id = ?1",
                [out.message_id.as_str()],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(
        state, "delivered",
        "信投出去了但库里还写着 {state} —— 下一轮会再投一次"
    );
}

/// 给**不在册**的地址投信：泵不能把它当成「投成功了」。
///
/// 不设这条，症状是「信躺在 queued 里，泵每 2 秒试一次，日志里什么都没有」。
#[test]
fn mail_for_someone_who_is_not_here_stays_queued_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let spy = SpyLlm::new();
    let host = IdesAgentHost::with_llm_factory(move |_spec, _role| {
        Ok(Arc::clone(&spy) as Arc<dyn ides_core::LlmClient>)
    })
    .expect("建 host");

    // ⚠️ 故意不 create `nobody`
    let db = Arc::new(Db::open_in_memory().unwrap());
    migrate(&db).expect("建表");
    let out = mail_from_xiaoyue(&db, "nobody@legion.local");

    let mut pump = legion_ides::mail_pump::start_mail_pump_with(
        Arc::clone(&db),
        host.mail_deliverer(),
        legion_mail::pump::PumpConfig::default(),
        Duration::from_millis(30),
    );
    std::thread::sleep(Duration::from_millis(400));
    pump.stop();

    let (state, last_error): (String, Option<String>) = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT state, last_error FROM mail_recipient WHERE message_id = ?1",
                [out.message_id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .unwrap();

    assert_eq!(state, "queued", "没这个 agent，却被标成 {state}");
    let err = last_error.expect("失败必须留痕 —— 不然没人知道这封信为什么不动");
    assert!(
        err.contains("nobody"),
        "失败原因里该说清是哪个地址，实际是：{err}"
    );

    let _ = dir;
}

/// ⭐ **投递前按需预热**（方案 B 的正向判据）：agent 有 profile、但 host 里
/// 还没有 runtime（这正是总管用工具建人、前端没收到 domain:changed 时的现场），
/// 泵投递时调 ensurer 补建，然后**真的投出去**。
///
/// 这条一旦红，说明「新 agent 收不到传呼」的修复没生效 —— 投递照样报
/// 「没有这个 agent」退避，用户视角就是建了人却叫不醒。
#[test]
fn a_mail_wakes_an_agent_that_was_never_prewarmed() {
    let dir = tempfile::tempdir().unwrap();
    let spy = SpyLlm::new();
    let spy_for_factory = Arc::clone(&spy);
    let host = Arc::new(
        IdesAgentHost::with_llm_factory(move |_spec, _role| {
            Ok(Arc::clone(&spy_for_factory) as Arc<dyn ides_core::LlmClient>)
        })
        .expect("建 host"),
    );

    // ⚠️ 故意不 create `ada` —— 她有 profile 目录（spec_at 会建），但 host 里没 runtime。
    let dir_path = dir.path().to_path_buf();
    let ensure_calls = Arc::new(AtomicUsize::new(0));
    let calls_for_closure = Arc::clone(&ensure_calls);
    let host_for_ensure = Arc::clone(&host);
    let sink = common::Recorder::new();
    // ⚠️ 闭包外就 coerce 成 trait object —— Arc::clone 的泛型返回不触发 unsized coercion。
    let sink_for_closure: Arc<dyn legion_core::AgentEventSink> = sink.clone();
    let ensurer: legion_ides::host::DeliveryEnsurer = Arc::new(move |id| {
        calls_for_closure.fetch_add(1, Ordering::SeqCst);
        let spec = spec_at(&dir_path, id);
        host_for_ensure
            .create(&spec, sink_for_closure.clone())
            .map_err(|e| e.to_string())?;
        Ok(())
    });

    // ── 库里一封给 ada 的信 ──
    let db = Arc::new(Db::open_in_memory().unwrap());
    migrate(&db).expect("建表");
    let out = mail_from_xiaoyue(&db, "ada@legion.local");

    // ── 真泵，deliverer 带 ensurer ──
    let mut pump = legion_ides::mail_pump::start_mail_pump_with(
        Arc::clone(&db),
        host.mail_deliverer().with_ensurer(ensurer),
        legion_mail::pump::PumpConfig::default(),
        Duration::from_millis(30),
    );

    // 泵要在 ensurer 补建后把信投出去、agent 跑完一轮。
    // ⚠️ 用 sink 的终态信号等，不用固定 sleep —— 固定时长在 CI 噪声下不可靠
    //    （verify-discipline 判据 4：断言「发生了」用状态，不用计时）。
    assert!(
        sink.wait(15),
        "泵起了 15 秒，agent 一轮都没跑完 —— 按需预热后信没被投出去"
    );
    pump.stop();

    // ① ensurer 真被调到了 —— 证明走的是预热路径，不是别的侥幸。
    assert!(
        ensure_calls.load(Ordering::SeqCst) >= 1,
        "ensurer 一次都没被调 —— 投递没走到按需预热分支"
    );

    // ② 模型看到了【传呼】—— agent 真的被叫醒。
    let seen = spy.everything();
    assert!(
        seen.contains(legion_mail::render::MARKER),
        "预热建了 host，但 agent 没被【传呼】叫醒。看到的是：\n{seen}"
    );

    // ③ 投出去才记账。
    let state: String = db
        .with(|c| {
            Ok(c.query_row(
                "SELECT state FROM mail_recipient WHERE message_id = ?1",
                [out.message_id.as_str()],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert_eq!(
        state, "delivered",
        "按需预热后信投出去了，库里却写着 {state}"
    );
}
